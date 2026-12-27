import { Subject, Subscription } from "rxjs";
import type { Observable } from "rxjs";
import { commandTracking, sendRaise } from "../reactive/commandSwitch.js";
import { driverRun } from "../reactive/driverSwitch.js";
import { nativeTracking, operate, runLibrary } from "../reactive/nativeSwitch.js";
import { reportUnhandled } from "../services/reportUnhandled.js";
import type { IAsyncCommand } from "./types.js";

const IS_EXECUTING: readonly string[] = ["isExecuting"];

/** The asynchronous work of an `AsyncRelayCommand`. `signal` aborts when the run is cancelled. */
export type AsyncTask = (signal: AbortSignal) => Promise<void>;
type CancellationOrigin = "command" | "external";

/**
 * AsyncRelayCommand — a cancellable async ICommand implementation.
 *
 * See spec/04-commands.md §10 (async command cancellation), ADR-0056.
 *
 * Behavior contract:
 * - The task receives an `AbortSignal` linked to both `cancel()` (an internal
 *   `AbortController`) and any external signal passed to `executeAsync`.
 * - Predicate null → canExecute returns true when idle.
 * - While an execution is in flight, canExecute returns false (so the command
 *   cannot double-run) and canExecuteChanged fires when the in-flight state flips
 *   on start and on completion.
 * - Blocked reason (optional, spec 04 §5.1, ADR-0330): a reason function that
 *   returns non-null makes canExecute false. blockedReason() is null while the
 *   command is disposed or in flight, and a reason function that raises is
 *   treated like a predicate that raises.
 * - Cancellation is NON-THROWING by default (DIA-007 alignment): the awaited
 *   `executeAsync` resolves on cancel. Opt into rejection via `throwOnCancel()`.
 * - A rejecting task (non-cancellation) propagates to the awaiter of
 *   `executeAsync`; on the fire-and-forget `execute()` path — which has no caller
 *   to propagate to — it is routed to the `errors` observable instead of becoming
 *   an unhandled rejection (mirrors ConfirmationDecoratorCommand, ADR-0049).
 * - `whenIdle()` waits until the run in flight has settled: its body has ended,
 *   the in-flight state is clear and the completion canExecuteChanged was sent
 *   (spec/04 §10.7).
 * - Builder is immutable (BLD-001): every setter returns a NEW builder instance.
 */
export class AsyncRelayCommand implements IAsyncCommand {
  readonly #task: AsyncTask | null;
  readonly #predicate: (() => boolean) | null;
  readonly #reason: (() => string | null) | null;
  readonly #throwOnCancel: boolean;
  readonly #canExecuteChangedSubject = new Subject<void>();
  readonly #errorsSubject = new Subject<unknown>();
  // Single root Subscription (VMX-094): exception-safe trigger teardown.
  readonly #subscriptions = new Subscription();
  #controller: AbortController | null = null;
  #evaluatingPredicate = false;
  #isExecuting = false;
  #disposed = false;
  // First cancellation channel to affect the current execution. A later command
  // cancel must not retroactively hide an already-external cancellation.
  #cancellationOrigin: CancellationOrigin | null = null;
  /** Resolves when the run that was admitted last has settled (spec/04 §10.7). Null before the first run. */
  #settled: Promise<void> | null = null;

