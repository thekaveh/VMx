/**
 * DecoratorCommand — wraps a single inner command with pre/post + extra-predicate.
 *
 * See spec/04-commands.md §Decorators and ADR-0012.
 */
import { Subject, type Observable } from "rxjs";
import { withDisposalSignal } from "./disposalSignal.js";
import type { ICommand } from "./types.js";

export interface DecoratorCommandOptions {
  preExecute?: () => void;
  postExecute?: () => void;
  extraPredicate?: () => boolean;
}

export class DecoratorCommand implements ICommand {
  readonly #inner: ICommand;
  readonly #pre: (() => void) | null;
  readonly #post: (() => void) | null;
  readonly #extra: (() => boolean) | null;
  /** Emits once at disposal, so a binding re-reads `canExecute` (spec §8.4). */
  readonly #disposal = new Subject<void>();
  #disposed = false;

  constructor(inner: ICommand, opts: DecoratorCommandOptions = {}) {
    this.#inner = inner;
    this.#pre = opts.preExecute ?? null;
    this.#post = opts.postExecute ?? null;
    this.#extra = opts.extraPredicate ?? null;
  }

  get canExecuteChanged(): Observable<void> {
    return withDisposalSignal(this.#inner.canExecuteChanged, this.#disposal);
  }

  canExecute(): boolean {
    if (this.#disposed || !this.#inner.canExecute()) return false;
    if (this.#extra === null) return !this.#isDisposed();
    try {
      // The extra predicate may dispose the decorator.
      return this.#extra() && !this.#isDisposed();
    } catch {
      return false;
    }
  }

  /**
   * Why the decorator is blocked (spec 04 §8.2, ADR-0331): its inner command's
   * reason. Null when disposed, before the inner command is read, and null
   * when the inner reason read disposes the decorator (spec 04 §8.4).
   */
  blockedReason(): string | null {
    if (this.#disposed) return null;
    const reason = this.#inner.blockedReason?.() ?? null;
    return this.#isDisposed() ? null : reason;
  }

  execute(): void {
    if (!this.canExecute()) return;
    if (this.#pre) this.#pre();
    let innerFailure: { readonly error: unknown } | null = null;
    try {
      // The pre-action may dispose the decorator: skip the inner command, but
      // keep the admitted pre/post pair balanced (spec §8.4, ADR-0134).
      if (!this.#isDisposed()) this.#inner.execute();
    } catch (error) {
      innerFailure = { error };
    }
    // post runs once on every exit path, so that a "busy" flag set in
    // preExecute always gets cleared; the inner failure wins (spec §8.4).
    try {
      if (this.#post) this.#post();
    } catch (postError) {
      if (innerFailure === null) throw postError;
    }
    if (innerFailure !== null) throw innerFailure.error;
  }

  /**
   * Make the decorator inert (spec §8.4, ADR-0134). Idempotent. Notifies this
   * decorator's `canExecuteChanged` subscribers once; subscribers of the inner
   * command get nothing. The inner command and its stream stay owned by its
   * creator.
   */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#disposal.next();
    this.#disposal.complete();
  }

  /** Re-reads disposal after a call-out that may have disposed this wrapper. */
  #isDisposed(): boolean {
    return this.#disposed;
  }
}
