/**
 * KeyedCompositeVM<K, VM>: a composite that opens one child per key.
 *
 * See spec/06-composite-vm.md §10, ADR-0452 and KEYED-001..KEYED-005.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { disposeUnownedCandidates, retire } from "../components/unownedCandidates.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";
import type { IDispatcher } from "../services/dispatcher.js";
import type { IMessageHub } from "../services/messageHub.js";
import { CompositeVMBase } from "./compositeVMBase.js";
import { observeMembers } from "./memberObserver.js";

/** What {@link KeyedCompositeVM.open} does with the child that was active before it. */
export enum KeyedRetention {
  /** The previous keyed child leaves: it is removed, destructed when Constructed, and disposed. */
  DisposeInactive = "disposeInactive",
  /** The previous child stays a member and keeps its key. */
  RetainAll = "retainAll",
}

/** The construction options of a {@link KeyedCompositeVM}. */
export interface KeyedCompositeVMOptions {
  readonly name: string;
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
  /** Defaults to {@link KeyedRetention.DisposeInactive}. */
  readonly retention?: KeyedRetention;
}

/** A running `open` or `close`, and what the change of the members and `current` told it. */
interface Operation<K, VM> {
  readonly key: K;
  /** The child that was active when the call started. */
  readonly previous: VM | null;
  /** The child that `open` selects. */
  child: VM | null;
  /** The new child that `open` adds now, until the add admits it. */
  adding: VM | null;
  /** The child that the call removes now. */
  leaving: VM | null;
  admitted: boolean;
  selected: boolean;
  left: boolean;
}

/**
 * Returns `retention`, or throws a `TypeError` when it is not a {@link KeyedRetention} value. An
 * unknown value from an untyped caller would otherwise keep every child with no error (#1397).
 */
function requireRetention(retention: unknown): KeyedRetention {
  if (retention !== KeyedRetention.DisposeInactive && retention !== KeyedRetention.RetainAll) {
    throw new TypeError(`retention must be "disposeInactive" or "retainAll", got "${String(retention)}"`);
  }
  return retention;
}

/** Runs steps and keeps the first failure. */
class Steps {
  #failure: { readonly error: unknown } | null = null;

  /** Runs `step`. Returns false when it failed. */
  try(step: () => void): boolean {
    try {
      step();
      return true;
    } catch (error) {
      this.#failure ??= { error };
      return false;
    }
  }

