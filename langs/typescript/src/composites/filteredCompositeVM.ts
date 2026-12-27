import { Subject, Subscription } from "rxjs";
import type { Observable } from "rxjs";
import { makeCollectionChangedEvent } from "../collections/collectionChangedEvent.js";
import type { CollectionChangedEvent } from "../collections/collectionChangedEvent.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import type { CompositeVMBase } from "./compositeVMBase.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

const VISIBLE = ["visible"] as const;
const CURRENT = ["current"] as const;

export enum FilteredCursorPolicy {
  SnapToFirst = "snapToFirst",
  Clear = "clear",
  /** @deprecated Behaves exactly like {@link FilteredCursorPolicy.Clear}; use `Clear` (ADR-0443). */
  PreserveIfVisible = "preserveIfVisible",
}

export interface FilteredCompositeOptions<VM extends ComponentVMBase> {
  readonly predicate?: (vm: VM) => boolean;
  readonly comparer?: (a: VM, b: VM) => number;
  readonly cursorPolicy?: FilteredCursorPolicy;
  readonly deferInitialRecompute?: boolean;
}

/**
 * FilteredCompositeVM — visible projection over a CompositeVM source.
 */
export class FilteredCompositeVM<VM extends ComponentVMBase> {
  protected readonly source: CompositeVMBase<VM>;
  protected predicate: (vm: VM) => boolean;
  protected comparer: ((a: VM, b: VM) => number) | null;
  readonly #cursorPolicy: FilteredCursorPolicy;
  readonly #changed = new Subject<void>();
  readonly #collectionChanged = new Subject<CollectionChangedEvent>();
  readonly #subscription: Subscription;
  #visible: VM[] = [];
  #current: VM | null = null;
  #disposed = false;
  #wrap = false;

  constructor(
    source: CompositeVMBase<VM>,
    options: FilteredCompositeOptions<VM> = {},
  ) {
    this.source = source;
    this.predicate = options.predicate ?? (() => true);
    this.comparer = options.comparer ?? null;
    this.#cursorPolicy = options.cursorPolicy ?? FilteredCursorPolicy.SnapToFirst;
    this.#subscription = source.collectionChanged.subscribe(() => this._recompute());
    if (options.deferInitialRecompute !== true) {
      try {
        this._recompute();
      } catch (error) {
        // Detach before the failure propagates, so the unreachable filter
        // never runs again (#1324).
        this.dispose();
        throw error;
      }
    }
  }

  // `visible` and `current` are native nodes (R15.1). `visibleCount` and iteration read the node of `visible`. A
  // recompute commits them after it stored the projection, and a cursor change after it stored `current`, each before
  // `collectionChanged` and `changed` deliver (R15.2).

