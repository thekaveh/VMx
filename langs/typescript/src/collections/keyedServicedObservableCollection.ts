import { Observable, Subject } from "rxjs";
import type { Subscription } from "rxjs";
import type { IMessageHub } from "../services/messageHub.js";
import { CollectionChangedMessage } from "../messages/collectionChanged.js";
import { MEMBERSHIP, type ObservableMembershipSource } from "./observableMembership.js";
import { emittedIndex, indexOutOfRange } from "./emittedIndex.js";
import { resolveSpliceStart } from "./spliceStart.js";
import { copyItems, nativeTracking, operate } from "../reactive/nativeSwitch.js";

export interface KeyedServicedObservableCollectionOptions<TKey, TItem> {
  readonly keyOf: (item: TItem) => TKey;
  readonly hub?: IMessageHub | null;
}

/**
 * Ordered serviced collection with expected O(1) captured-key lookup.
 *
 * Items remain caller-owned. Every mutation settles the ordered items,
 * captured keys, and key-to-index map before local and optional hub delivery.
 *
 * See spec/21-collections.md §§2.8–2.14 and ADR-0097.
 */
export class KeyedServicedObservableCollection<TKey, TItem>
  implements ObservableMembershipSource<TItem>
{
  readonly #keyOf: (item: TItem) => TKey;
  readonly #hub: IMessageHub | null;
  readonly #subject = new Subject<CollectionChangedMessage<TItem>>();
  #items: TItem[] = [];
  #keys: TKey[] = [];
  #indexByKey = new Map<TKey, number>();

  constructor(options: KeyedServicedObservableCollectionOptions<TKey, TItem>) {
    this.#keyOf = options.keyOf;
    this.#hub = options.hub ?? null;
  }

  get collectionChanged(): Observable<CollectionChangedMessage<TItem>> {
    return this.#subject.asObservable();
  }

  get length(): number {
    nativeTracking?.track(this, "length");
    return this.#items.length;
  }

  at(index: number): TItem | undefined {
    nativeTracking?.track(this, "length");
    return this.#items.at(index);
  }

  toArray(): TItem[] {
    nativeTracking?.track(this, "length");
    return [...this.#items];
  }

  [Symbol.iterator](): IterableIterator<TItem> {
    nativeTracking?.track(this, "length");
    return this.#items[Symbol.iterator]();
  }

  snapshot(): readonly TItem[] {
    return this.toArray();
  }

  subscribeMembership(callback: () => void): Subscription {
    return this.#subject.subscribe(() => callback());
  }

  get(key: TKey): TItem | undefined {
    nativeTracking?.track(this, "length");
    const index = this.#indexByKey.get(key);
    return index === undefined ? undefined : this.#items[index];
  }

  has(key: TKey): boolean {
    nativeTracking?.track(this, "length");
    return this.#indexByKey.has(key);
  }

  // While native tracking is on, a mutation inside an evaluation frame throws before it changes anything (R5.7).

  push(item: TItem): void {
    nativeTracking?.refuse("push()");
    const key = this.#project(item);
    this.#throwIfDuplicate(key);
    const index = this.#items.length;
    this.#items.push(item);
    this.#keys.push(key);
    this.#indexByKey.set(key, index);
    this.#emit(CollectionChangedMessage.forAdd(this, item, index));
  }

  pop(): TItem | undefined {
    nativeTracking?.refuse("pop()");
    if (this.#items.length === 0) return undefined;
    const index = this.#items.length - 1;
    const item = this.#items[index] as TItem;
    const key = this.#keys[index] as TKey;
    this.#items.pop();
    this.#keys.pop();
    this.#indexByKey.delete(key);
    this.#emit(CollectionChangedMessage.forRemove(this, item, index));
    return item;
  }

  remove(item: TItem): boolean {
    nativeTracking?.refuse("remove()");
    const index = this.#items.indexOf(item);
    if (index === -1) return false;
    this.#removeAt(index);
    return true;
  }

  removeAt(index: number): void {
    nativeTracking?.refuse("removeAt()");
    index = this.#validateIndex(index);
    this.#removeAt(index);
  }

  delete(key: TKey): boolean {
    nativeTracking?.refuse("delete()");
    const index = this.#indexByKey.get(key);
    if (index === undefined) return false;
    this.#removeAt(index);
    return true;
  }

  /**
   * Apply native Array.splice normalization to an atomic candidate state.
   * Retained memberships keep their captured keys; inserted items are projected
   * once before commit and may reuse keys removed by the same operation.
   */
  splice(start: number, deleteCount?: number, ...newItems: TItem[]): TItem[] {
    nativeTracking?.refuse("splice()");
    const deleteCountProvided = arguments.length >= 2;
    const insertedKeys = newItems.map((item) => this.#project(item));
    const candidateItems = [...this.#items];
    const candidateKeys = [...this.#keys];
    const resolvedStart = resolveSpliceStart(start, candidateItems.length);
    let removedItems: TItem[];

    if (deleteCountProvided) {
      const effectiveDeleteCount = deleteCount ?? 0;
      removedItems = candidateItems.splice(start, effectiveDeleteCount, ...newItems);
      candidateKeys.splice(start, effectiveDeleteCount, ...insertedKeys);
    } else {
      removedItems = candidateItems.splice(start);
      candidateKeys.splice(start);
    }

    const candidateIndex = this.#buildIndex(candidateKeys);
    if (removedItems.length === 0 && newItems.length === 0) return removedItems;

    this.#items = candidateItems;
    this.#keys = candidateKeys;
    this.#indexByKey = candidateIndex;
    if (removedItems.length === 1 && newItems.length === 0) {
      this.#emit(
        CollectionChangedMessage.forRemove(
          this,
          removedItems[0] as TItem,
          resolvedStart,
        ),
      );
    } else {
      this.#emit(CollectionChangedMessage.forReset(this));
    }
    return removedItems;
  }

  replace(index: number, newItem: TItem): void {
    nativeTracking?.refuse("replace()");
    index = this.#validateIndex(index);
    const newKey = this.#project(newItem);
    const owner = this.#indexByKey.get(newKey);
    if (owner !== undefined && owner !== index) this.#throwDuplicate();
    this.#replaceAt(index, newItem, newKey);
  }

  setAt(index: number, newItem: TItem): void {
    this.replace(index, newItem);
  }

  replaceAll(items: Iterable<TItem>): void {
    nativeTracking?.refuse("replaceAll()");
    const snapshot = copyItems(items);
    const keys = snapshot.map((item) => this.#project(item));
    const indexByKey = this.#buildIndex(keys);
    if (this.#items.length === 0 && snapshot.length === 0) return;

    this.#items = snapshot;
    this.#keys = keys;
    this.#indexByKey = indexByKey;
    this.#emit(CollectionChangedMessage.forReset(this));
  }

  move(fromIndex: number, toIndex: number): void {
    nativeTracking?.refuse("move()");
    fromIndex = this.#validateIndex(fromIndex);
    toIndex = this.#validateIndex(toIndex);
    if (fromIndex === toIndex) return;

    const item = this.#items[fromIndex] as TItem;
    const key = this.#keys[fromIndex] as TKey;
    this.#items.splice(fromIndex, 1);
    this.#keys.splice(fromIndex, 1);
    this.#items.splice(toIndex, 0, item);
    this.#keys.splice(toIndex, 0, key);
    this.#indexByKey = this.#buildIndex(this.#keys);
    this.#emit(
      CollectionChangedMessage.forMove(this, item, fromIndex, toIndex),
    );
  }

  clear(): void {
    nativeTracking?.refuse("clear()");
    if (this.#items.length === 0) return;
    this.#items = [];
    this.#keys = [];
    this.#indexByKey = new Map<TKey, number>();
    this.#emit(CollectionChangedMessage.forReset(this));
  }

  upsert(item: TItem): boolean {
    nativeTracking?.refuse("upsert()");
    const key = this.#project(item);
    const index = this.#indexByKey.get(key);
    if (index === undefined) {
      const insertionIndex = this.#items.length;
      this.#items.push(item);
      this.#keys.push(key);
      this.#indexByKey.set(key, insertionIndex);
      this.#emit(CollectionChangedMessage.forAdd(this, item, insertionIndex));
      return true;
    }

    this.#replaceAt(index, item, key);
    return false;
  }

  /** The key of `item`. The projection is user code, so a mutation calls it untracked (R5.7). */
  #project(item: TItem): TKey {
    const native = nativeTracking;
    return native === null ? this.#keyOf(item) : native.untracked(() => this.#keyOf(item));
  }

  #removeAt(index: number): void {
    const item = this.#items[index] as TItem;
    this.#items.splice(index, 1);
    this.#keys.splice(index, 1);
    this.#indexByKey = this.#buildIndex(this.#keys);
    this.#emit(CollectionChangedMessage.forRemove(this, item, index));
  }

  #replaceAt(index: number, newItem: TItem, newKey: TKey): void {
    const oldItem = this.#items[index] as TItem;
    const oldKey = this.#keys[index] as TKey;
    this.#items[index] = newItem;
    this.#keys[index] = newKey;
    this.#indexByKey.delete(oldKey);
    this.#indexByKey.set(newKey, index);
    this.#emit(
      CollectionChangedMessage.forReplace(this, newItem, oldItem, index),
    );
  }

  #buildIndex(keys: readonly TKey[]): Map<TKey, number> {
    const result = new Map<TKey, number>();
    keys.forEach((key, index) => {
      if (result.has(key)) this.#throwDuplicate();
      result.set(key, index);
    });
    return result;
  }

  #throwIfDuplicate(key: TKey): void {
    if (this.#indexByKey.has(key)) this.#throwDuplicate();
  }

  #throwDuplicate(): never {
    throw new Error("Duplicate key in KeyedServicedObservableCollection");
  }

  #emit(message: CollectionChangedMessage<TItem>): void {
    operate(null, this, Self.#publish, message);
  }

  /** The native node commits (R15.2), then the local subscribers, then the hub after the producer flush (R9.8). */
  static #publish<K, V>(
    this: void,
    collection: KeyedServicedObservableCollection<K, V>,
    message: CollectionChangedMessage<V>,
  ): void {
    nativeTracking?.commit(collection, MEMBERSHIP);
    collection.#subject.next(message);
    nativeTracking?.flush(collection);
    collection.#hub?.send(message);
  }

  /** Rejects an index outside the items; returns it with -0 as +0 (#769). */
  #validateIndex(index: number): number {
    if (
      !Number.isInteger(index) ||
      index < 0 ||
      index >= this.#items.length
    ) {
      throw indexOutOfRange(index);
    }
    return emittedIndex(index);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof KeyedServicedObservableCollection = KeyedServicedObservableCollection;
