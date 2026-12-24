import { Subject } from "rxjs";
import type { Observable } from "rxjs";
import { ComponentVMBase } from "../components/componentVMBase.js";
import type { IOwningParentVM } from "../components/componentVMBase.js";
import { ParentTransfer } from "../components/parentTransfer.js";
import {
  attachChild,
  attachPopulation,
  MemberIndex,
  MembershipTransaction,
  transactionInProgress,
} from "../components/membershipTransaction.js";
import { disposeBestEffort } from "../components/disposal.js";
import { disposeUnownedCandidates } from "../components/unownedCandidates.js";
import { requireChild } from "../components/requireChild.js";
import { emittedIndex, indexOutOfRange } from "../collections/emittedIndex.js";
import {
  constructWalk,
  ContainerBatch,
  deliverCollectionChanged,
  destructWalk,
  maybeAutoConstruct,
  MEMBERSHIP,
  requireChildOrder,
} from "../components/vmContainer.js";
import { ViewModelType } from "../components/types.js";
import type { ChildOrder } from "../components/types.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import {
  makeCollectionChangedEvent,
  BatchUpdateHandle,
} from "../collections/index.js";
import type {
  CollectionChangedEvent,
  IBatchable,
  ISelectableVmCollection,
  ObservableMembershipSource,
} from "../collections/index.js";
import type { Subscription } from "rxjs";
import { memberObserver } from "./memberObserver.js";
import { startDisposal } from "../reactive/activation.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

const CURRENT: readonly string[] = ["current"];
const IS_CURRENT: readonly string[] = ["isCurrent"];

/**
 * A selection call can receive `null` or `undefined` from untyped code. It is
 * never a child (spec/06 §3.1, #1467).
 */
function isAbsent(vm: unknown): vm is null | undefined {
  return vm === null || vm === undefined;
}