  get visible(): VM[] {
    nativeTracking?.track(this, "visible");
    return [...this.#visible];
  }

  get visibleCount(): number {
    nativeTracking?.track(this, "visible");
    return this.#visible.length;
  }

  get current(): VM | null {
    nativeTracking?.track(this, "current");
    return this.#current;
  }

  set current(value: VM | null) {
    this.setCurrent(value);
  }

  /**
   * With `wrap` on, next on the last visible item selects the first, and
   * previous on the first selects the last (spec 06 §9, ADR-0333). Setting it
   * never changes `current` or fires `changed`, and a disposed view stores it.
   */
  get wrap(): boolean {
    return this.#wrap;
  }

  set wrap(value: boolean) {
    this.#wrap = value;
  }

  get changed(): Observable<void> {
    return this.#changed.asObservable();
  }

  /**
   * One `reset` after each projection recompute, published before `changed`.
   * A change of `current` alone publishes nothing. Completes on `dispose()`.
   * This is the paging source shape of spec 21 §5.5 (ADR-0305).
   */
  get collectionChanged(): Observable<CollectionChangedEvent> {
    return this.#collectionChanged.asObservable();
  }

  /** Enumerates the visible projection in view order. */
  [Symbol.iterator](): Iterator<VM> {
    nativeTracking?.track(this, "visible");
    return [...this.#visible][Symbol.iterator]();
  }

  // Each projection or cursor change is one library publication while native tracking is on (R5.7, R15.2): it runs
  // untracked, and inside an evaluation frame it throws before it changes anything. The bodies are static, so that a view carries no
  // private-method brand (no new per-instance memory).

  setPredicate(predicate: (vm: VM) => boolean): void {
    operate("setPredicate()", this, Self.#setPredicate, predicate);
  }

  static #setPredicate<T extends ComponentVMBase>(
    this: void,
    view: FilteredCompositeVM<T>,
    predicate: (vm: T) => boolean,
  ): void {
    // A disposed projection stays frozen (disposal contract, DISP-006).
    if (view.#disposed) return;
    // A throwing predicate leaves the previous predicate, projection, and
    // current in place (the recompute computes before it assigns).
    const previous = view.predicate;
    view.predicate = predicate;
    try {
      view._recompute();
    } catch (error: unknown) {
      view.predicate = previous;
      throw error;
    }
  }

  /**
   * Sets the order of the visible items, or clears it with `null`. Items that
   * compare equal keep source order. A change is a projection recompute.
   */
  setComparer(comparer: ((a: VM, b: VM) => number) | null): void {
    operate("setComparer()", this, Self.#setComparer, comparer);
  }

  static #setComparer<T extends ComponentVMBase>(
    this: void,
    view: FilteredCompositeVM<T>,
    comparer: ((a: T, b: T) => number) | null,
  ): void {
    // A disposed projection stays frozen (disposal contract, DISP-006).
    if (view.#disposed) return;
    // A throwing comparer leaves the previous comparer, projection, and
    // current in place (the recompute computes before it assigns).
    const previous = view.comparer;
    view.comparer = comparer;
    try {
      view._recompute();
    } catch (error: unknown) {
      view.comparer = previous;
      throw error;
    }
  }

  /**
   * Reruns the projection recompute with the current predicate and comparer,
   * so a predicate that reads state outside the source is evaluated again.
   * Publishes as a predicate change does: one reset, then one `changed`. A
   * disposed view ignores it, and a throwing predicate leaves `visible` and
   * `current` in place (spec 06 §9, `COMP-061`, ADR-0307).
   */
  refresh(): void {
    operate("refresh()", this, (view) => {
      view._recompute();
    });
  }

  setCurrent(item: VM | null): void {
    operate("setCurrent()", this, Self.#setCurrent, item);
  }

  static #setCurrent<T extends ComponentVMBase>(this: void, view: FilteredCompositeVM<T>, item: T | null): void {
    if (view.#disposed) return;
    if (item !== null && !view.#visible.includes(item)) {
      throw new Error("current must be null or a visible item");
    }
    if (view.#current === item) return;
    view.#current = item;
    nativeTracking?.commit(view, CURRENT);
    view.#changed.next();
  }

  moveToNextVisible(): void {
    operate("moveToNextVisible()", this, Self.#moveToNextVisible);
  }

  static #moveToNextVisible<T extends ComponentVMBase>(this: void, view: FilteredCompositeVM<T>): void {
    if (view.#disposed) return;
    if (view.#visible.length === 0) {
      view.setCurrent(null);
      return;
    }
    if (view.#current === null || !view.#visible.includes(view.#current)) {
      view.setCurrent(view.#visible[0] ?? null);
      return;
    }
    const index = view.#visible.indexOf(view.#current);
    const last = view.#visible.length - 1;
    const next = index === last ? (view.#wrap ? 0 : index) : index + 1;
    view.setCurrent(view.#visible[next] ?? null);
  }

  moveToPreviousVisible(): void {
    operate("moveToPreviousVisible()", this, Self.#moveToPreviousVisible);
  }

  static #moveToPreviousVisible<T extends ComponentVMBase>(this: void, view: FilteredCompositeVM<T>): void {
    if (view.#disposed) return;
    if (view.#visible.length === 0) {
      view.setCurrent(null);
      return;
    }
    if (view.#current === null || !view.#visible.includes(view.#current)) {
      view.setCurrent(view.#visible[0] ?? null);
      return;
    }
    const index = view.#visible.indexOf(view.#current);
    const previous = index === 0 ? (view.#wrap ? view.#visible.length - 1 : 0) : index - 1;
    view.setCurrent(view.#visible[previous] ?? null);
  }

  /** Selects the first visible item, or null when the projection is empty. */
  moveToFirstVisible(): void {
    if (this.#disposed) return;
    this.setCurrent(this.#visible[0] ?? null);
  }

  /** Selects the last visible item, or null when the projection is empty. */
  moveToLastVisible(): void {
    if (this.#disposed) return;
    this.setCurrent(this.#visible[this.#visible.length - 1] ?? null);
  }

  protected orderedVisible(): VM[] {
    const visible = [...this.source].filter((vm) => this.predicate(vm));
    // Array.prototype.sort is stable, so equal items keep source order.
    if (this.comparer !== null) visible.sort(this.comparer);
    return visible;
  }

  protected _recompute(): void {
    // One library publication, also for a change of the source and for the first recompute (R5.7, R15.2).
    operate(null, this, Self.#recompute);
  }

  static #recompute<T extends ComponentVMBase>(this: void, view: FilteredCompositeVM<T>): void {
    if (view.#disposed) return;
    view.#visible = view.orderedVisible();
    const previous = view.#current;
    if (previous === null || !view.#visible.includes(previous)) {
      view.#current =
        view.#cursorPolicy === FilteredCursorPolicy.SnapToFirst
          ? (view.#visible[0] ?? null)
          : null;
    }
    nativeTracking?.commit(view, VISIBLE);
    if (view.#current !== previous) nativeTracking?.commit(view, CURRENT);
    view.#collectionChanged.next(makeCollectionChangedEvent("reset"));
    view.#changed.next();
  }

  dispose(): void {
    // R5.7: refused inside an evaluation frame while native tracking is on.
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<T extends ComponentVMBase>(this: void, view: FilteredCompositeVM<T>): void {
    if (view.#disposed) return;
    view.#disposed = true;
    nativeTracking?.release(view);
    view.#subscription.unsubscribe();
    view.#changed.complete();
    view.#collectionChanged.complete();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof FilteredCompositeVM = FilteredCompositeVM;
