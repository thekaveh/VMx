/**
 * SelectionSet<TKey> — keyed multi-selection helper beside `Current`.
 *
 * See spec/21-collections.md §11, ADR-0324 and COL-095..COL-097.
 */
import { Subject, type Observable } from "rxjs";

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
    return [...this.#keys];
  }

  /** The number of selected keys. */
  get count(): number {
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
    return this.#keys.has(key);
  }

  /**
   * Selects `key`. Returns true when this changed the set, and false when `key`
   * was already selected or after {@link dispose}.
   */
  add(key: TKey): boolean {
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
    if (this.contains(key)) {
      this.remove(key);
      return false;
    }
    return this.add(key);
  }

  /**
   * Selects each key of `keys` that is not selected yet; a selected key keeps
   * its place. Emits once when any key was added, and does nothing after
   * {@link dispose}.
   */
  addRange(keys: Iterable<TKey>): void {
    // Read the keys before the disposal check: an iterator may dispose the set.
    const incoming = [...keys];
    if (this.#disposed) return;
    let added = false;
    for (const key of incoming) {
      if (this.#keys.has(key)) continue;
      this.#keys.add(key);
      added = true;
    }
    if (added) this.#emit();
  }

  /**
   * Makes `keys` the whole selection, in their order. A repeated key counts
   * once. Does nothing when the selection already holds these keys in this
   * order, or after {@link dispose}.
   */
  replace(keys: Iterable<TKey>): void {
    // Read the keys before the disposal check: an iterator may dispose the set.
    const next = new Set(keys);
    if (this.#disposed || sameOrder(this.#keys, next)) return;
    this.#keys = next;
    this.#emit();
  }

  /**
   * Deselects each selected key for which `keep` returns false. `keep` is
   * called once per selected key, in selection order. Emits once when any key
   * was removed, and does nothing after {@link dispose}.
   */
  retain(keep: (key: TKey) => boolean): void {
    if (this.#disposed) return;
    const dropped = [...this.#keys].filter((key) => !keep(key));
    let removed = false;
    for (const key of dropped) {
      if (this.#keys.delete(key)) removed = true;
    }
    if (removed) this.#emit();
  }

  /**
   * Deselects every key. Emits `[]` when the set held a key; otherwise, and
   * after {@link dispose}, it does nothing.
   */
  clear(): void {
    if (this.#disposed || this.#keys.size === 0) return;
    this.#keys.clear();
    this.#emit();
  }

  /**
   * Empties the set without emitting, completes {@link changed}, and makes
   * every later operation a no-op. Idempotent.
   */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#keys = new Set<TKey>();
    this.#pending = [];
    this.#changes.complete();
  }

  // Delivers the items after the changes already being delivered. A subscriber
  // that changes the set re-entrantly queues its change behind this one.
  #emit(): void {
    this.#pending.push(this.items);
    if (this.#emitting) return;
    this.#emitting = true;
    try {
      while (this.#pending.length > 0 && !this.#disposed) {
        this.#changes.next(this.#pending.shift() as readonly TKey[]);
      }
    } finally {
      this.#emitting = false;
      if (this.#disposed) this.#pending = [];
    }
  }
}

// True when both sets hold the same keys in the same order. A Set stores each
// key once and normalizes -0 to +0, so Object.is compares keys as a Set does.
function sameOrder<TKey>(left: ReadonlySet<TKey>, right: ReadonlySet<TKey>): boolean {
  if (left.size !== right.size) return false;
  const rightKeys = [...right];
  return [...left].every((key, index) => Object.is(key, rightKeys[index]));
}
