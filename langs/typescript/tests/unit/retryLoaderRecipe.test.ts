/**
 * Executable form of the retry recipe in
 * docs/content/primitives/state-reactive-helpers.md (#388). No conformance ID.
 */
import { asyncScheduler, type SchedulerLike } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  DelayedTask,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

// docs-snippet:start retry-loader
/** Waits on the injected scheduler. An abort ends the wait at once. */
function delay(ms: number, scheduler: SchedulerLike, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    const task = new DelayedTask(scheduler);
    const stop = (): void => {
      task.dispose();
      reject(new DOMException("The wait was aborted.", "AbortError"));
    };
    if (signal.aborted) {
      stop();
      return;
    }
    signal.addEventListener("abort", stop, { once: true });
    task.schedule(ms, () => {
      signal.removeEventListener("abort", stop);
      task.dispose();
      resolve();
    });
  });
}

interface RetryPolicy {
  /** Attempts in total, the first one included. */
  readonly attempts: number;
  /** The wait, in milliseconds, after failed attempt `attempt`. */
  readonly delayMs: (attempt: number) => number;
  /** Retry only errors that the operation declares transient. */
  readonly retryIf: (error: unknown) => boolean;
  readonly scheduler: SchedulerLike;
}

/** Wraps a loader that is safe to repeat. Cancellation is never retried. */
function withRetry<T>(
  load: (signal: AbortSignal) => Promise<T>,
  policy: RetryPolicy,
): (signal: AbortSignal) => Promise<T> {
  return async (signal) => {
    for (let attempt = 1; ; attempt += 1) {
      try {
        return await load(signal);
      } catch (error) {
        if (signal.aborted || attempt >= policy.attempts || !policy.retryIf(error)) throw error;
      }
      await delay(policy.delayMs(attempt), policy.scheduler, signal);
    }
  };
}

/**
 * Fails with a "TimeoutError", which spec 23 §7 installs as Error. A value
 * that arrives after the timeout goes to `cleanup`, if the value is owned.
 */
function withTimeout<T>(
  load: (signal: AbortSignal) => Promise<T>,
  ms: number,
  scheduler: SchedulerLike,
  cleanup?: (lateValue: T) => void,
): (signal: AbortSignal) => Promise<T> {
  return (signal) => {
    const inner = new AbortController();
    const forward = (): void => inner.abort(signal.reason);
    const timer = new DelayedTask(scheduler);
    if (signal.aborted) forward();
    else signal.addEventListener("abort", forward, { once: true });
    let timedOut = false;
    return new Promise<T>((resolve, reject) => {
      timer.schedule(ms, () => {
        timedOut = true;
        const timeout = new DOMException(`No result after ${ms} ms.`, "TimeoutError");
        inner.abort(timeout);
        reject(timeout);
      });
      load(inner.signal).then((value) => {
        if (timedOut) cleanup?.(value);
        else resolve(value);
      }, reject);
    }).finally(() => {
      timer.dispose();
      signal.removeEventListener("abort", forward);
    });
  };
}
// docs-snippet:end retry-loader

class Transient extends Error {}

describe("retry loader recipe", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const calls: { signal: AbortSignal; resolve: (v: number) => void; reject: (e: unknown) => void }[] = [];
  beforeEach(() => (calls.length = 0));
  const fetch = (signal: AbortSignal) =>
    new Promise<number>((resolve, reject) => calls.push({ signal, resolve, reject }));
  const policy = (attempts: number, retryIf = (_: unknown) => true): RetryPolicy => ({
    attempts, delayMs: () => 1_000, retryIf, scheduler: asyncScheduler,
  });
  const resource = (loader: (signal: AbortSignal) => Promise<number>, cleanupValue = (_: number) => {}) =>
    new AsyncResourceVM({ name: "m", hub: new MessageHub(), dispatcher: NullDispatcher.INSTANCE, loader, cleanupValue });
  const step = (ms: number) => vi.advanceTimersByTimeAsync(ms);

  it("retries transient failures with backoff and jitter on the scheduler", async () => {
    const scheduler = asyncScheduler;
    const random = vi.fn().mockReturnValueOnce(0).mockReturnValueOnce(1);
    // docs-snippet:start retry-loader-use
    const metrics = new AsyncResourceVM({
      name: "metrics",
      hub: new MessageHub(),
      dispatcher: NullDispatcher.INSTANCE,
      loader: withRetry((signal) => fetch(signal), {
        attempts: 3,
        // 1 s, then 2 s, each with up to 50 % jitter from an injected source.
        delayMs: (attempt) => 1_000 * 2 ** (attempt - 1) * (1 + random() / 2),
        retryIf: (error) => error instanceof Transient,
        scheduler,
      }),
    });
    // docs-snippet:end retry-loader-use
    void metrics.load();
    await step(0);
    calls[0]!.reject(new Transient("busy"));
    await step(999);
    expect(calls).toHaveLength(1);
    await step(1);
    expect(calls).toHaveLength(2); // 1,000 ms with jitter 0
    calls[1]!.reject(new Transient("busy"));
    await step(2_999);
    expect(calls).toHaveLength(2);
    await step(1);
    expect(calls).toHaveLength(3); // 2,000 ms × 1.5
    calls[2]!.reject(new Transient("still busy"));
    await step(10_000);
    expect(calls).toHaveLength(3);
    expect(metrics.state.status).toBe(AsyncResourceStatus.Error);
  });

  it("does not retry a permanent failure", async () => {
    const vm = resource(withRetry(fetch, policy(5, (e) => e instanceof Transient)));
    void vm.load();
    await step(0);
    calls[0]!.reject(new Error("401"));
    await step(5_000);
    expect(calls).toHaveLength(1);
    expect(vm.state.status).toBe(AsyncResourceStatus.Error);
  });

  it("stops at once when cancelled during a delay", async () => {
    const vm = resource(withRetry(fetch, policy(5)));
    void vm.load();
    await step(0);
    calls[0]!.reject(new Transient("busy"));
    await step(10);
    vm.cancel();
    expect(vm.state.status).toBe(AsyncResourceStatus.Idle);
    expect(vi.getTimerCount()).toBe(0);
    await step(5_000);
    expect(calls).toHaveLength(1);
  });

  it("bounds the attempts with a total deadline, and cleans a late value once", async () => {
    const cleaned: number[] = [];
    const clean = (v: number) => void cleaned.push(v);
    const vm = resource(withTimeout(withRetry(fetch, policy(10)), 2_500, asyncScheduler, clean), clean);
    void vm.load();
    await step(0);
    calls[0]!.reject(new Transient("busy"));
    await step(1_000);
    calls[1]!.reject(new Transient("busy"));
    await step(1_000);
    expect(calls).toHaveLength(3);
    await step(500);
    expect(vm.state).toMatchObject({ status: AsyncResourceStatus.Error, error: { name: "TimeoutError" } });
    expect(calls[2]!.signal.aborted).toBe(true);
    await step(5_000);
    expect(calls).toHaveLength(3);
    // A late value after the timeout cannot publish and is cleaned once.
    calls[2]!.resolve(7);
    await step(0);
    expect(vm.state.status).toBe(AsyncResourceStatus.Error);
    expect(cleaned).toEqual([7]);
  });

  it("makes one attempt with attempts: 1", async () => {
    const vm = resource(withRetry(fetch, policy(1)));
    void vm.load();
    await step(0);
    calls[0]!.reject(new Transient("x"));
    await step(5_000);
    expect(calls).toHaveLength(1);
    expect(vm.state.status).toBe(AsyncResourceStatus.Error);
  });
});
