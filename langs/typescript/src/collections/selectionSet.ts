/**
 * SelectionSet<TKey> — keyed multi-selection helper beside `Current`.
 *
 * See spec/21-collections.md §11, ADR-0324 and COL-095..COL-097.
 */
import { Subject, type Observable } from "rxjs";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

/** The native node of the keys: `items`, `count` and `contains()` read it (R15.1). */
const ITEMS: readonly string[] = ["items"];

/**
 * Holds the selected keys of a collection in selection order (spec/21 §11).
 *
 * The helper is standalone. It has no source, publishes nothing on a message
 * hub, and never changes `Current` or `IsCurrent`. It names keys, not
 * view-models, so a recycled or disposed view-model carries no stale
 * selection. A range is keys the host passes to {@link addRange} or
 * {@link replace}, and a capacity is a `count` check in the command gate.
 *
 * {@link changed} emits the new {@link items} once for each operation that
 * changes the keys or their order, and nothing for an operation that changes
 * nothing. A change made while a value is being delivered waits until that
 * value has reached every subscriber, so every subscriber sees the changes in
 * order. The helper is used from one thread and takes no locks.
 *
 * @typeParam TKey - The key type. Keys are compared as a `Set` compares them.
 */
export class SelectionSet<TKey> {
  #keys = new Set<TKey>();
  readonly #changes = new Subject<readonly TKey[]>();
  // Changes made while a value is being delivered wait here, so every
  // subscriber sees the changes in order (spec/21 §11.2).
  #pending: (readonly TKey[])[] = [];
  #emitting = false;
  #disposed = false;

  /** The selected keys in selection order: a newly selected key is last. */
  get items(): readonly TKey[] {
    nativeTracking?.track(this, "items");
    return [...this.#keys];
  }

  /** The number of selected keys. */
  get count(): number {
    nativeTracking?.track(this, "items");
    return this.#keys.size;
  }

  /**
   * Emits the new {@link items} once for every effective change. Hot: a new
   * subscriber receives no replayed value. Completes on {@link dispose}.
   */
  get changed(): Observable<readonly TKey[]> {
    return this.#changes.asObservable();
  }

  /** True when `key` is selected. */
  contains(key: TKey): boolean {
    nativeTracking?.track(this, "items");
    return this.#keys.has(key);
  }

  // While native tracking is on, a mutation inside an evaluation frame throws before it changes anything, and one that
  // calls user code or a query runs untracked (R5.7).

  /**
   * Selects `key`. Returns true when this changed the set, and false when `key`
   * was already selected or after {@link dispose}.
   */
  add(key: TKey): boolean {
    nativeTracking?.refuse("add()");
    if (this.#disposed || this.#keys.has(key)) return false;
    this.#keys.add(key);
    this.#emit();
    return true;
  }

  /**
   * Deselects `key`. Returns true when this changed the set, and false when
   * `key` was not selected or after {@link dispose}.
   */
  remove(key: TKey): boolean {
    nativeTracking?.refuse("remove()");
    if (this.#disposed || !this.#keys.delete(key)) return false;
    this.#emit();
    return true;
  }

  /**
   * Selects `key` when it is not selected, and deselects it when it is. Returns
   * the key's new state: true when it is now selected. After {@link dispose}
   * it returns false.
   */
  toggle(key: TKey): boolean {
    return operate("toggle()", this, Self.#toggle, key);
  }

  static #toggle<K>(this: void, set: SelectionSet<K>, key: K): boolean {
    if (set.contains(key)) {
      set.remove(key);
      return false;
    }
    return set.add(key);
  }

  /**
   * Selects each key of `keys` that is not selected yet; a selected key keeps
   * its place. Emits once when any key was added, and does nothing after
   * {@link dispose}.
   */
  addRange(keys: Iterable<TKey>): void {
    operate("addRange()", this, Self.#addRange, keys);
  }

  static #addRange<K>(this: void, set: SelectionSet<K>, keys: Iterable<K>): void {
    // Read the keys before the disposal check: an iterator may dispose the set.
    const incoming = [...keys];
    if (set.#disposed) return;
    let added = false;
    for (const key of incoming) {
      if (set.#keys.has(key)) continue;
      set.#keys.add(key);
      added = true;
    }
    if (added) set.#emit();
  }

  /**
   * Makes `keys` the whole selection, in their order. A repeated key counts
   * once. Does nothing when the selection already holds these keys in this
   * order, or after {@link dispose}.
   */
  replace(keys: Iterable<TKey>): void {
    operate("replace()", this, Self.#replace, keys);
  }

  static #replace<K>(this: void, set: SelectionSet<K>, keys: Iterable<K>): void {
    // Read the keys before the disposal check: an iterator may dispose the set.
    const next = new Set(keys);
    if (set.#disposed || sameOrder(set.#keys, next)) return;
    set.#keys = next;
    set.#emit();
  }

  /**
   * Deselects each selected key for which `keep` returns false. `keep` is
   * called once per selected key, in selection order. Emits once when any key
   * was removed, and does nothing after {@link dispose}.
   */
  retain(keep: (key: TKey) => boolean): void {
    operate("retain()", this, Self.#retain, keep);
  }

  static #retain<K>(this: void, set: SelectionSet<K>, keep: (key: K) => boolean): void {
    if (set.#disposed) return;
    const dropped = [...set.#keys].filter((key) => !keep(key));
    let removed = false;
    for (const key of dropped) {
      if (set.#keys.delete(key)) removed = true;
    }
    if (removed) set.#emit();
  }

  /**
   * Deselects every key. Emits `[]` when the set held a key; otherwise, and
   * after {@link dispose}, it does nothing.
   */
  clear(): void {
    nativeTracking?.refuse("clear()");
    if (this.#disposed || this.#keys.size === 0) return;
    this.#keys.clear();
    this.#emit();
  }

  /**
   * Empties the set without emitting, completes {@link changed}, and makes
   * every later operation a no-op. Idempotent.
   */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<K>(this: void, set: SelectionSet<K>): void {
    if (set.#disposed) return;
    set.#disposed = true;
    const emptied = set.#keys.size > 0;
    set.#keys = new Set<K>();
    nativeTracking?.release(set, emptied ? ITEMS : undefined);
    set.#pending = [];
    set.#changes.complete();
  }

  // Delivers the items after the changes already being delivered. A subscriber
  // that changes the set re-entrantly queues its change behind this one.
  #emit(): void {
    operate(null, this, Self.#publish);
  }

  static #publish<K>(this: void, set: SelectionSet<K>): void {
    // R15.2: also a re-entrant change commits here, before its value waits.
    nativeTracking?.commit(set, ITEMS);
    set.#pending.push(set.items);
    if (set.#emitting) return;
    set.#emitting = true;
    try {
      while (set.#pending.length > 0 && !set.#disposed) {
        set.#changes.next(set.#pending.shift() as readonly K[]);
      }
    } finally {
      set.#emitting = false;
      if (set.#disposed) set.#pending = [];
    }
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof SelectionSet = SelectionSet;

// True when both sets hold the same keys in the same order. A Set stores each
// key once and normalizes -0 to +0, so Object.is compares keys as a Set does.
function sameOrder<TKey>(left: ReadonlySet<TKey>, right: ReadonlySet<TKey>): boolean {
  if (left.size !== right.size) return false;
  const rightKeys = [...right];
  return [...left].every((key, index) => Object.is(key, rightKeys[index]));
}