/** The name of `vm` for an error message, also for an absent `vm` (#1467). */
function nameOf(vm: ComponentVMBase | null | undefined): string {
  return isAbsent(vm) ? String(vm) : vm.name;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * CompositeVMBase — abstract base for all CompositeVM variants.
 *
 * Extends ComponentVMBase with:
 * - Ordered children list
 * - current selection slot
 * - collectionChanged Observable
 * - Coordinated construct / destruct / dispose for child hierarchy
 * - Batch update support (spec/06-composite-vm.md §4.1)
 * - AutoConstructOnAdd support (spec/06-composite-vm.md §5.1)
 *
 * See spec/06-composite-vm.md.
 */
export abstract class CompositeVMBase<VM extends ComponentVMBase>
  extends ComponentVMBase
  implements
    IOwningParentVM,
    IBatchable,
    ISelectableVmCollection<VM>,
    ObservableMembershipSource<VM>
{
  readonly supportsChildSelection = true;
  readonly owner = this;
  readonly #asyncSelection: boolean;
  readonly #autoConstructOnAdd: boolean;
  readonly #destructOrder: ChildOrder;
  /**
   * The ordered children. Subclasses read it and must not write it. A direct
   * write changes iteration and `count`, but not `containsChild`, selection or
   * the population join, which read the membership index (#2503).
   */
  protected _children: VM[] = [];
  /**
   * Each member's ownership identity mapped to the member (#2503). It changes
   * only with `_children`, under the same gate, so membership checks are O(1).
   */
  readonly #members = new MemberIndex<VM>();
  #current: VM | null = null;
  readonly #collectionChangedSubject = new Subject<CollectionChangedEvent>();
  #populated = false;
  /** Collects the children population started constructing (see `_onConstruct`). */
  #populationJoined: Set<ComponentVMBase> | null = null;
  readonly #currentSelector: ((xs: Iterable<VM>) => VM | null) | null;
  readonly #onCurrentChanged: ((vm: VM | null) => void) | null;
  /** The membership transaction flags and guards, shared with GroupVM. */
  readonly #membership = new MembershipTransaction(
    () => this.dispose(),
    () => this.#activeCurrentPublications === 0,
  );
  readonly #batch = new ContainerBatch(
    (event) => this.#deliverCollectionChanged(event),
    this.#membership,
  );
  /**
   * True while this composite's own membership transaction is uncommitted: a
   * child is attached but not admitted, a population is staged, or a transfer
   * detach has not committed. Every selection call fails meanwhile (spec/06
   * §4.3 rule 4, ADR-0173). TypeScript has one thread, so the transaction
   * owner is always the caller.
   */
  #uncommitted = false;
  /** Children attached but not yet admitted (spec/06 §4.3 rule 2). */
  readonly #unadmitted = new Set<VM>();
  /** Active current-publication leases (spec/06 §4.3 rule 5). */
  #activeCurrentPublications = 0;

  constructor(opts: {
    name: string;
    /** Defaults to `""`. */
    hint?: string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    asyncSelection?: boolean;
    autoConstructOnAdd?: boolean;
    /** Defaults to `"insertion"` (spec/06 §5, ADR-0161). */
    destructOrder?: ChildOrder;
    onConstruct?: (() => void) | null;
    onDestruct?: (() => void) | null;
    currentSelector?: ((xs: Iterable<VM>) => VM | null) | null;
    onCurrentChanged?: ((vm: VM | null) => void) | null;
  }) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(
      Self.prototype,
      (vm: CompositeVMBase<ComponentVMBase>) => vm._children,
    );
    this.#asyncSelection = opts.asyncSelection ?? false;
    this.#autoConstructOnAdd = opts.autoConstructOnAdd ?? false;
    this.#destructOrder = requireChildOrder(opts.destructOrder ?? "insertion");
    this.#currentSelector = opts.currentSelector ?? null;
    this.#onCurrentChanged = opts.onCurrentChanged ?? null;
  }

  get type(): ViewModelType {
    return ViewModelType.Composite;
  }

  // ── IParentVM implementation ──────────────────────────────────────────────

  get currentChild(): ComponentVMBase | null {
    // The `current` native node, read through the parent interface (R15.1, R5.3).
    nativeTracking?.track(this, "current");
    return this.#current;
  }

  get ownerParent(): IOwningParentVM | null {
    return this._parent;
  }

  /**
   * The child `select()` path. Every refusal changes nothing and raises
   * nothing (spec/05 §6, spec/06 §3.1, ADR-0188). An asynchronous delivery
   * checks Constructed again (#1229).
   */
  selectChild(vm: ComponentVMBase): void {
    if (isAbsent(vm) || !this.#members.isMember(vm)) return;
    if (vm.status !== ConstructionStatus.Constructed) return;
    this._setCurrent(vm as VM, this.#asyncSelection, true, true);
  }

  /** The child `deselect()` path; a refusal is silent too (ADR-0188). */
  deselectChild(vm: ComponentVMBase): void {
    if (this.#current === vm) {
      this._setCurrent(null, this.#asyncSelection, false, true);
    }
  }

  /**
   * Rule 9, the dispose clear (spec/06 §4.3, ADR-0189): a child that
   * published Disposed from its own `dispose()` stops being current. It
   * clears only while that child is still current, and it does not run
   * during this composite's own disposal.
   */
  childDisposed(vm: ComponentVMBase): void {
    if (this.#membership.disposePending || this.status === ConstructionStatus.Disposed) return;
    const current = this.#current;
    if (current !== null && current._ownershipIdentity === vm._ownershipIdentity) {
      this.#commitCurrent(null);
    }
  }

  containsChild(vm: ComponentVMBase): boolean {
    return this.#members.has(vm);
  }

  detachForTransfer(vm: ComponentVMBase): ParentTransfer {
    this.#membership.begin();
    const index = this._children.findIndex((child) => child === vm);
    if (index < 0) {
      this.#membership.end();
      throw new Error("Recorded parent does not contain child identity");
    }
    const child = this._children[index] as VM;
    this._children.splice(index, 1);
    this.#members.remove(child);
    this.#uncommitted = true;
    return new ParentTransfer(
      () => {
        this.#uncommitted = false;
        memberObserver(this)?.left(child);
        let hasError = false;
        let firstError: unknown;
        try {
          this.#clearDetached([child]);
        } catch (error) {
          hasError = true;
          firstError = error;
        }
        try {
          this._emitCollectionChanged(
            makeCollectionChangedEvent("remove", { oldItems: [child], oldIndex: index }),
          );
        } catch (error) {
          if (!hasError) {
            hasError = true;
            firstError = error;
          }
        }
        try {
          this.#membership.end(!hasError);
        } catch (error) {
          if (!hasError) {
            hasError = true;
            firstError = error;
          }
        }
        if (hasError) throw firstError;
      },
      () => {
        try {
          this._children.splice(Math.min(index, this._children.length), 0, child);
          this.#members.add(child);
          child._parent = this;
        } finally {
          this.#uncommitted = false;
          this.#membership.end(false);
        }
      },
    );
  }

  // ── collectionChanged ─────────────────────────────────────────────────────

  get collectionChanged(): Observable<CollectionChangedEvent> {
    return this.#collectionChangedSubject.asObservable();
  }

  // ── current property ──────────────────────────────────────────────────────

  get current(): VM | null {
    // A native node of registered reactive state (R15.1).
    nativeTracking?.track(this, "current");
    return this.#current;
  }

  set current(value: VM | null) {
    const native = nativeTracking;
    if (native === null) this._setCurrent(value, this.#asyncSelection);
    else native.run("current assignment", "call", () => {
      this._setCurrent(value, this.#asyncSelection);
    });
  }

  // ── Selection methods ─────────────────────────────────────────────────────

  selectComponent(vm: VM): void {
    const native = nativeTracking;
    if (native === null) this.#selectComponent(vm);
    else native.run("selectComponent()", "call", () => {
      this.#selectComponent(vm);
    });
  }

  #selectComponent(vm: VM): void {
    // A call that only rule 8 (Destructing) refuses is silent in _setCurrent
    // (spec/06 §3.1, ADR-0188). A null `vm` is never a child, so it gets the
    // predicate error (#1467).
    if (!this.#admitsSelectComponent(vm)) {
      throw new Error(
        `Cannot select '${nameOf(vm)}': canSelectComponent returned false.`,
      );
    }
    // An asynchronous delivery checks Constructed again (#1220).
    this._setCurrent(vm, this.#asyncSelection, true);
  }

  deselectComponent(vm: VM): void {
    const native = nativeTracking;
    if (native === null) this.#deselectComponent(vm);
    else native.run("deselectComponent()", "call", () => {
      this.#deselectComponent(vm);
    });
  }

  #deselectComponent(vm: VM): void {
    // Rule 4 comes first: inside the caller's own uncommitted transaction,
    // every selection call fails with the transaction error (spec/06 §4.3,
    // #1422).
    if (this.#uncommitted) throw transactionInProgress();
    // An absent `vm` (`null` or `undefined`) matches only an empty selection
    // (#1467).
    if (this.#current !== (isAbsent(vm) ? null : vm)) {
      throw new Error(
        `Cannot deselect '${nameOf(vm)}': it is not the current selection.`,
      );
    }
    this.current = null;
  }

  /**
   * True only if {@link selectComponent} would select `vm` now: `vm` is an
   * admitted, constructed member, no disposal of this composite is pending,
   * this composite is not Destructing, and no membership transaction of this
   * composite is uncommitted (spec/06 §3.1, ADR-0173, ADR-0188).
   */
  canSelectComponent(vm: VM): boolean {
    return this.#admitsSelectComponent(vm) && this.status !== ConstructionStatus.Destructing;
  }

  /** Every `canSelectComponent` check except rule 8 (Destructing). */
  #admitsSelectComponent(vm: VM): boolean {
    return (
      !isAbsent(vm) &&
      !this.#uncommitted &&
      !this.#membership.disposePending &&
      this.#isSelectableMember(vm) &&
      vm.status === ConstructionStatus.Constructed
    );
  }

  // ── Collection API ────────────────────────────────────────────────────────

  // `count`, iteration, `at()` and `snapshot()` read one native node, the membership (R15.1).
  get count(): number {
    nativeTracking?.track(this, "count");
    return this._children.length;
  }

  [Symbol.iterator](): Iterator<VM> {
    nativeTracking?.track(this, "count");
    return this._children[Symbol.iterator]();
  }

  snapshot(): readonly VM[] {
    nativeTracking?.track(this, "count");
    return [...this._children];
  }

  subscribeMembership(callback: () => void): Subscription {
    return this.#collectionChangedSubject.subscribe(() => callback());
  }

  at(index: number): VM {
    nativeTracking?.track(this, "count");
    const item = this._children[index];
    if (item === undefined) throw indexOutOfRange(index);
    return item;
  }

  // Each structural change is one library mutation (R5.7, R15.2) while native tracking is on.

  add(item: VM): void {
    const native = nativeTracking;
    if (native === null) this.#add(item);
    else native.run("add()", this.#batch.mutationKind, () => {
      this.#add(item);
    });
  }

  #add(item: VM): void {
    requireChild(item);
    this.#membership.begin();
    this.#attachAt(item, this._children.length);
  }

  insert(index: number, item: VM): void {
    const native = nativeTracking;
    if (native === null) this.#insert(index, item);
    else native.run("insert()", this.#batch.mutationKind, () => {
      this.#insert(index, item);
    });
  }

  #insert(index: number, item: VM): void {
    requireChild(item);
    this.#membership.begin();
    // splice would silently normalize/clamp while the emitted newIndex
    // carried the raw argument (spec/21 §3.2); `length` appends.
    if (!Number.isInteger(index) || index < 0 || index > this._children.length) {
      this.#membership.end();
      throw indexOutOfRange(index);
    }
    this.#attachAt(item, emittedIndex(index));
  }

  remove(item: VM): boolean {
    const native = nativeTracking;
    if (native === null) return this.#remove(item);
    return native.run("remove()", this.#batch.mutationKind, () => this.#remove(item));
  }

  #remove(item: VM): boolean {
    this.#membership.requireAdmission();
    const idx = this._children.indexOf(item);
    if (idx < 0) return false;
    this.removeAt(idx);
    return true;
  }

  removeAt(index: number): void {
    const native = nativeTracking;
    if (native === null) this.#removeAt(index);
    else native.run("removeAt()", this.#batch.mutationKind, () => {
      this.#removeAt(index);
    });
  }

  #removeAt(index: number): void {
    this.#membership.begin();
    let item: VM;
    try {
      if (!Number.isInteger(index) || index < 0 || index >= this._children.length) {
        throw indexOutOfRange(index);
      }
      index = emittedIndex(index);
      item = this._children[index] as VM;
    } catch (error) {
      this.#membership.end(false);
      throw error;
    }
    this._children.splice(index, 1);
    this.#members.remove(item);
    if (item._parent === this) item._parent = null;
    memberObserver(this)?.left(item);
    this.#publishCommittedMembership([
      () => this.#clearDetached([item]),
      () =>
        this._emitCollectionChanged(
          makeCollectionChangedEvent("remove", {
            oldItems: [item],
            oldIndex: index,
          }),
        ),
    ]);
  }

  /** Attaches `item` at `index` and publishes the add. The caller has begun the transaction. */
  #attachAt(item: VM, index: number): void {
    const commitError = attachChild(this.#membership, item, {
      owner: this,
      parent: this,
      place: (child) => {
        this._children.splice(index, 0, child);
        this.#members.add(child);
        child._parent = this;
      },
      unplace: (child) => this.#members.unplace(this._children, child, this),
      autoConstruct: (child) => this._maybeAutoConstruct(child),
      stage: (child) => this.#stage([child]),
      admit: () => this.#admit(),
    });
    this.#membership.publishAndEnd(() => {
      this._emitCollectionChanged(
        makeCollectionChangedEvent("add", { newItems: [item], newIndex: index }),
      );
    }, commitError);
  }

  /**
   * Publishes a committed membership change. Every step runs even when an
   * earlier one throws (for example a throwing `onCurrentChanged`), so the
   * collection event is never lost; the first failure is rethrown after the
   * membership transaction ends.
   */
  #publishCommittedMembership(
    steps: readonly (() => void)[],
    priorError?: { readonly error: unknown },
  ): void {
    let failure = priorError;
    for (const step of steps) {
      try {
        step();
      } catch (error) {
        failure ??= { error };
      }
    }
    this.#membership.end(failure === undefined);
    if (failure !== undefined) throw failure.error;
  }

  /** Replace the child at *index*. Emits a Remove followed by an Add (per spec). */
  setAt(index: number, value: VM): void {
    const native = nativeTracking;
    if (native === null) this.#setAt(index, value);
    else native.run("setAt()", this.#batch.mutationKind, () => {
      this.#setAt(index, value);
    });
  }

  #setAt(index: number, value: VM): void {
    requireChild(value);
    this.#membership.begin();
    if (!Number.isInteger(index) || index < 0 || index >= this._children.length) {
      this.#membership.end();
      throw indexOutOfRange(index);
    }
    const slot = emittedIndex(index);
    const old = this._children[slot] as VM;
    // `old` keeps this composite as its parent until the commit, which
    // frees it and clears Current in one step. No other container can adopt
    // it while it is still current here (COMP-006), and a rollback can
    // always put it back (#1219).
    const commitError = attachChild(this.#membership, value, {
      owner: this,
      parent: this,
      place: (child) => {
        this._children[slot] = child;
        this.#members.remove(old);
        this.#members.add(child);
        child._parent = this;
      },
      unplace: (child) => {
        const actual = this._children.indexOf(child);
        if (actual >= 0) {
          this._children[actual] = old;
          this.#members.remove(child);
          this.#members.add(old);
        }
        if (child._parent === this) child._parent = null;
      },
      autoConstruct: (child) => this._maybeAutoConstruct(child),
      stage: (child) => this.#stage([child]),
      admit: () => this.#admit(),
    });
    this.#publishCommittedMembership(
      [
        () => this.#detachClearingCurrent(old),
        () =>
          this._emitCollectionChanged(
            makeCollectionChangedEvent("remove", { oldItems: [old], oldIndex: slot }),
          ),
        () =>
          this._emitCollectionChanged(
            makeCollectionChangedEvent("add", { newItems: [value], newIndex: slot }),
          ),
      ],
      commitError === undefined ? undefined : { error: commitError },
    );
  }

  clear(): void {
    const native = nativeTracking;
    if (native === null) this.#clear();
    else native.run("clear()", this.#batch.mutationKind, () => {
      this.#clear();
    });
  }

  #clear(): void {
    this.#membership.begin();
    const detached = this._children;
    for (const child of detached) {
      if (child._parent === this) child._parent = null;
      memberObserver(this)?.left(child);
    }
    this._children = [];
    this.#members.clear();
    this.#publishCommittedMembership(
      detached.length === 0
        ? []
        : [
            () => this.#clearDetached(detached),
            () => this._emitCollectionChanged(makeCollectionChangedEvent("reset")),
          ],
    );
  }

  move(fromIndex: number, toIndex: number): void {
    const native = nativeTracking;
    if (native === null) this.#move(fromIndex, toIndex);
    else native.run("move()", this.#batch.mutationKind, () => {
      this.#move(fromIndex, toIndex);
    });
  }

  #move(fromIndex: number, toIndex: number): void {
    this.#membership.begin();
    try {
      fromIndex = this._validateMoveIndex(fromIndex);
      toIndex = this._validateMoveIndex(toIndex);
    } catch (error) {
      this.#membership.end(false);
      throw error;
    }
    if (fromIndex === toIndex) {
      this.#membership.end();
      return;
    }
    const item = this.at(fromIndex);
    this._children.splice(fromIndex, 1);
    this._children.splice(toIndex, 0, item);
    this.#publishCommittedMembership([
      () =>
        this._emitCollectionChanged(
          makeCollectionChangedEvent("move", {
            newItems: [item],
            newIndex: toIndex,
            oldItems: [item],
            oldIndex: fromIndex,
          }),
        ),
    ]);
  }

  // ── Batch updates (spec/06-composite-vm.md §4.1) ──

  batchUpdate(): BatchUpdateHandle {
    nativeTracking?.refuse("batchUpdate()");
    return this.#batch.enter(this);
  }

  _exitBatch(): void {
    const native = nativeTracking;
    if (native === null) this.#batch.exit();
    // R15.2: the outermost close settles the batch's commits once, after its reset.
    else native.run(null, this.#batch.exitKind, () => {
      this.#batch.exit();
    });
  }

  protected _emitCollectionChanged(event: CollectionChangedEvent): void {
    // R15.2: a change that an open batch holds back commits the membership, so a read inside the batch is fresh.
    if (this.#batch.emit(event)) nativeTracking?.commit(this, MEMBERSHIP);
  }

  // Local subscribers first, then one hub message (see `deliverCollectionChanged`).
  #deliverCollectionChanged(event: CollectionChangedEvent): void {
    deliverCollectionChanged(
      this,
      this.#collectionChangedSubject,
      () => this.#membership.disposePending,
      event,
    );
  }

  protected _maybeAutoConstruct(child: VM): void {
    maybeAutoConstruct(this, this.#autoConstructOnAdd, child);
  }

  /** Rejects an index outside the children; returns it with -0 as +0 (#769). */
  private _validateMoveIndex(index: number): number {
    if (!Number.isInteger(index) || index < 0 || index >= this._children.length) {
      throw indexOutOfRange(index);
    }
    return emittedIndex(index);
  }

  // ── Lifecycle overrides ───────────────────────────────────────────────────

  protected override _onConstruct(): void {
    super._onConstruct();
    // An admitted dispose that superseded the hook stops population and the child
    // walk: both are post-hook container actions, and construct() returns without
    // an error (spec/02 §2.4, ADR-0218 rule 5, ADR-0252). A dispose that only a
    // membership transaction or publication defers does not supersede it; its
    // population attach is refused instead (ADR-0252 §2.4).
    if (this.#membership.disposeRequested || this.status === ConstructionStatus.Disposed) return;
    // Children whose construct population started are joined, not restarted.
    const joined = new Set<ComponentVMBase>();
    if (!this.#populated) {
      this.#populationJoined = joined;
      try {
        this._populateChildren();
      } finally {
        this.#populationJoined = null;
      }
      this.#populated = true;
    }
    // spec/02 §6: the composite settles only after every child has (a
    // background child defers the composite's terminal status).
    this._transitionChildrenJoining(
      constructWalk(() => this._children, this.#autoConstructOnAdd, joined),
      true,
      () => {
        // Apply the optional initial-current selector (spec/06 §3.2, ADR-0042).
        // The composite is still in Constructing here; every child is Constructed.
        // Selector returning null or an out-of-set value leaves current at its
        // prior value and emits no notification (matches selectComponent semantics).
        if (this.#currentSelector !== null) {
          const initial = this.#currentSelector(this);
          if (initial !== null) this.#applySelectorResult(initial);
        }
      },
      joined,
      (child) => this.#members.isMember(child),
    );
  }

  protected override _onDestruct(): void {
    // spec/06 §5, ADR-0173 rule 8: the clear opens no transaction and is never
    // refused, so it also runs inside this composite's own transaction and
    // while disposal is deferred (COMP-005).
    if (this.#current !== null) this.#commitCurrent(null);
    // A disposal deferred by the clear's lease runs when the lease ends; a
    // disposed composite begins no child work (spec/02 §2.4).
    if (this.status === ConstructionStatus.Disposed) return;
    // spec/06 §5: children are destructed in the configured order (ADR-0161).
    this._transitionChildren(destructWalk(this._children, this.#destructOrder), false, () => {
      super._onDestruct();
    });
  }

  override dispose(): void {
    // R5.7: refused inside an evaluation frame before anything changes; the base call runs untracked.
    nativeTracking?.refuse("dispose()");
    if (this.#membership.disposeRequested) return;
    // R13.3 step 1 of registered reactive state starts at this call, also when the rest is deferred.
    startDisposal(this);
    // spec/06 §4.2 and §4.3 rule 5: a disposal requested during a membership
    // transaction or a current publication is deferred. The flag stays set
    // until this call admits the disposal, so no transaction and no non-null
    // selection starts in between.
    if (this.#membership.active || this.#activeCurrentPublications > 0) {
      this.#membership.deferDispose();
      return;
    }
    this.#membership.markDisposeRequested();
    // Dispose cascade (LIFE-013): depth-first dispose each child, in the
    // configured destruct order (ADR-0161), then self.
    disposeBestEffort([
      () => this._beginDisposeCascade(),
      ...destructWalk(this._children, this.#destructOrder).map((child) => () => child.dispose()),
      () => super.dispose(),
    ]);
  }

  protected override _onDispose(): void {
    if (!this.#collectionChangedSubject.closed) {
      this.#collectionChangedSubject.complete();
    }
  }

  // ── Factory hook ──────────────────────────────────────────────────────────

  protected _populateChildren(): void {
    this.#membership.requireAdmission();
    // Default: no-op. Subclasses override to evaluate their factory.
  }

  #endCurrentPublication(propagateDisposeFailure: boolean): void {
    this.#activeCurrentPublications -= 1;
    if (
      this.#activeCurrentPublications === 0 &&
      !this.#membership.active &&
      this.#membership.disposeDeferred
    ) {
      this.#membership.runDeferredDispose(propagateDisposeFailure);
    }
  }

  /** Marks attached children as unadmitted and the transaction as uncommitted. */
  #stage(children: readonly VM[]): void {
    for (const child of children) this.#unadmitted.add(child);
    this.#uncommitted = true;
  }

  /** Admits the staged children, or forgets them on rollback (spec/06 §4.3 rule 2). */
  #admit(): void {
    for (const child of this.#unadmitted) {
      if (this.#members.isMember(child)) memberObserver(this)?.admitted(child);
    }
    this.#unadmitted.clear();
    this.#uncommitted = false;
  }

  /**
   * Rule 2: an admitted member that is not Disposed (spec/06 §4.3, ADR-0189).
   * A Disposed child stays a member but is never selectable.
   */
  #isSelectableMember(vm: VM): boolean {
    return (
      vm.status !== ConstructionStatus.Disposed &&
      this.#members.isMember(vm) &&
      !this.#unadmitted.has(vm)
    );
  }

  /** A child population left pending is joined by the child walk, never restarted. */
  #joinIfPending(child: VM): void {
    if (
      child.status !== ConstructionStatus.Constructed &&
      child.status !== ConstructionStatus.Disposed
    ) this.#populationJoined?.add(child);
  }

  /**
   * Attaches a factory population. With `disposeRefused`, a refusal before any
   * child hook runs also disposes the candidates nobody owns (spec/06 §6,
   * ADR-0224, ADR-0286); a refusal after a hook starts disposes nothing.
   */
  protected _attachPopulation(children: Iterable<VM>, disposeRefused = false): void {
    const native = nativeTracking;
    if (native === null) this.#attachPopulation(children, disposeRefused);
    // R15.2: a population is one write.
    else native.run(null, "mutation", () => {
      this.#attachPopulation(children, disposeRefused);
    });
  }

  #attachPopulation(children: Iterable<VM>, disposeRefused: boolean): void {
    const candidates = [...children];
    const refuse = (): void => {
      if (disposeRefused) disposeUnownedCandidates(this, candidates);
    };
    try {
      for (const child of candidates) requireChild(child);
      if (new Set(candidates.map((child) => child._ownershipIdentity)).size !== candidates.length) {
        throw new Error(
          "Factory population contains a duplicate child identity (duplicate canonical child identity)",
        );
      }
      this.#membership.begin();
    } catch (error) {
      refuse();
      throw error;
    }
    const start = this._children.length;
    const commitError = attachPopulation(this.#membership, candidates, {
      owner: this,
      parent: this,
      place: (child) => {
        this._children.push(child);
        this.#members.add(child);
        child._parent = this;
      },
      unplace: (child) => this.#members.unplace(this._children, child, this),
      autoConstruct: (child) => this._maybeAutoConstruct(child),
      stage: (child) => this.#stage([child]),
      admit: () => this.#admit(),
      join: (child) => this.#joinIfPending(child),
      refused: refuse,
    });
    this.#populated = true;
    this.#membership.publishAndEnd(() => {
      candidates.forEach((child) => {
        const index = this._children.findIndex((candidate) => candidate === child);
        if (index >= start) {
          this._emitCollectionChanged(
            makeCollectionChangedEvent("add", { newItems: [child], newIndex: index }),
          );
        }
      });
    }, commitError);
  }

  // ── Private helpers ───────────────────────────────────────────────────────

  /**
   * The selection calls: the setter, `selectComponent`, `deselectComponent`
   * and the child `select`/`deselect` paths (spec/06 §3, §4.3, ADR-0173).
   * The call opens no membership transaction. It validates now and raises
   * as the synchronous setter does, also with `asyncSel`; the asynchronous
   * delivery validates again and drops silently when no longer valid.
   * `requireConstructed` (`selectComponent` and `selectChild`) makes the
   * delivery also drop a child that is no longer Constructed (#1220, #1229).
   * `silent` (the child paths) drops a refusal instead of raising it
   * (ADR-0188). Rule 8 (Destructing) is always silent.
   */
  protected _setCurrent(
    value: VM | null,
    asyncSel: boolean,
    requireConstructed = false,
    silent = false,
  ): void {
    const refusal = this.#selectionRefusal(value);
    if (refusal !== null) {
      if (silent) return;
      throw refusal;
    }
    // Rule 8: a non-null selection while Destructing changes nothing and
    // raises nothing, so destruct() ends with Current null (ADR-0188).
    if (value !== null && this.status === ConstructionStatus.Destructing) return;
    if (asyncSel) {
      const captured = value;
      // A counted action, so a flush error from other work does not drop the
      // delivery (#1421).
      this._scheduleForegroundCounted(() => this.#deliverSelection(captured, requireConstructed));
    } else {
      this.#commitCurrent(value);
    }
  }

  /** The raising refusals of rules 2, 3 and 4, or null when none applies. */
  #selectionRefusal(value: VM | null): Error | null {
    // Rule 4: the caller owns an uncommitted transaction of this composite.
    if (this.#uncommitted) return transactionInProgress();
    // Rule 3 for a non-null value; after Disposed every call keeps its
    // documented refusal (chapter 01 §4).
    if (
      this.status === ConstructionStatus.Disposed ||
      (value !== null && this.#membership.disposePending)
    ) {
      return new Error("Cannot change the selection while the container is disposing");
    }
    // Rule 2: an attached but unadmitted child, or a Disposed child, is not a
    // member for selection.
    if (value !== null && !this.#isSelectableMember(value)) {
      return new Error(
        `Cannot set current to '${value.name}': it is not a member of this composite.`,
      );
    }
    return null;
  }

  /**
   * Rule 7: an asynchronous delivery revalidates and drops silently. A
   * `selectComponent` or `selectChild` delivery also requires a Constructed
   * child (spec/06 §3.1).
   */
  #deliverSelection(value: VM | null, requireConstructed: boolean): void {
    if (this.#uncommitted || this.status === ConstructionStatus.Disposed) return;
    if (value !== null && (this.#membership.disposePending || !this.#isSelectableMember(value))) return;
    // Rule 8: a delivery while Destructing is dropped (ADR-0188).
    if (value !== null && this.status === ConstructionStatus.Destructing) return;
    if (value !== null && requireConstructed && value.status !== ConstructionStatus.Constructed) {
      return;
    }
    this.#commitCurrent(value);
  }

  /**
   * The construct walk's non-raising validated assignment (spec/06 §3.2,
   * ADR-0165, ADR-0173): a silent no-op while disposal is pending, inside an
   * uncommitted transaction of this composite, or for a value that is not an
   * admitted member or is Disposed (ADR-0189).
   */
  #applySelectorResult(value: VM): void {
    if (this.#uncommitted || this.#membership.disposePending || !this.#isSelectableMember(value)) return;
    this.#commitCurrent(value);
  }

  /**
   * Frees a replaced child and clears it as Current in one step (#1219): no
   * other composite can adopt and select it in between, so the clear never
   * resets the flag of a selection elsewhere (COMP-006, spec/06 §4.3 rule 6).
   */
  #detachClearingCurrent(detached: VM): void {
    if (detached._parent === this) detached._parent = null;
    memberObserver(this)?.left(detached);
    this.#clearDetached([detached]);
  }

  /** Rule 6: a detach clears Current only while a detached child is current. */
  #clearDetached(detached: readonly VM[]): void {
    const current = this.#current;
    if (current !== null && detached.includes(current)) this.#commitCurrent(null);
  }

  /**
   * Commits `current` and both current flags, then publishes them and runs
   * `onCurrentChanged` under the current-publication lease (spec/06 §4.3
   * rules 1 and 5). A dispose() from those callbacks is deferred until the
   * last lease ends and no membership transaction is open.
   */
  #commitCurrent(value: VM | null): void {
    if (this.#current === value) return;
    const native = nativeTracking;
    if (native === null) this.#commitCurrentNow(value);
    // R15.2: one write. `current` and both flags commit before the first delivery, so an observer of any of them reads
    // a computed over the others fresh, and a computed over the flags is announced once.
    else native.run(null, "mutation", () => {
      this.#commitCurrentNow(value);
    });
  }

  #commitCurrentNow(value: VM | null): void {
    const previous = this.#current;
    this.#current = value;
    memberObserver(this)?.currentCommitted(value);
    const previousChanged = previous?._commitIsCurrent(false) ?? false;
    const valueChanged = value?._commitIsCurrent(true) ?? false;
    const native = nativeTracking;
    if (native !== null) {
      native.commitSent(this, CURRENT);
      if (previousChanged && previous !== null) native.commitSent(previous, IS_CURRENT);
      if (valueChanged && value !== null) native.commitSent(value, IS_CURRENT);
    }
    this.#activeCurrentPublications += 1;
    try {
      if (previousChanged) previous?._publishIsCurrent();
      if (valueChanged) value?._publishIsCurrent();
      this._notifyPropertyChanged("current");
      // Invoke the optional builder-registered onCurrentChanged callback AFTER
      // state update + hub publish + INPC raise so every observer sees the new
      // value consistently (spec/06 §3.2, ADR-0042 §5.2).
      if (this.#onCurrentChanged !== null) this.#onCurrentChanged(value);
    } catch (error) {
      this.#endCurrentPublication(false);
      throw error;
    }
    this.#endCurrentPublication(true);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof CompositeVMBase = CompositeVMBase;