  constructor(
    task: AsyncTask | null,
    predicate: (() => boolean) | null,
    triggers: Observable<unknown>[],
    throwOnCancel: boolean,
    reason: (() => string | null) | null = null,
  ) {
    this.#task = task;
    this.#predicate = predicate;
    this.#reason = reason;
    this.#throwOnCancel = throwOnCancel;
    for (const t of triggers) {
      this.#subscriptions.add(
        t.subscribe(() => this.raiseCanExecuteChanged()),
      );
    }
  }

  get isExecuting(): boolean {
    // A native node of registered reactive state (R10.5, R15.1).
    nativeTracking?.track(this, "isExecuting");
    return this.#isExecuting;
  }

  get canExecuteChanged(): Observable<void> {
    return this.#canExecuteChangedSubject.asObservable();
  }

  /**
   * Emit one re-evaluation notification without evaluating the predicate or task.
   * Valid while idle or in flight; a no-op after disposal.
   */
  raiseCanExecuteChanged(): void {
    if (this.#disposed) return;
    sendRaise(this, this.#canExecuteChangedSubject);
  }

  /**
   * Surfaces a fault from the fire-and-forget `execute()` path (a rejecting task
   * that is not a cancellation). Await `executeAsync` to handle the error inline.
   * Cancellations never reach this channel. Completes on `dispose()`.
   */
  get errors(): Observable<unknown> {
    return this.#errorsSubject.asObservable();
  }

  canExecute(): boolean {
    if (this.#disposed || this.#evaluatingPredicate) return false;
    if (this.#isExecuting) {
      commandTracking?.track(this);
      return false;
    }
    const check = (): boolean => {
      this.#evaluatingPredicate = true;
      try {
        // The reason function runs only after the predicate allows execution.
        if (this.#predicate !== null && !this.#predicate()) return false;
        // This reads `#isExecuting`, never the native node, which is no input of the predicate (R10.2).
        return this.#isAdmissionStillValid() && this.#reasonText() === null;
      } finally {
        this.#evaluatingPredicate = false;
      }
    };
    if (commandTracking !== null) return commandTracking.run(this, check);
    try {
      return check();
    } catch {
      return false;
    }
  }

  /**
   * Why the command is blocked, or null (spec 04 §5.1). Null while the command
   * is disposed or in flight, and null when the reason function raises.
   */
  blockedReason(): string | null {
    if (this.#disposed) return null;
    commandTracking?.track(this);
    if (this.#isExecuting) return null;
    try {
      return this.#reasonText();
    } catch {
      return null;
    }
  }

  execute(): void {
    // A keyed driver hands over its own run, so a failure of it takes this route (R14.7).
    void (driverRun === null ? this.executeAsync() : driverRun).catch((err: unknown) => {
      if (this.#disposed) return;
      if (isCancellationError(err)) return;
      this.#errorsSubject.next(err);
    });
  }

  executeAsync(externalSignal?: AbortSignal): Promise<void> {
    // Not async, so that a refusal inside an evaluation frame is thrown at the call (R5.7).
    return runLibrary("executeAsync()", "call", () => this.#run(externalSignal));
  }

  async #run(externalSignal?: AbortSignal): Promise<void> {
    if (this.#task === null) return;
    if (!this.canExecute()) return;
    this.#cancellationOrigin = null;

    const controller = new AbortController();
    this.#controller = controller;
    let externalAbortListener: (() => void) | null = null;
    if (externalSignal !== undefined) {
      if (externalSignal.aborted) {
        this.#cancellationOrigin = "external";
        controller.abort(externalSignal.reason);
      } else {
        externalAbortListener = () => {
          this.#cancellationOrigin ??= "external";
          controller.abort(externalSignal.reason);
        };
        externalSignal.addEventListener(
          "abort",
          externalAbortListener,
          { once: true },
        );
      }
    }

    // Each run has its own settlement: a subscriber of the completion notification can start the next run.
    let settle!: () => void;
    this.#settled = new Promise<void>((resolve) => {
      settle = resolve;
    });
    // With native tracking on, the publication of the start can fail (R9.6). It then ends the run like a failed task.
    const tracked = nativeTracking !== null;
    if (!tracked) Self.#setExecuting(this, true);
    try {
      if (tracked) operate(null, this, Self.#setExecuting, true);
      await this.#task(controller.signal);
    } catch (err) {
      // Non-throwing default (DIA-007 alignment): swallow only a cancellation we
      // requested through the command's own channel (cancel()/dispose()) unless
      // throwing is opted in. A cancellation from the externally-supplied signal
      // remains external even if cancel() follows, and is re-raised per spec/04
      // §10.3; arbitrary task faults after abort still propagate.
      if (this.#wasCommandCancellation() && isCancellationError(err)) {
        if (this.#throwOnCancel) {
          throw err;
        }
      } else {
        throw err;
      }
    } finally {
      if (externalAbortListener !== null) {
        externalSignal?.removeEventListener("abort", externalAbortListener);
      }
      this.#controller = null;
      this.#cancellationOrigin = null;
      try {
        operate(null, this, Self.#setExecuting, false);
      } finally {
        settle();
      }
    }
  }

  /** Stores the in-flight state, commits its native node, then raises `canExecuteChanged` (R10.5, R15.2). */
  static #setExecuting(this: void, command: AsyncRelayCommand, executing: boolean): void {
    command.#isExecuting = executing;
    // R15.1: a command that is disposed while it runs keeps its node until the run's completion commits here.
    if (command.#disposed) nativeTracking?.release(command, IS_EXECUTING);
    else nativeTracking?.commit(command, IS_EXECUTING);
    if (!executing) {
      command.raiseCanExecuteChanged();
      return;
    }
    // The start is stream-fed: a subclass that fails here does not stop the run (spec 03 §3.6, ADR-0276).
    try {
      command.raiseCanExecuteChanged();
    } catch (err) {
      reportUnhandled(err);
    }
  }

  cancel(): void {
    runLibrary("cancel()", "call", () => {
      if (!this.#isExecuting) return;
      this.#cancellationOrigin ??= "command";
      this.#controller?.abort();
    });
  }

  /**
   * Waits until the run in flight has settled (spec/04 §10.7, ADR-0468).
   *
   * A run has settled when its body has ended, `isExecuting` is false and the
   * completion `canExecuteChanged` was sent. The wait covers the run that was
   * admitted last before this call; a run admitted later is not waited for, so
   * the command can be executing again when the promise resolves. On an idle
   * command the promise is already resolved, also after `dispose()`.
   *
   * It cancels nothing and never rejects. To stop a run and wait for it, call
   * `cancel()` first. The body of the run must not await it: the run cannot
   * settle before its body ends.
   */
  whenIdle(): Promise<void> {
    return this.#settled ?? Promise.resolve();
  }

  #wasCommandCancellation(): boolean {
    return this.#cancellationOrigin === "command";
  }

  #isAdmissionStillValid(): boolean {
    return !this.#disposed && !this.#isExecuting;
  }

  /** The reason function's text, or null when there is none. A raising function throws. */
  #reasonText(): string | null {
    return this.#reason?.() ?? null;
  }

  /** Idempotent: subsequent calls are a no-op. */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    runLibrary(null, "call", () => {
      if (this.#isExecuting) this.#cancellationOrigin ??= "command";
      else nativeTracking?.release(this);
      this.#controller?.abort();
      // One final notification once the command is inert (spec/04 §10.2, CMD-025).
      // The cancelled run's completion notification is dropped by raiseCanExecuteChanged.
      sendRaise(this, this.#canExecuteChangedSubject, () => {
        this.#errorsSubject.complete();
        this.#subscriptions.unsubscribe();
      });
    });
  }

  static builder(): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(null, null, [], false);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof AsyncRelayCommand = AsyncRelayCommand;

/** Builds an {@link AsyncRelayCommand}. Its build() validates the required fields (spec/10-builders.md). */
export class AsyncRelayCommandBuilder {
  readonly #task: AsyncTask | null;
  readonly #predicate: (() => boolean) | null;
  readonly #reason: (() => string | null) | null;
  readonly #triggers: readonly Observable<unknown>[];
  readonly #throwOnCancel: boolean;

  constructor(
    task: AsyncTask | null,
    predicate: (() => boolean) | null,
    triggers: readonly Observable<unknown>[],
    throwOnCancel: boolean,
    reason: (() => string | null) | null = null,
  ) {
    this.#task = task;
    this.#predicate = predicate;
    this.#triggers = triggers;
    this.#throwOnCancel = throwOnCancel;
    this.#reason = reason;
  }

  task(fn: AsyncTask): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(
      fn,
      this.#predicate,
      this.#triggers,
      this.#throwOnCancel,
      this.#reason,
    );
  }

  predicate(fn: () => boolean): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(
      this.#task,
      fn,
      this.#triggers,
      this.#throwOnCancel,
      this.#reason,
    );
  }

  /** Sets the reason function. A non-null result makes `canExecute()` false. */
  blockedReason(fn: () => string | null): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(
      this.#task,
      this.#predicate,
      this.#triggers,
      this.#throwOnCancel,
      fn,
    );
  }

  triggers(obs: Observable<unknown>): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(
      this.#task,
      this.#predicate,
      [...this.#triggers, obs],
      this.#throwOnCancel,
      this.#reason,
    );
  }

  throwOnCancel(value = true): AsyncRelayCommandBuilder {
    return new AsyncRelayCommandBuilder(
      this.#task,
      this.#predicate,
      this.#triggers,
      value,
      this.#reason,
    );
  }

  build(): AsyncRelayCommand {
    return new AsyncRelayCommand(
      this.#task,
      this.#predicate,
      [...this.#triggers],
      this.#throwOnCancel,
      this.#reason,
    );
  }
}

function isCancellationError(err: unknown): boolean {
  return typeof err === "object"
    && err !== null
    && "name" in err
    && (err as { readonly name?: unknown }).name === "AbortError";
}
