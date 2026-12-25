/**
 * Executable form of the streamed-results recipe in
 * docs/content/primitives/state-reactive-helpers.md (#389). No conformance ID.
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

// docs-snippet:start streamed-results
type StreamStatus = "idle" | "streaming" | "stopped" | "done" | "failed";

interface StreamState<T> {
  readonly status: StreamStatus;
  readonly items: readonly T[];
  readonly error?: unknown;
}

interface StreamOptions<T> {
  readonly source: (signal: AbortSignal) => AsyncIterable<T>;
  /** The newest items kept; older ones are released. */
  readonly maxItems: number;
  /** Releases an owned item that leaves the view-model. */
  readonly release?: (item: T) => void;
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
}

/** Shows one stream at a time. Stop keeps what arrived; reset clears it. */
class StreamedResultsVM<T> extends ComponentVMOf<StreamState<T>> {
  readonly #options: StreamOptions<T>;
  #run: AbortController | null = null;

  constructor(name: string, options: StreamOptions<T>) {
    super({ name, model: { status: "idle", items: [] }, ...options });
    this.#options = options;
  }

  /** Starts a new stream. It ends the previous one and clears its items. */
  async start(): Promise<void> {
    if (this.status === ConstructionStatus.Disposed) return;
    const run = this.#begin();
    this.#replace({ status: "streaming", items: [] });
    try {
      for await (const item of this.#options.source(run.signal)) {
        if (this.#run !== run) {
          this.#options.release?.(item); // late: stop, reset or a newer start won
          return;
        }
        const items = [...this.model.items, item];
        const dropped = items.splice(0, Math.max(0, items.length - this.#options.maxItems));
        this.model = { status: "streaming", items };
        dropped.forEach((old) => this.#options.release?.(old));
      }
      if (this.#run === run) this.model = { status: "done", items: this.model.items };
    } catch (error) {
      if (this.#run === run) this.model = { status: "failed", items: this.model.items, error };
    } finally {
      if (this.#run === run) this.#run = null;
    }
  }

  /** Ends the stream and keeps the items that arrived. */
  stop(): void {
    if (this.#run === null) return;
    this.#begin(); // ends the current run
    this.#run = null;
    this.model = { status: "stopped", items: this.model.items };
  }

  /** Ends the stream and clears its items, as a change of context does. */
  reset(): void {
    if (this.status === ConstructionStatus.Disposed) return;
    this.#begin();
    this.#run = null;
    this.#replace({ status: "idle", items: [] });
  }

  protected override _onDispose(): void {
    this.#run?.abort();
    this.#run = null;
    // The model cannot change once disposed, so release the items directly.
    this.model.items.forEach((item) => this.#options.release?.(item));
    super._onDispose();
  }

  #begin(): AbortController {
    this.#run?.abort();
    this.#run = new AbortController();
    return this.#run;
  }

  #replace(next: StreamState<T>): void {
    const old = this.model.items;
    this.model = next;
    old.forEach((item) => this.#options.release?.(item));
  }
}
// docs-snippet:end streamed-results

/** A source the test feeds by hand. */
function manualSource<T>() {
  const pending: T[] = [];
  let wake: (() => void) | null = null;
  let ended = false;
  let failure: unknown = null;
  let closed = 0;
  const signals: AbortSignal[] = [];
  const source = (signal: AbortSignal): AsyncIterable<T> => {
    signals.push(signal);
    return {
      [Symbol.asyncIterator](): AsyncIterator<T> {
        return {
          async next(): Promise<IteratorResult<T>> {
            for (;;) {
              if (pending.length > 0) return { value: pending.shift()!, done: false };
              if (failure !== null) throw failure as Error;
              if (ended) return { value: undefined, done: true };
              await new Promise<void>((resolve) => { wake = resolve; signal.addEventListener("abort", () => resolve(), { once: true }); });
              if (signal.aborted && pending.length === 0) return { value: undefined, done: true };
            }
          },
          return(): Promise<IteratorResult<T>> {
            closed += 1;
            return Promise.resolve({ value: undefined, done: true });
          },
        };
      },
    };
  };
  return {
    source,
    signals,
    closed: () => closed,
    push(...items: T[]) { pending.push(...items); wake?.(); },
    end() { ended = true; wake?.(); },
    fail(error: unknown) { failure = error; wake?.(); },
  };
}

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const services = () => ({ hub: new MessageHub(), dispatcher: NullDispatcher.INSTANCE });

describe("streamed results recipe", () => {
  it("keeps the newest items within the bound and releases the rest", async () => {
    const feed = manualSource<number>();
    const released: number[] = [];
    const vm = new StreamedResultsVM("log", { source: feed.source, maxItems: 2, release: (n) => released.push(n), ...services() });
    const done = vm.start();
    feed.push(1, 2, 3, 4);
    await flush();
    expect(vm.model).toEqual({ status: "streaming", items: [3, 4] });
    expect(released).toEqual([1, 2]);
    feed.end();
    await done;
    expect(vm.model.status).toBe("done");
    vm.dispose();
    expect(released).toEqual([1, 2, 3, 4]);
  });

  it("keeps partial items after a failure", async () => {
    const feed = manualSource<string>();
    const vm = new StreamedResultsVM("answer", { source: feed.source, maxItems: 10, ...services() });
    const done = vm.start();
    feed.push("a", "b");
    await flush();
    const failure = new Error("connection lost");
    feed.fail(failure);
    await done;
    expect(vm.model).toEqual({ status: "failed", items: ["a", "b"], error: failure });
  });

  it("stop keeps the items and closes the source; reset clears them", async () => {
    const feed = manualSource<string>();
    const vm = new StreamedResultsVM("answer", { source: feed.source, maxItems: 10, ...services() });
    const done = vm.start();
    feed.push("a");
    await flush();
    vm.stop();
    await done;
    expect(vm.model).toEqual({ status: "stopped", items: ["a"] });
    expect(feed.signals[0]!.aborted).toBe(true);
    vm.reset();
    expect(vm.model).toEqual({ status: "idle", items: [] });
  });

  it("drops items of a previous stream after a restart", async () => {
    const first = manualSource<string>();
    let current = first;
    const released: string[] = [];
    const vm = new StreamedResultsVM("answer", { source: (s) => current.source(s), maxItems: 10, release: (x) => released.push(x), ...services() });
    const one = vm.start();
    first.push("old");
    await flush();
    const second = manualSource<string>();
    current = second;
    const two = vm.start();
    first.push("late");
    second.push("new");
    await flush();
    expect(vm.model).toEqual({ status: "streaming", items: ["new"] });
    // The first source ignored its abort: its late item is released, and the
    // loop closes the source.
    expect(released).toEqual(["old", "late"]);
    expect(first.closed()).toBe(1);
    second.end();
    await Promise.all([one, two]);
    expect(vm.model).toEqual({ status: "done", items: ["new"] });
  });

  it("releases each item once and starts nothing after disposal", async () => {
    const feed = manualSource<string>();
    const released: string[] = [];
    const vm = new StreamedResultsVM("answer", { source: feed.source, maxItems: 10, release: (x) => released.push(x), ...services() });
    void vm.start();
    feed.push("a", "b");
    await flush();
    vm.dispose();
    expect(released).toEqual(["a", "b"]);
    vm.reset();
    void vm.start();
    await flush();
    expect(released).toEqual(["a", "b"]);
    expect(feed.signals).toHaveLength(1);
  });
});
