import { AsyncSubject, type Observable } from "rxjs";
import { operate } from "../reactive/nativeSwitch.js";

/**
 * VM-backed modal result primitive.
 */
export class ModalVM<T> {
  readonly #cancellationResult: T;
  #result: T | null = null;
  #isDismissed = false;
  readonly #completion: Promise<T>;
  #resolve!: (result: T) => void;
  readonly #dismissed = new AsyncSubject<T>();

  constructor(cancellationResult: T) {
    this.#cancellationResult = cancellationResult;
    this.#completion = new Promise<T>((resolve) => {
      this.#resolve = resolve;
    });
  }

  /** Result used when the modal is cancelled or disposed. */
  get cancellationResult(): T {
    return this.#cancellationResult;
  }

  /** Dismissal result, or `null` before dismissal. */
  get result(): T | null {
    return this.#result;
  }

  /** True after dismissal or disposal. */
  get isDismissed(): boolean {
    return this.#isDismissed;
  }

  /** Promise resolved when the modal is dismissed. */
  get completion(): Promise<T> {
    return this.#completion;
  }

  /**
   * One-shot dismissal signal: the result, then completion. It emits inside
   * `dismiss`, after the state is set, so a subscriber sees the dismissal before
   * `dismiss` returns (DIA-014, DIA-015, ADR-0319). A subscriber that joins
   * later receives the stored result at once.
   */
  get dismissed(): Observable<T> {
    return this.#dismissed.asObservable();
  }

  /** Complete the modal with `result`. Idempotent. */
  dismiss(result: T): void {
    // R5.7: untracked, and refused inside an evaluation frame, while native tracking is on.
    operate("dismiss()", this, Self.#dismiss, result);
  }

  static #dismiss<V>(this: void, modal: ModalVM<V>, result: V): void {
    if (modal.#isDismissed) return;
    modal.#result = result;
    modal.#isDismissed = true;
    modal.#dismissed.next(result);
    modal.#dismissed.complete();
    modal.#resolve(result);
  }

  /** Cancel the modal with `cancellationResult`. Idempotent. */
  dispose(): void {
    this.dismiss(this.#cancellationResult);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ModalVM = ModalVM;
