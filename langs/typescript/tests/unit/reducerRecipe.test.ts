/**
 * Executable form of the reducer recipe in
 * docs/content/primitives/state-reactive-helpers.md (#406). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  ConstructionStatus,
  MessageHub,
  NullDispatcher,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start reducer
interface NoteState {
  readonly text: string;
  readonly savedText: string;
  /** The id of the save in flight, or null. */
  readonly saving: number | null;
  readonly nextRequest: number;
  readonly error: string | null;
}

type NoteAction =
  | { readonly type: "edit"; readonly text: string }
  | { readonly type: "save" }
  | { readonly type: "saved"; readonly request: number; readonly text: string }
  | { readonly type: "saveFailed"; readonly request: number; readonly error: string };

type NoteEffect = { readonly type: "save"; readonly request: number; readonly text: string };

/** Pure: no I/O, no clock, and `state` is never changed. */
function reduceNote(state: NoteState, action: NoteAction): [NoteState, readonly NoteEffect[]] {
  switch (action.type) {
    case "edit":
      return action.text === state.text ? [state, []] : [{ ...state, text: action.text }, []];
    case "save": {
      if (state.saving !== null) return [state, []];
      const request = state.nextRequest;
      const effect: NoteEffect = { type: "save", request, text: state.text };
      return [{ ...state, saving: request, nextRequest: request + 1, error: null }, [effect]];
    }
    case "saved":
      // A result for another request is stale and changes nothing.
      if (action.request !== state.saving) return [state, []];
      return [{ ...state, saving: null, savedText: action.text }, []];
    case "saveFailed":
      if (action.request !== state.saving) return [state, []];
      return [{ ...state, saving: null, error: action.error }, []];
  }
}

/** Applies actions in order. The model publishes once per changed state. */
class ReducerVM<S, A, E> extends ComponentVMOf<S> {
  readonly #reduce: (state: S, action: A) => [S, readonly E[]];
  readonly #run: (effect: E, dispatch: (action: A) => void) => void;
  readonly #queue: A[] = [];
  #draining = false;

  constructor(options: {
    readonly name: string;
    readonly initial: S;
    readonly reduce: (state: S, action: A) => [S, readonly E[]];
    /** Starts an effect. Its result comes back as an action. */
    readonly run: (effect: E, dispatch: (action: A) => void) => void;
    readonly hub: IMessageHub;
    readonly dispatcher: IDispatcher;
  }) {
    super({ ...options, model: options.initial });
    this.#reduce = options.reduce;
    this.#run = options.run;
  }

  dispatch(action: A): void {
    if (this.status === ConstructionStatus.Disposed) return; // late results end here
    this.#queue.push(action);
    if (this.#draining) return; // a dispatch from a subscriber waits its turn
    this.#draining = true;
    try {
      for (let next = this.#queue.shift(); next !== undefined; next = this.#queue.shift()) {
        // A throwing reducer leaves the state as it was and drops the queue.
        const [state, effects] = this.#reduce(this.model, next);
        this.model = state; // ComponentVMOf publishes only when state !== model
        for (const effect of effects) this.#run(effect, (result) => this.dispatch(result));
      }
    } catch (error) {
      this.#queue.length = 0;
      throw error;
    } finally {
      this.#draining = false;
    }
  }
}
// docs-snippet:end reducer

const initialNote: NoteState = { text: "", savedText: "", saving: null, nextRequest: 0, error: null };

function makeNote(run: (effect: NoteEffect, dispatch: (a: NoteAction) => void) => void) {
  const hub = new MessageHub();
  // docs-snippet:start reducer-use
  const note = new ReducerVM({
    name: "note",
    initial: initialNote,
    reduce: reduceNote,
    // The effect runner owns I/O. Its result is an action with the request id.
    run: (effect, dispatch) => run(effect, dispatch),
    hub,
    dispatcher: NullDispatcher.INSTANCE,
  });
  // docs-snippet:end reducer-use
  return { note, hub };
}

describe("reducer recipe", () => {
  it("publishes once per changed state and nothing for a no-op", () => {
    const { note } = makeNote(() => {});
    const changes: string[] = [];
    note.propertyChanged.subscribe((name) => changes.push(name));
    note.dispatch({ type: "edit", text: "a" });
    note.dispatch({ type: "edit", text: "a" });
    expect(changes.filter((c) => c === "model")).toHaveLength(1);
  });

  it("keeps previous snapshots unchanged", () => {
    const { note } = makeNote(() => {});
    const before = note.model;
    note.dispatch({ type: "edit", text: "a" });
    expect(before.text).toBe("");
    expect(note.model).not.toBe(before);
  });

  it("queues a dispatch made by a subscriber", () => {
    const { note } = makeNote(() => {});
    const seen: string[] = [];
    note.propertyChanged.subscribe(() => {
      seen.push(note.model.text);
      if (note.model.text === "a") note.dispatch({ type: "edit", text: "b" });
    });
    note.dispatch({ type: "edit", text: "a" });
    expect(seen).toEqual(["a", "b"]);
  });

  it("leaves the state unchanged when the reducer throws", () => {
    const { note } = makeNote(() => {});
    note.dispatch({ type: "edit", text: "a" });
    const before = note.model;
    expect(() => note.dispatch({ type: "boom" } as unknown as NoteAction)).toThrow();
    note.dispatch({ type: "edit", text: "a" });
    expect(note.model).toBe(before);
  });

  it("ignores a stale effect result and a result after disposal", () => {
    const pending: [NoteEffect, (a: NoteAction) => void][] = [];
    const { note } = makeNote((effect, dispatch) => pending.push([effect, dispatch]));
    note.dispatch({ type: "edit", text: "a" });
    note.dispatch({ type: "save" });
    expect(note.model.saving).toBe(0);
    const [first, reply] = pending[0]!;
    reply({ type: "saved", request: first.request + 5, text: "x" });
    expect(note.model.saving).toBe(0);
    reply({ type: "saved", request: first.request, text: first.text });
    expect(note.model).toMatchObject({ saving: null, savedText: "a" });
    note.dispatch({ type: "save" });
    note.dispose();
    const [second, late] = pending[1]!;
    late({ type: "saved", request: second.request, text: second.text });
    expect(note.model.saving).toBe(1);
  });
});
