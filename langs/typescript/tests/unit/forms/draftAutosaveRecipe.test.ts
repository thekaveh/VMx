// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #383).
import { asyncScheduler, filter, type SchedulerLike } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ComponentVMBase,
  ConstructionStatus,
  DelayedTask,
  FormVM,
  MessageHub,
  NullDispatcher,
  PropertyChangedMessage,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

interface Note {
  readonly title: string;
}

// docs-snippet:start draft-autosave
interface Draft<TM> {
  readonly key: string;
  readonly revision: number;
  readonly model: TM;
}

/** The application's store. It refuses a revision that is not newer. */
interface DraftStore<TM> {
  read(key: string): Promise<Draft<TM> | undefined>;
  write(draft: Draft<TM>): Promise<boolean>;
  /** Removes the draft when its revision is at most `revision`. */
  remove(key: string, revision: number): Promise<void>;
}

class NoteDraftVM extends ComponentVMBase {
  readonly form: FormVM<Note>;
  readonly #key: string;
  readonly #store: DraftStore<Note>;
  readonly #quiet: DelayedTask;
  readonly #maxWait: DelayedTask;
  #revision = 0;

  constructor(
    key: string,
    initial: Note,
    save: (model: Note) => Promise<void>,
    store: DraftStore<Note>,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    scheduler: SchedulerLike,
  ) {
    super({ name: `note-draft:${key}`, hub, dispatcher });
    this.#key = key;
    this.#store = store;
    this.form = this.own(new FormVM<Note>({ initial, persister: save, hub }));
    this.#quiet = this.own(new DelayedTask(scheduler));
    this.#maxWait = this.own(new DelayedTask(scheduler));
    const edits = hub.messages.pipe(
      filter(
        (m) =>
          m instanceof PropertyChangedMessage &&
          m.sender === this.form &&
          m.propertyName === "model",
      ),
    );
    this.own(edits.subscribe(() => this.#sync(true)));
    this.own(this.form.onApproved.subscribe(() => this.#sync(false)));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** Puts a stored draft into the form. Returns false when there is none. */
  async restore(): Promise<boolean> {
    const draft = await this.#store.read(this.#key);
    if (draft === undefined || this.status === ConstructionStatus.Disposed) return false;
    this.#revision = Math.max(this.#revision, draft.revision);
    this.form.setModel(draft.model);
    return true;
  }

  /** Writes a pending draft now, for example before the application closes. */
  async flush(): Promise<void> {
    if (this.#quiet.isPending || this.#maxWait.isPending) await this.#write();
  }

  #sync(edited: boolean): void {
    if (!this.form.isDirty) {
      // Approved, denied or edited back: a clean form keeps no draft.
      this.#cancel();
      void this.#store.remove(this.#key, this.#revision);
      return;
    }
    if (!edited) return; // an edit made during the save stays pending
    this.#revision += 1;
    // Write 750 ms after the last edit, and at least every 5 s while edits go on.
    this.#quiet.schedule(750, () => void this.#write());
    if (!this.#maxWait.isPending) this.#maxWait.schedule(5_000, () => void this.#write());
  }

  async #write(): Promise<void> {
    this.#cancel();
    const draft = { key: this.#key, revision: this.#revision, model: this.form.model };
    await this.#store.write(draft);
  }

  #cancel(): void {
    this.#quiet.cancel();
    this.#maxWait.cancel();
  }
}
// docs-snippet:end draft-autosave

class MemoryStore implements DraftStore<Note> {
  readonly drafts = new Map<string, Draft<Note>>();
  readonly writes: Draft<Note>[] = [];
  read(key: string): Promise<Draft<Note> | undefined> {
    return Promise.resolve(this.drafts.get(key));
  }
  write(draft: Draft<Note>): Promise<boolean> {
    const stored = this.drafts.get(draft.key);
    if (stored !== undefined && stored.revision >= draft.revision) return Promise.resolve(false);
    this.writes.push(draft);
    this.drafts.set(draft.key, draft);
    return Promise.resolve(true);
  }
  remove(key: string, revision: number): Promise<void> {
    const stored = this.drafts.get(key);
    if (stored !== undefined && stored.revision <= revision) this.drafts.delete(key);
    return Promise.resolve();
  }
}

const tick = (ms: number) => vi.advanceTimersByTimeAsync(ms);

describe("draft-autosave recipe", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  const make = (save: (model: Note) => Promise<void> = () => Promise.resolve()) => {
    const store = new MemoryStore();
    const vm = new NoteDraftVM(
      "note-1",
      { title: "a" },
      save,
      store,
      new MessageHub(),
      NullDispatcher.INSTANCE,
      asyncScheduler,
    );
    return { vm, store };
  };

  it("writes 750 ms after the last edit", async () => {
    const { vm, store } = make();
    vm.form.setModel({ title: "ab" });
    await tick(500);
    vm.form.setModel({ title: "abc" });
    await tick(749);
    expect(store.writes).toEqual([]);
    await tick(1);
    expect(store.writes).toEqual([{ key: "note-1", revision: 2, model: { title: "abc" } }]);
    vm.dispose();
  });

  it("writes at least every 5 s while edits go on", async () => {
    const { vm, store } = make();
    for (let i = 0; i < 12; i += 1) {
      vm.form.setModel({ title: `t${i}` });
      await tick(500);
    }
    expect(store.writes).toHaveLength(1);
    expect(store.writes[0]!.model).toEqual({ title: "t9" });
    vm.dispose();
  });

  it("flush writes at once and cancels the timers", async () => {
    const { vm, store } = make();
    vm.form.setModel({ title: "ab" });
    await vm.flush();
    expect(store.writes).toHaveLength(1);
    await tick(10_000);
    expect(store.writes).toHaveLength(1);
    vm.dispose();
  });

  it("a deny removes the draft and writes nothing", async () => {
    const { vm, store } = make();
    vm.form.setModel({ title: "ab" });
    await vm.flush();
    vm.form.denyCommand.execute();
    await tick(10_000);
    expect(store.drafts.size).toBe(0);
    expect(store.writes).toHaveLength(1);
    vm.dispose();
  });

  it("an approve removes the draft, but an edit made during the save stays", async () => {
    let finish!: () => void;
    const { vm, store } = make(() => new Promise<void>((resolve) => (finish = resolve)));
    vm.form.setModel({ title: "ab" });
    await vm.flush();
    const approval = vm.form.approveAsync();
    vm.form.setModel({ title: "abc" }); // races the save
    finish();
    await approval;
    expect(vm.form.isDirty).toBe(true);
    await tick(750);
    expect(store.drafts.get("note-1")!.model).toEqual({ title: "abc" });

    vm.form.setModel({ title: "ab" }); // back to the saved value
    await tick(10_000);
    expect(store.drafts.size).toBe(0);
    vm.dispose();
  });

  it("restore puts a stored draft into the form", async () => {
    const { vm, store } = make();
    store.drafts.set("note-1", { key: "note-1", revision: 7, model: { title: "kept" } });
    expect(await vm.restore()).toBe(true);
    expect(vm.form.model).toEqual({ title: "kept" });
    await tick(750);
    expect(store.writes.at(-1)).toEqual({ key: "note-1", revision: 8, model: { title: "kept" } });
    vm.dispose();
  });

  it("writes nothing without an edit, and disposal drops a pending write", async () => {
    const { vm, store } = make();
    await tick(10_000);
    expect(store.writes).toEqual([]);
    vm.form.setModel({ title: "ab" });
    vm.dispose();
    await tick(10_000);
    expect(store.writes).toEqual([]);
  });

  it("the store refuses an older revision", async () => {
    const store = new MemoryStore();
    expect(await store.write({ key: "k", revision: 2, model: { title: "new" } })).toBe(true);
    expect(await store.write({ key: "k", revision: 1, model: { title: "old" } })).toBe(false);
    expect(store.drafts.get("k")!.model).toEqual({ title: "new" });
  });
});
