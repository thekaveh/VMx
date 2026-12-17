/**
 * Executable form of the shared-request recipe in
 * docs/content/primitives/state-reactive-helpers.md (#387). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

interface Profile {
  readonly name: string;
}

// docs-snippet:start shared-request
/**
 * Runs one fetch per key at a time. Each caller passes its own signal, and the
 * fetch is aborted only when every caller has left. A settled fetch is
 * forgotten at once, so this is not a cache.
 */
class SharedRequests<K, V> {
  readonly #fetch: (key: K, signal: AbortSignal) => Promise<V>;
  readonly #flights = new Map<
    K,
    { readonly result: Promise<V>; readonly controller: AbortController; callers: number }
  >();

  constructor(fetch: (key: K, signal: AbortSignal) => Promise<V>) {
    this.#fetch = fetch;
  }

  request(key: K, signal: AbortSignal): Promise<V> {
    if (signal.aborted) return Promise.reject(callerLeft());
    let flight = this.#flights.get(key);
    if (flight === undefined) {
      const controller = new AbortController();
      const started = { result: this.#fetch(key, controller.signal), controller, callers: 0 };
      const forget = (): void => {
        if (this.#flights.get(key) === started) this.#flights.delete(key);
      };
      started.result.then(forget, forget);
      this.#flights.set(key, started);
      flight = started;
    }
    const joined = flight;
    joined.callers += 1;
    let leave = (): void => {};
    const left = new Promise<never>((_resolve, reject) => {
      leave = () => {
        joined.callers -= 1;
        if (joined.callers === 0) {
          // The last caller left: forget the flight and abort its fetch.
          if (this.#flights.get(key) === joined) this.#flights.delete(key);
          joined.controller.abort();
        }
        reject(callerLeft());
      };
    });
    signal.addEventListener("abort", leave, { once: true });
    return Promise.race([joined.result, left]).finally(() => {
      signal.removeEventListener("abort", leave);
    });
  }
}

/** The loader's own cancellation signal (spec 23 §7). */
const callerLeft = (): Error => new DOMException("The caller left the request.", "AbortError");
// docs-snippet:end shared-request

function controlledFetch() {
  const calls: { key: string; signal: AbortSignal; resolve: (p: Profile) => void; reject: (e: unknown) => void }[] = [];
  const fetch = (key: string, signal: AbortSignal) =>
    new Promise<Profile>((resolve, reject) => {
      calls.push({ key, signal, resolve, reject });
    });
  return { calls, fetch };
}

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe("shared request recipe", () => {
  it("starts one fetch for two resources that load one key", async () => {
    const { calls, fetch } = controlledFetch();
    const hub = new MessageHub();
    const dispatcher = NullDispatcher.INSTANCE;
    const userId = "ada";
    // docs-snippet:start shared-request-use
    const profiles = new SharedRequests(fetch);
    // Two resources, one request. Share only values that need no cleanup:
    // both resources receive the same object.
    const header = new AsyncResourceVM({
      name: "header",
      hub,
      dispatcher,
      loader: (signal) => profiles.request(userId, signal),
    });
    const sidebar = new AsyncResourceVM({
      name: "sidebar",
      hub,
      dispatcher,
      loader: (signal) => profiles.request(userId, signal),
    });
    // docs-snippet:end shared-request-use
    const a = header.load();
    const b = sidebar.load();
    await flush();
    expect(calls).toHaveLength(1);
    calls[0]!.resolve({ name: "Ada" });
    await Promise.all([a, b]);
    expect(header.state).toEqual({ status: AsyncResourceStatus.Ready, value: { name: "Ada" } });
    expect(sidebar.state.status).toBe(AsyncResourceStatus.Ready);
    // Settled: the next load fetches again.
    void header.reload();
    await flush();
    expect(calls).toHaveLength(2);
    header.dispose();
    sidebar.dispose();
  });

  it("keeps distinct keys independent", () => {
    const { calls, fetch } = controlledFetch();
    const profiles = new SharedRequests(fetch);
    const one = new AbortController();
    const two = new AbortController();
    void profiles.request("a", one.signal);
    void profiles.request("b", two.signal);
    expect(calls.map((c) => c.key)).toEqual(["a", "b"]);
  });

  it("keeps the fetch running until the last caller leaves", async () => {
    const { calls, fetch } = controlledFetch();
    const hub = new MessageHub();
    const profiles = new SharedRequests(fetch);
    const make = (name: string) => new AsyncResourceVM<Profile>({
      name, hub, dispatcher: NullDispatcher.INSTANCE,
      loader: (signal) => profiles.request("ada", signal),
    });
    const first = make("first");
    const second = make("second");
    void first.load();
    void second.load();
    await flush();
    first.cancel();
    await flush();
    expect(first.state.status).toBe(AsyncResourceStatus.Idle);
    expect(calls[0]!.signal.aborted).toBe(false);
    calls[0]!.resolve({ name: "Ada" });
    await flush();
    expect(second.state.status).toBe(AsyncResourceStatus.Ready);
    // Both leave: the fetch is aborted, and a new load starts a new fetch.
    const third = make("third");
    const fourth = make("fourth");
    void third.load();
    void fourth.load();
    await flush();
    expect(calls).toHaveLength(2);
    third.cancel();
    fourth.cancel();
    await flush();
    expect(calls[1]!.signal.aborted).toBe(true);
    void third.load();
    await flush();
    expect(calls).toHaveLength(3);
    for (const vm of [first, second, third, fourth]) vm.dispose();
  });

  it("settles each resource once on failure, with no command error", async () => {
    const { calls, fetch } = controlledFetch();
    const hub = new MessageHub();
    const profiles = new SharedRequests(fetch);
    const vms = ["x", "y"].map((name) => new AsyncResourceVM<Profile>({
      name, hub, dispatcher: NullDispatcher.INSTANCE,
      loader: (signal) => profiles.request("ada", signal),
    }));
    const errors: unknown[] = [];
    for (const vm of vms) vm.loadCommand.errors.subscribe((e) => errors.push(e));
    for (const vm of vms) vm.loadCommand.execute();
    await flush();
    expect(calls).toHaveLength(1);
    const failure = new Error("offline");
    calls[0]!.reject(failure);
    await flush();
    for (const vm of vms) expect(vm.state).toEqual({ status: AsyncResourceStatus.Error, error: failure });
    expect(errors).toEqual([]);
    for (const vm of vms) vm.dispose();
  });
});
