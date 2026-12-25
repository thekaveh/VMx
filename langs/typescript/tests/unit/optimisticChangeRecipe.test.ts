// A recipe shown in docs/content/primitives/patterns-and-anti-patterns.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; #385).
import { describe, expect, it } from "vitest";
import {
  AsyncRelayCommand,
  ComponentVMBase,
  ConstructionStatus,
  MessageHub,
  NullDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

interface NotesApi {
  setStarred(id: string, starred: boolean): Promise<void>;
}

// docs-snippet:start optimistic-change
class NoteRowVM extends ComponentVMBase {
  readonly toggleStarCommand: AsyncRelayCommand;
  readonly #id: string;
  readonly #api: NotesApi;
  #starred: boolean;
  #revision = 0; // advances with every change of `starred`

  constructor(
    id: string,
    starred: boolean,
    api: NotesApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ) {
    super({ name: `note-row:${id}`, hub, dispatcher });
    this.#id = id;
    this.#api = api;
    this.#starred = starred;
    this.toggleStarCommand = this.own(
      AsyncRelayCommand.builder()
        .task(() => this.#toggleStar())
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get starred(): boolean {
    return this.#starred;
  }

  /** A value pushed by the server replaces any optimistic value. */
  applyServerValue(starred: boolean): void {
    this.#set(starred);
  }

  async #toggleStar(): Promise<void> {
    const previous = this.#starred;
    const mine = this.#set(!previous); // show the change at once
    try {
      await this.#api.setStarred(this.#id, !previous);
    } catch (error) {
      // Roll back only when no later change replaced this one.
      if (this.#revision === mine && this.status !== ConstructionStatus.Disposed) {
        this.#set(previous);
      }
      throw error; // reaches toggleStarCommand.errors
    }
  }

  #set(starred: boolean): number {
    this.#revision += 1;
    if (starred !== this.#starred) {
      this.#starred = starred;
      this._notifyPropertyChanged("starred");
    }
    return this.#revision;
  }
}
// docs-snippet:end optimistic-change

function controlledApi() {
  const calls: { resolve: () => void; reject: (error: unknown) => void }[] = [];
  const api: NotesApi = {
    setStarred: () =>
      new Promise<void>((resolve, reject) => {
        calls.push({ resolve, reject });
      }),
  };
  return { api, calls };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("optimistic-change recipe", () => {
  const make = () => {
    const { api, calls } = controlledApi();
    const hub = new MessageHub();
    const row = new NoteRowVM("n1", false, api, hub, NullDispatcher.INSTANCE);
    const errors: unknown[] = [];
    row.toggleStarCommand.errors.subscribe((error) => errors.push(error));
    return { row, calls, errors, hub };
  };

  it("shows the change at once and keeps it on success", async () => {
    const { row, calls, errors } = make();
    row.toggleStarCommand.execute();
    expect(row.starred).toBe(true);
    calls[0]!.resolve();
    await settle();
    expect(row.starred).toBe(true);
    expect(errors).toEqual([]);
    row.dispose();
  });

  it("rolls back on failure and reports the error once", async () => {
    const { row, calls, errors } = make();
    row.toggleStarCommand.execute();
    calls[0]!.reject(new Error("offline"));
    await settle();
    expect(row.starred).toBe(false);
    expect(errors).toHaveLength(1);
    row.dispose();
  });

  it("does not roll back over a later server value", async () => {
    const { row, calls, errors } = make();
    row.toggleStarCommand.execute();
    row.applyServerValue(true);
    calls[0]!.reject(new Error("conflict"));
    await settle();
    expect(row.starred).toBe(true);
    expect(errors).toHaveLength(1);
    row.dispose();
  });

  it("publishes nothing after disposal", async () => {
    const { row, calls, hub } = make();
    row.toggleStarCommand.execute();
    row.dispose();
    const after: unknown[] = [];
    hub.messages.subscribe((m) => after.push(m));
    calls[0]!.reject(new Error("offline"));
    await settle();
    expect(after).toEqual([]);
    expect(row.starred).toBe(true);
  });
});
