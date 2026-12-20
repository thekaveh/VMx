/**
 * RelayCommand and RelayCommandOf<T> — concrete ICommand implementations.
 *
 * See spec/04-commands.md.
 *
 * Behavior contract:
 * - Predicate null → canExecute returns true unconditionally.
 * - Task null → execute is a no-op (no exception raised).
 * - Execute is gated on canExecute: if canExecute() is false, execute returns
 *   immediately without invoking the task (spec fixture row "predicate-false").
 * - Predicate that raises → treated as false (exception does NOT propagate).
 * - Task that raises → exception propagates to the caller of execute.
 * - Trigger emissions fire canExecuteChanged.
 * - raiseCanExecuteChanged emits one imperative re-evaluation notification.
 * - Disposed commands are inert: canExecute returns false and execute is a no-op.
 * - Blocked reason (optional, spec 04 §5.1, ADR-0330): a reason function that
 *   returns non-null makes canExecute false, and blockedReason() returns that
 *   text. blockedReason() is null when disposed, and a reason function that
 *   raises is treated like a predicate that raises.
 * - Builder is immutable (BLD-001): every setter returns a NEW builder instance.
 * - Triggers are additive: multiple .triggers(obs) calls combine into trigger set.
 */
import { Subject, Subscription } from "rxjs";
import type { Observable } from "rxjs";
import type { ICommand, ICommandOf } from "./types.js";

// ---------------------------------------------------------------------------
// Shared body
// ---------------------------------------------------------------------------

/**
 * The relay-command body that RelayCommand (no parameter) and RelayCommandOf<T>
 * (one parameter) share. `A` is the tuple of arguments the predicate, the
 * reason function and the task receive. Not exported: each public class holds
 * one in a `#core` field and delegates to it.
 */
class RelayCore<A extends unknown[]> {
  readonly #task: ((...args: A) => void) | null;
  readonly #predicate: ((...args: A) => boolean) | null;
  readonly #reason: ((...args: A) => string | null) | null;
  readonly #canExecuteChangedSubject = new Subject<void>();
  // Single root Subscription (VMX-094): aggregating the trigger subscriptions
  // makes teardown exception-safe — a throwing child unsubscribe no longer
  // aborts the loop and strands the remaining subscriptions, and the root
  // tears every child down even when one throws.
  readonly #subscriptions = new Subscription();
  #disposed = false;

  constructor(
    task: ((...args: A) => void) | null,
    predicate: ((...args: A) => boolean) | null,
    reason: ((...args: A) => string | null) | null = null,
  ) {
    this.#task = task;
    this.#predicate = predicate;
    this.#reason = reason;
  }

  /**
   * Subscribe each trigger so that an emission calls `onTrigger`. The public
   * class passes its own overridable `raiseCanExecuteChanged`, and calls this
   * only after it has stored the core: a `BehaviorSubject` trigger emits
   * during `subscribe`.
   */
  watch(triggers: Observable<unknown>[], onTrigger: () => void): void {
    for (const t of triggers) {
      this.#subscriptions.add(t.subscribe(() => onTrigger()));
    }
  }

