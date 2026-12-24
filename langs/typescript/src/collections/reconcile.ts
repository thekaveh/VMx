/**
 * `reconcile` applies a keyed snapshot to a container of view-models
 * (spec/06-composite-vm.md §4.5, ADR-0451).
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { disposeBestEffort } from "../components/disposal.js";
import { hasOwner } from "../components/unownedCandidates.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";
import type { IVmCollection } from "./vmCollection.js";

/** How {@link reconcile} matches, creates and updates the children. */
export interface ReconcileOptions<VM extends ComponentVMBase, I, K> {
  /** Returns the key of an item. Keys are compared as `Map` keys. */
  itemKey(item: I): K;
  /** Returns the key of a child. */
  childKey(child: VM): K;
  /** Creates the child of an item whose key has no child. */
  create(item: I): VM;
  /** Applies an item to the child that has its key. */
  update?(child: VM, item: I): void;
}

/**
 * The ownership identities of the collections that a call reconciles now. A
 * forwarding decorator and its wrapped composite are one identity.
 */
const reconciling = new WeakSet<ComponentVMBase>();

/**
 * Makes the children of `collection` equal the snapshot `items`, matched by key.
 *
 * A child whose key is missing from `items` is removed. A child whose key is in
 * `items` keeps its instance, moves to the place of its item, and `update`
 * receives both. `create` makes the child of a new key. Everything runs in one
 * batch, so the collection publishes one `reset` when its members or their
 * order changed, and nothing otherwise. `current` stays, unless its child is
 * removed. After the batch, each removed child is destructed when it is
 * Constructed, and then disposed.
 *
 * Every key is read once, before the first change. Two items or two children
 * with one key, a disposed collection and a reconcile that is already running
 * throw an `Error`, and nothing changes. When `create`, `update` or a change of
 * the collection fails, the call stops there and keeps the changes that it
 * made. It publishes them, disposes the removed children, and then throws that
 * failure. A child that `create` returned and the collection refused stays the
 * caller's (spec/06 §4.5).
 */
export function reconcile<VM extends ComponentVMBase, I, K>(
  collection: IVmCollection<VM> & ComponentVMBase,
  items: Iterable<I>,
  options: ReconcileOptions<VM, I, K>,
): void {
  // R5.7: refused inside an evaluation frame before anything changes, else untracked. Each change of the
  // collection is a library mutation of its own open batch (R15.2).
  const native = nativeTracking;
  if (native === null) run(collection, items, options);
  else native.run("reconcile()", "call", () => {
    run(collection, items, options);
  });
}

function run<VM extends ComponentVMBase, I, K>(
  collection: IVmCollection<VM> & ComponentVMBase,
  items: Iterable<I>,
  options: ReconcileOptions<VM, I, K>,
): void {
  requireNotDisposed(collection);
  const identity = collection._ownershipIdentity;
  if (reconciling.has(identity)) {
    throw new Error("reconcile: this collection is already being reconciled");
  }
  reconciling.add(identity);
  try {
    const wanted = byKey([...items], (item) => options.itemKey(item), "items");
    const children = [...collection];
    const current = byKey(children, (child) => options.childKey(child), "children");
    // The key functions are caller code: they must not have changed the collection.
    const pass = new Pass(collection, children.length);
    pass.requireChildren(children);
    const batch = collection.batchUpdate();
    disposeBestEffort([
      () => {
        pass.place(wanted, pass.removeMissing(current, wanted), options);
      },
      () => {
        batch.dispose();
      },
      () => {
        disposeBestEffort(pass.removed.map((child) => () => {
          retire(child);
        }));
      },
    ]);
  } finally {
    reconciling.delete(identity);
  }
}

/** A child that stays, and its rank among the children that stay. */
interface Kept<VM> {
  readonly child: VM;
  readonly rank: number;
}

/** The structural changes of one reconcile, and what the collection must hold after each. */
class Pass<VM extends ComponentVMBase> {
  /** The children that this pass took out of the collection, in removal order. */
  readonly removed: VM[] = [];
  readonly #collection: IVmCollection<VM> & ComponentVMBase;
  #count: number;

