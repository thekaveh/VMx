import { Observable, Subject } from "rxjs";

import { type CollectionChangedEvent, makeCollectionChangedEvent } from "./collectionChangedEvent.js";
import { emittedIndex, indexOutOfRange } from "./emittedIndex.js";
import { MEMBERSHIP } from "./observableMembership.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

// ── Payload shapes ────────────────────────────────────────────────────────────

export interface ItemAddedEvent<T> {
  readonly item: T;
  readonly index: number;
}

export interface ItemRemovedEvent<T> {
  readonly item: T;
  /** Index of the item before it was removed. */
  readonly index: number;
}

export interface ItemReplacedEvent<T> {
  readonly newItem: T;
  readonly oldItem: T;
  readonly index: number;
}

// ── ObservableList ────────────────────────────────────────────────────────────

/**
 * ObservableList<T> — granular per-mutation event observable list.
 *
 * Exposes four RxJS Subjects for strongly typed mutation streams:
 *   - itemAdded     — emits { item, index } on push/insert
 *   - itemRemoved   — emits { item, index } (index before removal) on remove
 *   - itemReplaced  — emits { newItem, oldItem, index } on replace
 *   - reset         — emits void on clear or batch completion
 *   - collectionChanged — emits one reset-action CollectionChangedEvent per
 *                     effective change, after the granular event and before
 *                     "Count" (spec/21-collections.md §3.2, ADR-0304)
 *
 * A propertyChanged Subject emits the property name ("Count") after every
 * mutation that changes Count (add and remove; not replace). This ordering
 * is normative per spec §3.3 and ADR-0026.
 *
 * withBatch(callback) invokes the callback, suppresses granular events, and
 * fires a single reset on completion (ref-counted for nested calls).
 *
 * See spec/21-collections.md §3 and ADR-0026.
 */
export class ObservableList<T> {
  #items: T[] = [];
  #batchDepth = 0;
  #mutatedInBatch = false;
  #countAtBatchStart = 0;

  readonly #itemAdded = new Subject<ItemAddedEvent<T>>();
  readonly #itemRemoved = new Subject<ItemRemovedEvent<T>>();
  readonly #itemReplaced = new Subject<ItemReplacedEvent<T>>();
  readonly #reset = new Subject<void>();
  readonly #collectionChanged = new Subject<CollectionChangedEvent>();
  readonly #propertyChanged = new Subject<string>();

  // ── Observables ─────────────────────────────────────────────────────────────

  /** Emits when an item is added. Payload: { item, index }. */
  get itemAdded(): Observable<ItemAddedEvent<T>> {
    return this.#itemAdded.asObservable();
  }

  /** Emits when an item is removed. Payload: { item, index } (index before removal). */
  get itemRemoved(): Observable<ItemRemovedEvent<T>> {
    return this.#itemRemoved.asObservable();
  }

  /** Emits when an item is replaced. Payload: { newItem, oldItem, index }. */
  get itemReplaced(): Observable<ItemReplacedEvent<T>> {
    return this.#itemReplaced.asObservable();
  }

  /** Emits (void) on clear or when a batch completes with mutations. */
  get reset(): Observable<void> {
    return this.#reset.asObservable();
  }

  /**
   * Emits once for each effective change, as a reset-action
   * CollectionChangedEvent: a signal that the list changed, not a delta.
   * Ordering: after the granular event and before "Count". Suppressed inside a
   * batch; the outermost batch exit that mutated the list emits it once.
   * No-op calls (clear of an empty list, empty replaceAll of an empty list) emit nothing.
   * See spec/21-collections.md §3.2 and ADR-0304.
   */
  get collectionChanged(): Observable<CollectionChangedEvent> {
    return this.#collectionChanged.asObservable();
  }

  /**
   * Emits the property name whenever a property changes.
   * Emits "Count" after every add and remove (not after replace).
   * Ordering: granular event fires before propertyChanged("Count") — normative.
   */
  get propertyChanged(): Observable<string> {
    return this.#propertyChanged.asObservable();
  }

  // ── Length ───────────────────────────────────────────────────────────────────

  get length(): number {
    nativeTracking?.track(this, "length");
    return this.#items.length;
  }