  rethrow(): void {
    if (this.#failure !== null) throw this.#failure.error;
  }
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * A composite that opens one child per key: a tab, a mode or a selected kind.
 *
 * {@link open} selects the child of a key, or creates, adds, constructs and selects a new one. The
 * retention policy says what happens to the child that was active before. The composite always
 * constructs an added child while it is Constructed, and it selects synchronously.
 *
 * The inherited operations stay available. A child that they add has no key, and a keyed child that
 * they take out loses its key and is not disposed. Selecting through `current` disposes nothing.
 *
 * Keys are compared as `Map` keys and must stay stable (spec/06 §10).
 *
 * @typeParam K - The type of the keys.
 * @typeParam VM - The type of the children.
 */
export class KeyedCompositeVM<K, VM extends ComponentVMBase> extends CompositeVMBase<VM> {
  readonly #retention: KeyedRetention;
  readonly #children = new Map<K, VM>();
  readonly #keys = new Map<VM, K>();
  #operation: Operation<K, VM> | null = null;
  /** The keyed child that a reconstruct selects again (rule 8). */
  #lastActive: VM | null = null;

  constructor(options: KeyedCompositeVMOptions) {
    super({
      name: options.name,
      hub: options.hub,
      dispatcher: options.dispatcher,
      autoConstructOnAdd: true,
      currentSelector: () => this.#lastActive,
    });
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this.#retention = requireRetention(options.retention ?? KeyedRetention.DisposeInactive);
    observeMembers<VM>(this, {
      admitted: (child) => {
        // Only the add of the running `open` gives a key, and only once (rule 7).
        const operation = this.#operation;
        if (operation === null || operation.adding !== child) return;
        operation.adding = null;
        operation.admitted = true;
        this.#children.set(operation.key, child);
        this.#keys.set(child, operation.key);
      },
      left: (child) => {
        if (this.#operation?.leaving === child) this.#operation.left = true;
        if (this.#keys.has(child)) {
          this.#children.delete(this.#keys.get(child) as K);
          this.#keys.delete(child);
        }
        if (this.#lastActive === child) this.#lastActive = null;
      },
      currentCommitted: (value) => {
        const operation = this.#operation;
        if (operation !== null && value !== null && operation.child === value) operation.selected = true;
        // The clear of a destruct keeps the child, so that the next construct selects it again.
        if (value === null && this.status === ConstructionStatus.Destructing) return;
        this.#lastActive = value !== null && this.#keys.has(value) ? value : null;
      },
    });
  }

  /** The key of `current`, or null when nothing or a child without a key is current. */
  get activeKey(): K | null {
    // It changes only with `current`, whose native node this read tracks (R15.1).
    const current = this.current;
    if (current === null || this.#disposed || !this.#keys.has(current)) return null;
    return this.#keys.get(current) as K;
  }

  /** The child of `key`, or null. */
  get(key: K): VM | null {
    // The keys change only with the members (R15.1).
    nativeTracking?.track(this, "count");
    return this.#disposed ? null : (this.#children.get(key) ?? null);
  }

  /**
   * Makes the child of `key` current and returns it.
   *
   * A key without a child gets the one that `create` returns: it is added, constructed while this
   * composite is Constructed, and then selected. With {@link KeyedRetention.DisposeInactive}, the
   * child that was active before then leaves.
   *
   * The new child is constructed before the previous one leaves. When `create`, the add or the
   * construct fails, the previous child stays current, a new child that nobody owns is disposed,
   * and the failure is thrown. A failure after the selection, such as a throwing destruct of the
   * previous child, is thrown when the switch is complete.
   *
   * @throws Error while another `open` or `close` of this composite runs. Nothing changes.
   */
  open(key: K, create: (key: K) => VM): VM {
    // R5.7: refused inside an evaluation frame, else untracked. Each change inside is a library mutation.
    const native = nativeTracking;
    return native === null ? this.#open(key, create) : native.run("open()", "call", () => this.#open(key, create));
  }

  #open(key: K, create: (key: K) => VM): VM {
    const operation = this.#begin(key);
    try {
      const steps = new Steps();
      let child = this.get(key);
      if (child === null) {
        const candidate = create(key);
        operation.child = operation.adding = candidate;
        steps.try(() => {
          this.add(candidate);
        });
        if (!operation.admitted) {
          disposeUnownedCandidates(this, [candidate]);
          steps.rethrow();
        }
        child = candidate;
      }
      const opened = child;
      operation.child = opened;
      const refused = !steps.try(() => {
        this._setCurrent(opened, false);
      });
      const leaving = this.#leavingAfterSelection(opened, operation, refused);
      if (leaving !== null) this.#leave(leaving, operation, steps);
      steps.rethrow();
      return opened;
    } finally {
      this.#operation = null;
    }
  }

  /**
   * The child that leaves once `child` was selected or `refused`, if one does: the child that was
   * active before a switch (rule 4), or a new child that the setter refused (rule 3).
   */
  #leavingAfterSelection(child: VM, operation: Operation<K, VM>, refused: boolean): VM | null {
    const { previous } = operation;
    let leaving: VM | null = null;
    if (operation.selected || this.#lastActive === child) {
      // A callback can have made the previous child active again.
      if (
        this.#retention === KeyedRetention.DisposeInactive &&
        previous !== child && previous !== this.#lastActive
      ) leaving = previous;
    } else if (refused && operation.admitted) leaving = child;
    return leaving !== null && this.#keys.has(leaving) ? leaving : null;
  }

  /**
   * Ends the child of `key`: it leaves this composite, is destructed when it is Constructed, and is
   * disposed, under either retention policy. Returns false when the key has no child.
   *
   * @throws Error while another `open` or `close` of this composite runs. Nothing changes.
   */
  close(key: K): boolean {
    const native = nativeTracking;
    return native === null ? this.#close(key) : native.run("close()", "call", () => this.#close(key));
  }

  #close(key: K): boolean {
    const operation = this.#begin(key);
    try {
      const child = this.get(key);
      if (child === null) return false;
      const steps = new Steps();
      const left = this.#leave(child, operation, steps);
      steps.rethrow();
      return left;
    } finally {
      this.#operation = null;
    }
  }

  /** Rule 1: one `open` or `close` at a time. */
  #begin(key: K): Operation<K, VM> {
    if (this.#operation !== null) {
      throw new Error(`'${this.name}' is already opening or closing a key.`);
    }
    return (this.#operation = {
      key,
      previous: this.#lastActive,
      child: null,
      adding: null,
      leaving: null,
      admitted: false,
      selected: false,
      left: false,
    });
  }

  /** Removes `child` and ends its life. Returns false when it did not leave. */
  #leave(child: VM, operation: Operation<K, VM>, steps: Steps): boolean {
    // The hook tells whether this call removed the child: `remove` also throws when a subscriber
    // fails after the child has left.
    operation.leaving = child;
    steps.try(() => { this.remove(child); });
    if (operation.left) steps.try(() => { retire(child); });
    return operation.left;
  }

  get #disposed(): boolean {
    return this.status === ConstructionStatus.Disposed;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof KeyedCompositeVM = KeyedCompositeVM;
