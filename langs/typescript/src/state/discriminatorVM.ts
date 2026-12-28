import { Observable, Subject } from "rxjs";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

const ACTIVE_KEY: readonly string[] = ["activeKey"];
const MODAL_DEPTH: readonly string[] = ["modalDepth"];

/**
 * DiscriminatorVM — owns one active key with modal precedence helpers.
 */
export class DiscriminatorVM<TKey> {
  #activeKey: TKey;
  readonly #modalStack: TKey[] = [];
  readonly #activeChanged = new Subject<TKey>();
  // Key changes made while a key is delivered wait here, so every subscriber receives
  // the keys in order (ADR-0474, spec/22).
  #pending: TKey[] = [];
  #emitting = false;
  #disposed = false;

  constructor(initial: TKey) {
    this.#activeKey = initial;
  }

  get activeKey(): TKey {
    // A native node of registered reactive state, as is modalDepth (R15.1).
    nativeTracking?.track(this, "activeKey");
    return this.#activeKey;
  }

  get activeChanged(): Observable<TKey> {
    return this.#activeChanged.asObservable();
  }

  get modalDepth(): number {
    nativeTracking?.track(this, "modalDepth");
    return this.#modalStack.length;
  }

  isActive(key: TKey): boolean {
    nativeTracking?.track(this, "activeKey");
    return Object.is(this.#activeKey, key) || this.#activeKey === key;
  }

  // Each mutation is one library operation while native tracking is on (R5.7, R15.2). Each change of the modal stack
  // commits modalDepth where it is made, also when activeChanged emits nothing.

  setActiveKey(key: TKey): void {
    operate("setActiveKey()", this, Self.#setActiveKey, key);
  }

  static #setActiveKey<K>(this: void, vm: DiscriminatorVM<K>, key: K): void {
    if (vm.#disposed) return;
    vm.#emptyModalStack();
    vm.#setActiveKeyPreservingModals(key);
  }

  #setActiveKeyPreservingModals(key: TKey): void {
    if (this.isActive(key)) return;
    this.#activeKey = key;
    nativeTracking?.commit(this, ACTIVE_KEY);
    this.#emitKey(key);
  }

  #emitKey(key: TKey): void {
    this.#pending.push(key);
    if (this.#emitting) return;
    this.#emitting = true;
    try {
      while (this.#pending.length > 0) {
        this.#activeChanged.next(this.#pending.shift() as TKey);
      }
    } finally {
      this.#emitting = false;
    }
  }

  #emptyModalStack(): void {
    if (this.#modalStack.length === 0) return;
    this.#modalStack.length = 0;
    nativeTracking?.commit(this, MODAL_DEPTH);
  }

  modalOpen(modalKey: TKey): void {
    operate("modalOpen()", this, Self.#modalOpen, modalKey);
  }

  static #modalOpen<K>(this: void, vm: DiscriminatorVM<K>, modalKey: K): void {
    if (vm.#disposed) return;
    vm.#modalStack.push(vm.#activeKey);
    nativeTracking?.commit(vm, MODAL_DEPTH);
    vm.#setActiveKeyPreservingModals(modalKey);
  }

  modalClose(): void {
    operate("modalClose()", this, Self.#modalClose);
  }

  static #modalClose<K>(this: void, vm: DiscriminatorVM<K>): void {
    if (vm.#disposed || vm.#modalStack.length === 0) return;
    const previous = vm.#modalStack.pop() as K;
    nativeTracking?.commit(vm, MODAL_DEPTH);
    vm.#setActiveKeyPreservingModals(previous);
  }

  clearModals(): void {
    operate("clearModals()", this, Self.#clearModals);
  }

  static #clearModals<K>(this: void, vm: DiscriminatorVM<K>): void {
    if (!vm.#disposed) vm.#emptyModalStack();
  }

  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<K>(this: void, vm: DiscriminatorVM<K>): void {
    if (vm.#disposed) return;
    vm.#disposed = true;
    // The key changes that wait are dropped (ADR-0474 §2).
    vm.#pending = [];
    vm.#emptyModalStack();
    nativeTracking?.release(vm);
    vm.#activeChanged.complete();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof DiscriminatorVM = DiscriminatorVM;