  at(index: number): T | undefined {
    nativeTracking?.track(this, "length");
    return this.#items.at(index);
  }

  toArray(): T[] {
    nativeTracking?.track(this, "length");
    return [...this.#items];
  }

  [Symbol.iterator](): IterableIterator<T> {
    nativeTracking?.track(this, "length");
    return this.#items[Symbol.iterator]();
  }

  // ── Mutations ────────────────────────────────────────────────────────────────
  // While native tracking is on, a mutation inside an evaluation frame throws before it changes anything (R5.7).

  /** Append an item to the end of the list. */
  push(item: T): void {
    nativeTracking?.refuse("push()");
    const index = this.#items.length;
    this.#items.push(item);
    this.#onAdded(item, index);
  }

  /**
   * Insert an item at the given index (`length` appends).
   * Throws RangeError if index is out of range — `splice` would otherwise
   * silently normalize/clamp while the emitted payload carried the raw index.
   */
  insert(index: number, item: T): void {
    nativeTracking?.refuse("insert()");
    index = this.#integralIndex(index);
    if (index < 0 || index > this.#items.length) {
      throw indexOutOfRange(index);
    }
    this.#items.splice(index, 0, item);
    this.#onAdded(item, index);
  }

  /** Remove and return the last item, or undefined if empty. */
  pop(): T | undefined {
    nativeTracking?.refuse("pop()");
    if (this.#items.length === 0) return undefined;
    const index = this.#items.length - 1;
    const item = this.#itemAt(index);
    this.#items.pop();
    this.#onRemoved(item, index);
    return item;
  }

  /**
   * Remove the item at *index*.
   * Throws RangeError if index is out of range.
   */
  removeAt(index: number): void {
    nativeTracking?.refuse("removeAt()");
    index = this.#integralIndex(index);
    if (index < 0 || index >= this.#items.length) {
      throw indexOutOfRange(index);
    }
    const item = this.#itemAt(index);
    this.#items.splice(index, 1);
    this.#onRemoved(item, index);
  }

  /**
   * Remove the first occurrence of *item*.
   * Returns true if the item was found and removed, false otherwise.
   */
  remove(item: T): boolean {
    nativeTracking?.refuse("remove()");
    const index = this.#items.indexOf(item);
    if (index === -1) return false;
    this.#items.splice(index, 1);
    this.#onRemoved(item, index);
    return true;
  }

  /**
   * Replace the item at *index* with *newItem*.
   * Throws RangeError if index is out of range.
   */
  replace(index: number, newItem: T): void {
    nativeTracking?.refuse("replace()");
    index = this.#integralIndex(index);
    if (index < 0 || index >= this.#items.length) {
      throw indexOutOfRange(index);
    }
    const oldItem = this.#itemAt(index);
    this.#items[index] = newItem;
    this.#onReplaced(newItem, oldItem, index);
  }

  /**
   * Replace the complete contents from a snapshot of *items*.
   * Empty-to-empty is the only no-op; every other replacement emits one reset,
   * followed by "Count" only when the cardinality changed.
   */
  replaceAll(items: Iterable<T>): void {
    operate("replaceAll()", this, Self.#replaceAll, items);
  }

  static #replaceAll<V>(this: void, list: ObservableList<V>, items: Iterable<V>): void {
    const snapshot = [...items];
    const oldCount = list.#items.length;
    if (oldCount === 0 && snapshot.length === 0) return;

    list.#items = snapshot;
    if (list.#markedInBatch()) return;
    nativeTracking?.commit(list, MEMBERSHIP);
    list.#emitReset();
    // Compared after the deliveries: the snapshot is the live array, which an observer can change.
    if (oldCount !== snapshot.length) list.#propertyChanged.next("Count");
  }

  /** Remove all items and emit reset (and "Count" when it changed). */
  clear(): void {
    nativeTracking?.refuse("clear()");
    // Clearing an empty list is a no-op: emit neither Reset nor Count
    // (ADR-0037 §2.2, mirroring the empty-batch precedent).
    if (this.#items.length === 0) return;
    this.#items.length = 0;
    if (!this.#markedInBatch()) this.#publish(this.#reset, undefined, true);
  }

  // ── Batch ────────────────────────────────────────────────────────────────────

  /**
   * Execute *callback*, suppressing granular events during execution.
   * On completion of the outermost batch (ref-counted), a single reset fires
   * if any mutations occurred. If the count changed, propertyChanged("Count")
   * also fires (spec §3.3).
   */
  withBatch(callback: () => void): void {
    // One write (R15.2). The writes of the callback, which is user code, deliver as they happen.
    operate("withBatch()", this, Self.#withBatch, callback, "mutation");
  }

  static #withBatch<V>(this: void, list: ObservableList<V>, callback: () => void): void {
    if (list.#batchDepth === 0) {
      list.#countAtBatchStart = list.#items.length;
    }
    list.#batchDepth++;
    try {
      callback();
    } finally {
      list.#batchDepth--;
      if (list.#batchDepth === 0 && list.#mutatedInBatch) {
        const finalCount = list.#items.length;
        list.#mutatedInBatch = false;
        operate(null, list, Self.#emitBatch, finalCount);
      }
    }
  }

  static #emitBatch<V>(this: void, list: ObservableList<V>, finalCount: number): void {
    list.#emitReset();
    // Emit Count notification only if count actually changed (spec §3.3).
    if (finalCount !== list.#countAtBatchStart) {
      list.#propertyChanged.next("Count");
    }
  }

  // ── Internal ─────────────────────────────────────────────────────────────────

  /** Rejects a non-integer index; returns it with -0 replaced by +0 (#769). */
  #integralIndex(index: number): number {
    if (!Number.isInteger(index)) {
      throw new RangeError(`Index must be an integer, got ${String(index)}`);
    }
    return emittedIndex(index);
  }

  /**
   * Single localized element accessor. Callers already validate the
   * index; this re-checks for a genuinely out-of-range index (turning a silent
   * `undefined` into a loud `RangeError`) and centralizes the one `as T` cast
   * that `noUncheckedIndexedAccess` otherwise forces at each read site. A
   * legitimately-stored `undefined` at an in-range index is returned unchanged.
   */
  #itemAt(index: number): T {
    const item = this.#items[index];
    if (item === undefined && (index < 0 || index >= this.#items.length)) {
      throw indexOutOfRange(index);
    }
    return item as T;
  }

  #onAdded(item: T, index: number): void {
    if (!this.#markedInBatch()) this.#publish(this.#itemAdded, { item, index }, true);
  }

  #onRemoved(item: T, index: number): void {
    if (!this.#markedInBatch()) this.#publish(this.#itemRemoved, { item, index }, true);
  }

  #onReplaced(newItem: T, oldItem: T, index: number): void {
    // Count does not change on replace — no propertyChanged("Count")
    if (!this.#markedInBatch()) this.#publish(this.#itemReplaced, { newItem, oldItem, index }, false);
  }

  #emitReset(): void {
    this.#reset.next();
    this.#collectionChanged.next(makeCollectionChangedEvent("reset"));
  }

  /** Marks an open batch as mutated; its exit emits. Returns false outside a batch. */
  #markedInBatch(): boolean {
    if (this.#batchDepth === 0) return false;
    this.#mutatedInBatch = true;
    // R15.2: committed here, so reads inside the batch are fresh; the batch settles once, when it exits.
    nativeTracking?.commit(this, MEMBERSHIP);
    return true;
  }

  /** Publishes one mutation; with native tracking on, as one library operation (R15.2). */
  #publish<E>(granular: Subject<E>, event: E, countChanged: boolean): void {
    const native = nativeTracking;
    if (native === null) this.#emit(granular, event, countChanged);
    else native.run(null, "publication", () => {
      this.#emit(granular, event, countChanged);
    });
  }

  /** The commit, the granular event, the any-change signal, then "Count" when it changed (spec/21 §3.2, §3.3). */
  #emit<E>(granular: Subject<E>, event: E, countChanged: boolean): void {
    nativeTracking?.commit(this, MEMBERSHIP);
    granular.next(event);
    this.#collectionChanged.next(makeCollectionChangedEvent("reset"));
    if (countChanged) this.#propertyChanged.next("Count");
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ObservableList = ObservableList;
