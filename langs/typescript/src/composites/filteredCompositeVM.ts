import { Subject, Subscription } from "rxjs";
import type { Observable } from "rxjs";
import { makeCollectionChangedEvent } from "../collections/collectionChangedEvent.js";
import type { CollectionChangedEvent } from "../collections/collectionChangedEvent.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import type { CompositeVMBase } from "./compositeVMBase.js";

export enum FilteredCursorPolicy {
  SnapToFirst = "snapToFirst",
  Clear = "clear",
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

  get visible(): VM[] {
    return [...this.#visible];
  }

  get visibleCount(): number {
    return this.#visible.length;
  }

  get current(): VM | null {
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
    return [...this.#visible][Symbol.iterator]();
  }

  setPredicate(predicate: (vm: VM) => boolean): void {
    // A disposed projection stays frozen (disposal contract, DISP-006).
    if (this.#disposed) return;
    // A throwing predicate leaves the previous predicate, projection, and
    // current in place (the recompute computes before it assigns).
    const previous = this.predicate;
    this.predicate = predicate;
    try {
      this._recompute();
    } catch (error: unknown) {
      this.predicate = previous;
      throw error;
    }
  }

  /**
   * Sets the order of the visible items, or clears it with `null`. Items that
   * compare equal keep source order. A change is a projection recompute.
   */
  setComparer(comparer: ((a: VM, b: VM) => number) | null): void {
    // A disposed projection stays frozen (disposal contract, DISP-006).
    if (this.#disposed) return;
    // A throwing comparer leaves the previous comparer, projection, and
    // current in place (the recompute computes before it assigns).
    const previous = this.comparer;
    this.comparer = comparer;
    try {
      this._recompute();
    } catch (error: unknown) {
      this.comparer = previous;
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
    this._recompute();
  }

  setCurrent(item: VM | null): void {
    if (this.#disposed) return;
    if (item !== null && !this.#visible.includes(item)) {
      throw new Error("current must be null or a visible item");
    }
    if (this.#current === item) return;
    this.#current = item;
    this.#changed.next();
  }

  moveToNextVisible(): void {
    if (this.#disposed) return;
    if (this.#visible.length === 0) {
      this.setCurrent(null);
      return;
    }
    if (this.#current === null || !this.#visible.includes(this.#current)) {
      this.setCurrent(this.#visible[0] ?? null);
      return;
    }
    const index = this.#visible.indexOf(this.#current);
    const last = this.#visible.length - 1;
    const next = index === last ? (this.#wrap ? 0 : index) : index + 1;
    this.setCurrent(this.#visible[next] ?? null);
  }

  moveToPreviousVisible(): void {
    if (this.#disposed) return;
    if (this.#visible.length === 0) {
      this.setCurrent(null);
      return;
    }
    if (this.#current === null || !this.#visible.includes(this.#current)) {
      this.setCurrent(this.#visible[0] ?? null);
      return;
    }
    const index = this.#visible.indexOf(this.#current);
    const previous = index === 0 ? (this.#wrap ? this.#visible.length - 1 : 0) : index - 1;
    this.setCurrent(this.#visible[previous] ?? null);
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
    if (this.#disposed) return;
    this.#visible = this.orderedVisible();
    if (this.#current !== null && !this.#visible.includes(this.#current)) {
      this.#current =
        this.#cursorPolicy === FilteredCursorPolicy.SnapToFirst
          ? (this.#visible[0] ?? null)
          : null;
    } else if (this.#current === null && this.#cursorPolicy === FilteredCursorPolicy.SnapToFirst) {
      this.#current = this.#visible[0] ?? null;
    }
    this.#collectionChanged.next(makeCollectionChangedEvent("reset"));
    this.#changed.next();
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#subscription.unsubscribe();
    this.#changed.complete();
    this.#collectionChanged.complete();
  }
}