  canExecute(...args: A): boolean {
    if (this.#disposed) return false;
    if (this.#predicate === null && this.#reason === null) return true;
    try {
      const allowed = this.#predicate === null || this.#predicate(...args);
      // A predicate that disposes the command still blocks execution.
      return allowed && this.#reasonText(args) === null && !this.#disposed;
    } catch {
      return false;
    }
  }

  /**
   * Why the command is blocked, or null. Null when disposed, without calling
   * the reason function, and null when the function raises.
   */
  blockedReason(...args: A): string | null {
    if (this.#disposed) return null;
    try {
      return this.#reasonText(args);
    } catch {
      return null;
    }
  }

  /** Run the task without a `canExecute` check; the public class checks first. */
  run(...args: A): void {
    if (this.#task !== null) this.#task(...args);
  }

  get canExecuteChanged(): Observable<void> {
    return this.#canExecuteChangedSubject.asObservable();
  }

  /** Emit one re-evaluation notification without invoking user delegates. */
  raiseCanExecuteChanged(): void {
    if (this.#disposed) return;
    this.#canExecuteChangedSubject.next();
  }

  /** Idempotent: subsequent calls are a no-op. */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    // Complete the subject first so subscribers always observe completion, then
    // tear down every trigger subscription via the root (VMX-094).
    this.#canExecuteChangedSubject.next();
    this.#canExecuteChangedSubject.complete();
    this.#subscriptions.unsubscribe();
  }

  /** The reason function's text, or null when there is none. A raising function throws. */
  #reasonText(args: A): string | null {
    if (this.#reason === null) return null;
    return this.#reason(...args) ?? null;
  }
}

// ---------------------------------------------------------------------------
// RelayCommand (non-parameterized)
// ---------------------------------------------------------------------------

/**
 * The concrete `ICommand` implementation, built with the immutable
 * {@link RelayCommandBuilder}. See spec/04-commands.md §5.
 */
export class RelayCommand implements ICommand {
  readonly #core: RelayCore<[]>;

  constructor(
    task: (() => void) | null,
    predicate: (() => boolean) | null,
    triggers: Observable<unknown>[],
    reason: (() => string | null) | null = null,
  ) {
    this.#core = new RelayCore<[]>(task, predicate, reason);
    this.#core.watch(triggers, () => this.raiseCanExecuteChanged());
  }

  canExecute(): boolean {
    return this.#core.canExecute();
  }

  /** Why the command is blocked, or null (spec 04 §5.1). */
  blockedReason(): string | null {
    return this.#core.blockedReason();
  }

  execute(): void {
    if (!this.canExecute()) return;
    this.#core.run();
  }

  get canExecuteChanged(): Observable<void> {
    return this.#core.canExecuteChanged;
  }

  /** Emit one re-evaluation notification without invoking user delegates. */
  raiseCanExecuteChanged(): void {
    this.#core.raiseCanExecuteChanged();
  }

  /** Idempotent: subsequent calls are a no-op. */
  dispose(): void {
    this.#core.dispose();
  }

  static builder(): RelayCommandBuilder {
    return new RelayCommandBuilder(null, null, []);
  }
}

/** Builds a {@link RelayCommand}. Its build() validates the required fields (spec/10-builders.md). */
export class RelayCommandBuilder {
  readonly #task: (() => void) | null;
  readonly #predicate: (() => boolean) | null;
  readonly #triggers: readonly Observable<unknown>[];
  readonly #reason: (() => string | null) | null;

  constructor(
    task: (() => void) | null,
    predicate: (() => boolean) | null,
    triggers: readonly Observable<unknown>[],
    reason: (() => string | null) | null = null,
  ) {
    this.#task = task;
    this.#predicate = predicate;
    this.#triggers = triggers;
    this.#reason = reason;
  }

  task(fn: () => void): RelayCommandBuilder {
    return new RelayCommandBuilder(fn, this.#predicate, this.#triggers, this.#reason);
  }

  predicate(fn: () => boolean): RelayCommandBuilder {
    return new RelayCommandBuilder(this.#task, fn, this.#triggers, this.#reason);
  }

  /** Sets the reason function. A non-null result makes `canExecute()` false. */
  blockedReason(fn: () => string | null): RelayCommandBuilder {
    return new RelayCommandBuilder(this.#task, this.#predicate, this.#triggers, fn);
  }

  triggers(obs: Observable<unknown>): RelayCommandBuilder {
    return new RelayCommandBuilder(
      this.#task,
      this.#predicate,
      [...this.#triggers, obs],
      this.#reason,
    );
  }

  build(): RelayCommand {
    return new RelayCommand(
      this.#task,
      this.#predicate,
      [...this.#triggers],
      this.#reason,
    );
  }
}

// ---------------------------------------------------------------------------
// RelayCommandOf<T> (parameterized)
// ---------------------------------------------------------------------------

/**
 * The parameterized form of {@link RelayCommand}: its task, predicate and
 * blocked reason take a parameter of type `T`. See spec/04-commands.md §5.
 */
export class RelayCommandOf<T> implements ICommandOf<T> {
  readonly #core: RelayCore<[parameter: T]>;

  constructor(
    task: ((p: T) => void) | null,
    predicate: ((p: T) => boolean) | null,
    triggers: Observable<unknown>[],
    reason: ((p: T) => string | null) | null = null,
  ) {
    this.#core = new RelayCore<[parameter: T]>(task, predicate, reason);
    this.#core.watch(triggers, () => this.raiseCanExecuteChanged());
  }

  canExecute(parameter: T): boolean {
    return this.#core.canExecute(parameter);
  }

  /** Why the command is blocked for `parameter`, or null (spec 04 §5.1). */
  blockedReason(parameter: T): string | null {
    return this.#core.blockedReason(parameter);
  }

  execute(parameter: T): void {
    if (!this.canExecute(parameter)) return;
    this.#core.run(parameter);
  }

  get canExecuteChanged(): Observable<void> {
    return this.#core.canExecuteChanged;
  }

  /** Emit one re-evaluation notification without invoking user delegates. */
  raiseCanExecuteChanged(): void {
    this.#core.raiseCanExecuteChanged();
  }

  /** Idempotent: subsequent calls are a no-op. */
  dispose(): void {
    this.#core.dispose();
  }

  /**
   * Starts an empty builder. A `task` argument sets the task, as `.task()` does,
   * so `T` is inferred from it (ADR-0328).
   */
  static builder<T>(task?: (p: T) => void): RelayCommandOfBuilder<T> {
    const b = new RelayCommandOfBuilder<T>(null, null, []);
    return arguments.length === 0 ? b : b.task(task as (p: T) => void);
  }
}

/** Builds a {@link RelayCommandOf}. Its build() validates the required fields (spec/10-builders.md). */
export class RelayCommandOfBuilder<T> {
  readonly #task: ((p: T) => void) | null;
  readonly #predicate: ((p: T) => boolean) | null;
  readonly #triggers: readonly Observable<unknown>[];
  readonly #reason: ((p: T) => string | null) | null;

  constructor(
    task: ((p: T) => void) | null,
    predicate: ((p: T) => boolean) | null,
    triggers: readonly Observable<unknown>[],
    reason: ((p: T) => string | null) | null = null,
  ) {
    this.#task = task;
    this.#predicate = predicate;
    this.#triggers = triggers;
    this.#reason = reason;
  }

  task(fn: (p: T) => void): RelayCommandOfBuilder<T> {
    return new RelayCommandOfBuilder(fn, this.#predicate, this.#triggers, this.#reason);
  }

  predicate(fn: (p: T) => boolean): RelayCommandOfBuilder<T> {
    return new RelayCommandOfBuilder(this.#task, fn, this.#triggers, this.#reason);
  }

  /** Sets the reason function. It receives the same parameter as the predicate. */
  blockedReason(fn: (p: T) => string | null): RelayCommandOfBuilder<T> {
    return new RelayCommandOfBuilder(this.#task, this.#predicate, this.#triggers, fn);
  }

  triggers(obs: Observable<unknown>): RelayCommandOfBuilder<T> {
    return new RelayCommandOfBuilder(
      this.#task,
      this.#predicate,
      [...this.#triggers, obs],
      this.#reason,
    );
  }

  build(): RelayCommandOf<T> {
    return new RelayCommandOf<T>(
      this.#task,
      this.#predicate,
      [...this.#triggers],
      this.#reason,
    );
  }
}