  constructor(collection: IVmCollection<VM> & ComponentVMBase, count: number) {
    this.#collection = collection;
    this.#count = count;
  }

  /** Removes every child whose key is not wanted, in child order, and returns the others by key. */
  removeMissing<K>(children: Map<K, VM>, wanted: Map<K, unknown>): Map<K, Kept<VM>> {
    const kept = new Map<K, Kept<VM>>();
    for (const [key, child] of children) {
      const position = kept.size;
      if (wanted.has(key)) {
        kept.set(key, { child, rank: position });
        continue;
      }
      this.#require(position, child);
      try {
        this.#collection.removeAt(position);
      } finally {
        // A failing callback of the removal throws after the child has left.
        if (!this.#holds(position, child)) {
          this.removed.push(child);
          this.#count--;
        }
      }
      this.#require();
    }
    return kept;
  }

  /** Brings the child of each item to the item's index: a kept child or a new one. */
  place<I, K>(
    items: Map<K, I>,
    kept: Map<K, Kept<VM>>,
    options: ReconcileOptions<VM, I, K>,
  ): void {
    // The kept children, by rank, that are at their final index. The others stand after the
    // placed ones, in their old order.
    const settled = new Uint8Array(kept.size);
    const placed: VM[] = [];
    for (const [key, item] of items) {
      const index = placed.length;
      const entry = kept.get(key);
      let child: VM;
      if (entry === undefined) {
        child = options.create(item);
        this.#require();
        this.#collection.insert(index, child);
        this.#count++;
        this.#require(index, child);
      } else {
        child = entry.child;
        if (!this.#holds(index, child)) {
          let source = index;
          for (let rank = 0; rank < entry.rank; rank++) if (settled[rank] === 0) source++;
          this.#require(source, child);
          this.#collection.move(source, index);
          this.#require(index, child);
        }
        settled[entry.rank] = 1;
        if (options.update !== undefined) {
          options.update(child, item);
          this.#require(index, child);
        }
      }
      placed.push(child);
    }
    this.requireChildren(placed);
  }

  /** Throws unless the collection holds exactly `expected`, in order. */
  requireChildren(expected: readonly VM[]): void {
    this.#require();
    const actual = [...this.#collection];
    if (actual.length !== expected.length || actual.some((child, i) => child !== expected[i])) {
      throw changedUnexpectedly();
    }
  }

  /** Throws unless the collection is as this pass left it (rule 6). */
  #require(index?: number, child?: VM): void {
    requireNotDisposed(this.#collection);
    if (
      this.#collection.count !== this.#count ||
      (index !== undefined && child !== undefined && !this.#holds(index, child))
    ) {
      throw changedUnexpectedly();
    }
  }

  #holds(index: number, child: VM): boolean {
    return index < this.#collection.count && this.#collection.at(index) === child;
  }
}

/** Maps each value to its key, in order. Each key is read once (ADR-0097). */
function byKey<T, K>(values: readonly T[], keyOf: (value: T) => K, kind: string): Map<K, T> {
  const keyed = new Map<K, T>();
  for (const value of values) {
    const key = keyOf(value);
    if (keyed.has(key)) throw new Error(`reconcile: two ${kind} have the key ${String(key)}`);
    keyed.set(key, value);
  }
  return keyed;
}

/** Ends the life of a removed child, unless it has an owner again (rule 9). */
function retire(child: ComponentVMBase): void {
  if (hasOwner(child)) return;
  disposeBestEffort([
    () => {
      if (child.status === ConstructionStatus.Constructed) child.destruct();
    },
    () => {
      child.dispose();
    },
  ]);
}

function requireNotDisposed(collection: ComponentVMBase): void {
  if (collection.status === ConstructionStatus.Disposed) {
    throw new Error("reconcile: the collection is disposed");
  }
}

function changedUnexpectedly(): Error {
  return new Error("reconcile: the collection changed during the call");
}
