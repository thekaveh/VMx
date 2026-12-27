import { merge, NEVER, Subject, type Observable } from "rxjs";
import { commandTracking, sendRaise } from "../reactive/commandSwitch.js";
import { runLibrary } from "../reactive/nativeSwitch.js";
import { withDisposalSignal } from "./disposalSignal.js";
import type { ICommand } from "./types.js";

/**
 * CompositeCommand — aggregates N inner commands.
 *
 * See spec/04-commands.md §Decorators and ADR-0012.
 */
export class CompositeCommand implements ICommand {
  readonly #inner: readonly ICommand[];
  readonly canExecuteChanged: Observable<void>;
  /** Emits once at disposal, so a binding re-reads `canExecute` (spec §8.4). */
  readonly #disposal = new Subject<void>();
  #disposed = false;

  constructor(...inner: ICommand[]) {
    this.#inner = inner;
    this.canExecuteChanged = withDisposalSignal(
      inner.length === 0 ? NEVER : merge(...inner.map((c) => c.canExecuteChanged)),
      this.#disposal,
    );
    commandTracking?.wrap(this, inner);
  }

  canExecute(): boolean {
    if (this.#disposed) return false;
    // A composite has no frame of its own: a frame that asks follows its raises (R10.7, R10.8).
    commandTracking?.track(this);
    for (const c of this.#inner) if (c.canExecute()) return !this.#isDisposed();
    return false;
  }

  /**
   * Why the composite is blocked (spec 04 §8.1, ADR-0331): null while a child
   * can execute, otherwise the first non-null child reason in child order.
   * Null when disposed, before any child is read.
   */
  blockedReason(): string | null {
    if (this.#disposed || this.canExecute()) return null;
    for (const c of this.#inner) {
      // A child's reason function may dispose the composite (spec 04 §8.4).
      if (this.#isDisposed()) return null;
      const reason = c.blockedReason?.() ?? null;
      if (this.#isDisposed()) return null;
      if (reason !== null) return reason;
    }
    return null;
  }

  execute(): void {
    runLibrary("execute()", "call", () => {
      // A child's predicate or action may dispose the composite; no further
      // child runs once disposal is observed (spec §8.4, ADR-0134).
      for (const c of this.#inner) {
        if (this.#isDisposed()) return;
        if (!c.canExecute() || this.#isDisposed()) continue;
        c.execute();
      }
    });
  }

  /**
   * Make the composite inert (spec §8.4, ADR-0134). Idempotent. Notifies this
   * composite's `canExecuteChanged` subscribers once; subscribers of the inner
   * commands get nothing. The inner commands and their streams stay owned by
   * their creator.
   */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    sendRaise(this, this.#disposal, () => undefined);
  }

  /** Re-reads disposal after a call-out that may have disposed this wrapper. */
  #isDisposed(): boolean {
    return this.#disposed;
  }
}
