import { Subject, type Observable } from "rxjs";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

/** The native node of the pending keys: `count` and `isEmpty` read it (R15.1). */
const COUNT: readonly string[] = ["count"];

/** The kind of pending change of one key. */
type Kind = "added" | "changed" | "removed";

/** The changes taken from a {@link ChangeSet}, each list in first-mark order. */
export interface ChangeSetDiff<TKey> {
  readonly added: readonly TKey[];
  readonly changed: readonly TKey[];
  readonly removed: readonly TKey[];
}

/**
 * Collects keyed change marks between two {@link ChangeSet.take} calls; marks
 * of one key coalesce (spec/21 §10.1, ADR-0309). Publishes nothing on a
 * message hub.
 */
export class ChangeSet<TKey> {
  #entries = new Map<TKey, Kind>();
  readonly #pending = new Subject<void>();
  #disposed = false;

  /** Number of keys with a pending change. */
  get count(): number {
    nativeTracking?.track(this, "count");
    return this.#entries.size;
  }

  /** True when no key has a pending change. */
  get isEmpty(): boolean {
    nativeTracking?.track(this, "count");
    return this.#entries.size === 0;
  }

  /** Emits when a mark makes the empty set non-empty. Hot; completes on dispose. */
  get pending(): Observable<void> {
    return this.#pending.asObservable();
  }

  // While native tracking is on, a mark, take() and dispose() inside an evaluation frame throw before they change
  // anything (R5.7).

  /** Marks `key` as added since the last take. */
  markAdded(key: TKey): void {
    this.#mark("markAdded()", key, "added");
  }

  /** Marks `key` as changed since the last take. */
  markChanged(key: TKey): void {
    this.#mark("markChanged()", key, "changed");
  }

  /** Marks `key` as removed since the last take. */
  markRemoved(key: TKey): void {
    this.#mark("markRemoved()", key, "removed");
  }

  /** Returns the pending changes and clears them; later marks go to the next take. */
  take(): ChangeSetDiff<TKey> {
    return operate("take()", this, Self.#take);
  }

  static #take<K>(this: void, set: ChangeSet<K>): ChangeSetDiff<K> {
    const entries = set.#entries;
    set.#entries = new Map<K, Kind>();
    if (entries.size > 0) nativeTracking?.commit(set, COUNT);
    const added: K[] = [];
    const changed: K[] = [];
    const removed: K[] = [];
    for (const [key, kind] of entries) {
      if (kind === "added") added.push(key);
      else if (kind === "changed") changed.push(key);
      else removed.push(key);
    }
    return { added, changed, removed };
  }

  /** Clears the pending changes and completes {@link pending}. Idempotent. */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<K>(this: void, set: ChangeSet<K>): void {
    if (set.#disposed) return;
    set.#disposed = true;
    const emptied = set.#entries.size > 0;
    set.#entries = new Map<K, Kind>();
    nativeTracking?.release(set, emptied ? COUNT : undefined);
    set.#pending.complete();
  }

  #mark(operation: string, key: TKey, mark: Kind): void {
    nativeTracking?.refuse(operation);
    if (this.#disposed) return;
    const size = this.#entries.size;
    const previous = this.#entries.get(key);
    const next = coalesce(previous, mark);
    if (next === previous) return;
    if (next === undefined) this.#entries.delete(key);
    else this.#entries.set(key, next); // Map.set keeps the position of a known key.
    // A mark that only changes the kind of a pending key changes no count.
    if (this.#entries.size !== size) operate(null, this, Self.#publish, size === 0);
  }

  /** Publishes a new count: `pending` emits when the set became non-empty. */
  static #publish<K>(this: void, set: ChangeSet<K>, becameNonEmpty: boolean): void {
    nativeTracking?.commit(set, COUNT);
    if (becameNonEmpty) set.#pending.next();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ChangeSet = ChangeSet;

// spec/21 §10.1: the state after `mark` when the key's pending state is `previous`.
function coalesce(previous: Kind | undefined, mark: Kind): Kind | undefined {
  switch (previous) {
    case undefined:
      return mark;
    case "added":
      return mark === "removed" ? undefined : "added";
    case "changed":
      return mark === "removed" ? "removed" : "changed";
    case "removed":
      return mark === "added" ? "changed" : "removed";
  }
}
