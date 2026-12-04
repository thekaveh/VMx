/**
 * Shared test helpers for the TypeScript suite (#1890).
 *
 * Test-only. This module is not part of the published package or of the
 * `@thekaveh/vmx/testing` sub-path (`src/testing`). Its name does not end in
 * `.test.ts`, so Vitest does not collect it as a test file.
 */
import { config } from "rxjs";
import { MessageHub, RxDispatcher } from "../../src/index.js";

/** A new message hub. */
export function makeHub() {
  return new MessageHub();
}

/** An immediate dispatcher: both channels run at once (spec/02 §6.1). */
export function makeDispatcher() {
  return RxDispatcher.immediate();
}

/**
 * A scheduler stub that queues work until a test runs it. Work that a run
 * schedules waits for the next run call, except in `runAll`, which runs until
 * the queue is empty.
 */
export class DeferredScheduler {
  #work: Array<() => void> = [];

  schedule(work: () => void): { unsubscribe(): void } {
    this.#work.push(work);
    return { unsubscribe() {} };
  }

  /** The number of queued work items. */
  get pending(): number {
    return this.#work.length;
  }

  /** Run the work queued so far; work it schedules waits for the next call. */
  runOne(): void {
    const batch = this.#work;
    this.#work = [];
    for (const work of batch) work();
  }

  /** Run work until none is queued. */
  runAll(): void {
    while (this.#work.length > 0) this.runOne();
  }

  /** Run the oldest queued work only. */
  runFirst(): void {
    this.#work.shift()?.();
  }

  /** Run the newest queued work only. */
  runLast(): void {
    this.#work.pop()?.();
  }
}

/**
 * Runs `act`, waits one macrotask, and returns the unhandled-error reports that
 * rxjs raised in that window. The previous handler is restored before it
 * returns, so a later report goes to the handler that `tests/setup.ts`
 * installs. A synchronous `act` is not awaited, so the wait is scheduled in the
 * same tick as `act`, as before.
 */
export async function withUnhandledErrors(act: () => unknown): Promise<unknown[]> {
  const unhandled: unknown[] = [];
  const previous = config.onUnhandledError;
  config.onUnhandledError = (error) => unhandled.push(error);
  try {
    const pending = act();
    if (pending instanceof Promise) await pending;
    await new Promise((resolve) => setTimeout(resolve, 0));
  } finally {
    config.onUnhandledError = previous;
  }
  return unhandled;
}
