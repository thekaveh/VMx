// A recipe shown in docs/content/primitives/viewmodel-families/specialized/form-vm.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #384).
import { Subject, filter } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  FormRevertedMessage,
  FormVM,
  MessageHub,
  NullDispatcher,
  RelayCommand,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

interface Note {
  readonly title: string;
}

// docs-snippet:start undo-history
class NoteEditorVM extends ComponentVMBase {
  readonly form: FormVM<Note>;
  readonly undoCommand: RelayCommand;
  readonly redoCommand: RelayCommand;
  readonly #undo: Note[] = [];
  readonly #redo: Note[] = [];
  readonly #changed = new Subject<void>();
  readonly #capacity: number;

  constructor(
    initial: Note,
    save: (model: Note) => Promise<void>,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    capacity = 100,
  ) {
    super({ name: "note-editor", hub, dispatcher });
    this.#capacity = capacity;
    this.form = this.own(new FormVM<Note>({ initial, persister: save, hub }));
    this.undoCommand = this.own(
      RelayCommand.builder()
        .task(() => this.#step(this.#undo, this.#redo))
        .predicate(() => this.#undo.length > 0)
        .triggers(this.#changed)
        .build(),
    );
    this.redoCommand = this.own(
      RelayCommand.builder()
        .task(() => this.#step(this.#redo, this.#undo))
        .predicate(() => this.#redo.length > 0)
        .triggers(this.#changed)
        .build(),
    );
    // An approve or a deny starts a new history.
    this.own(this.form.onApproved.subscribe(() => this.#clear()));
    this.own(
      hub.messages
        .pipe(filter((m) => m instanceof FormRevertedMessage && m.sender === this.form))
        .subscribe(() => this.#clear()),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /** The one edit path that records a step. An equal edit records nothing. */
  edit(next: Note): void {
    const previous = this.form.model;
    this.form.setModel(next);
    if (this.form.model === previous) return;
    this.#undo.push(previous);
    if (this.#undo.length > this.#capacity) this.#undo.shift();
    this.#redo.length = 0;
    this.#changed.next();
  }

  #step(from: Note[], to: Note[]): void {
    const target = from.at(-1);
    if (target === undefined) return;
    const current = this.form.model;
    this.form.setModel(target);
    from.pop();
    to.push(current);
    this.#changed.next();
  }

  #clear(): void {
    this.#undo.length = 0;
    this.#redo.length = 0;
    this.#changed.next();
  }
}
// docs-snippet:end undo-history

describe("undo-history recipe", () => {
  const make = (capacity = 100) => ({
    vm: new NoteEditorVM(
      { title: "a" },
      () => Promise.resolve(),
      new MessageHub(),
      NullDispatcher.INSTANCE,
      capacity,
    ),
  });

  it("undo and redo step through recorded edits", () => {
    const { vm } = make();
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.edit({ title: "b" });
    vm.edit({ title: "c" });
    vm.undoCommand.execute();
    expect(vm.form.model).toEqual({ title: "b" });
    vm.undoCommand.execute();
    expect(vm.form.model).toEqual({ title: "a" });
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.redoCommand.execute();
    vm.redoCommand.execute();
    expect(vm.form.model).toEqual({ title: "c" });
    expect(vm.redoCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("a new edit after an undo clears redo", () => {
    const { vm } = make();
    vm.edit({ title: "b" });
    vm.undoCommand.execute();
    expect(vm.redoCommand.canExecute()).toBe(true);
    vm.edit({ title: "x" });
    expect(vm.redoCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("only edit records; an equal edit and a direct setModel record nothing", () => {
    const { vm } = make();
    vm.edit({ title: "a" });
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.form.setModel({ title: "loaded" });
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("capacity drops the oldest step", () => {
    const { vm } = make(2);
    vm.edit({ title: "b" });
    vm.edit({ title: "c" });
    vm.edit({ title: "d" });
    vm.undoCommand.execute();
    vm.undoCommand.execute();
    expect(vm.form.model).toEqual({ title: "b" });
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("approve and deny clear the history and notify the commands", async () => {
    const { vm } = make();
    let changes = 0;
    vm.undoCommand.canExecuteChanged.subscribe(() => (changes += 1));
    vm.edit({ title: "b" });
    await vm.form.approveAsync();
    expect(vm.undoCommand.canExecute()).toBe(false);
    vm.edit({ title: "c" });
    vm.form.denyCommand.execute();
    expect(vm.undoCommand.canExecute()).toBe(false);
    expect(changes).toBe(4);
    vm.dispose();
  });
});
