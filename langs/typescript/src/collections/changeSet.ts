import { Subject, type Observable } from "rxjs";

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
    return this.#entries.size;
  }

  /** True when no key has a pending change. */
  get isEmpty(): boolean {
    return this.#entries.size === 0;
  }

  /** Emits when a mark makes the empty set non-empty. Hot; completes on dispose. */
  get pending(): Observable<void> {
    return this.#pending.asObservable();
  }

  /** Marks `key` as added since the last take. */
  markAdded(key: TKey): void {
    this.#mark(key, "added");
  }

  /** Marks `key` as changed since the last take. */
  markChanged(key: TKey): void {
    this.#mark(key, "changed");
  }

  /** Marks `key` as removed since the last take. */
  markRemoved(key: TKey): void {
    this.#mark(key, "removed");
  }

  /** Returns the pending changes and clears them; later marks go to the next take. */
  take(): ChangeSetDiff<TKey> {
    const entries = this.#entries;
    this.#entries = new Map<TKey, Kind>();
    const added: TKey[] = [];
    const changed: TKey[] = [];
    const removed: TKey[] = [];
    for (const [key, kind] of entries) {
      if (kind === "added") added.push(key);
      else if (kind === "changed") changed.push(key);
      else removed.push(key);
    }
    return { added, changed, removed };
  }

  /** Clears the pending changes and completes {@link pending}. Idempotent. */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#entries = new Map<TKey, Kind>();
    this.#pending.complete();
  }

  #mark(key: TKey, mark: Kind): void {
    if (this.#disposed) return;
    const wasEmpty = this.#entries.size === 0;
    const previous = this.#entries.get(key);
    const next = coalesce(previous, mark);
    if (next === previous) return;
    if (next === undefined) {
      this.#entries.delete(key);
      return;
    }
    this.#entries.set(key, next); // Map.set keeps the position of a known key.
    if (wasEmpty) this.#pending.next();
  }
}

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
