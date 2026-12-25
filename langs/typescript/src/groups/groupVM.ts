import { Subject } from "rxjs";
import type { Observable, Subscription } from "rxjs";
import { ComponentVMBase } from "../components/componentVMBase.js";
import type { IOwningParentVM } from "../components/componentVMBase.js";
import { ParentTransfer } from "../components/parentTransfer.js";
import {
  attachChild,
  attachPopulation,
  MemberIndex,
  MembershipTransaction,
} from "../components/membershipTransaction.js";
import { disposeBestEffort } from "../components/disposal.js";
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
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import { startDisposal } from "../reactive/activation.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

const optionHub = Symbol("optionHub");
const optionDispatcher = Symbol("optionDispatcher");
import {
  makeCollectionChangedEvent,
  BatchUpdateHandle,
} from "../collections/index.js";
import type {
  CollectionChangedEvent,
  IBatchable,
  IVmCollection,
  ObservableMembershipSource,
} from "../collections/index.js";

/** GroupVM parent adaptor — no selection concept. */
class GroupParent<VM extends ComponentVMBase> implements IOwningParentVM {
  constructor(private readonly group: GroupVM<VM>) {}

  readonly supportsChildSelection = false;
  readonly currentChild = null;
  get owner(): ComponentVMBase { return this.group; }
  get ownerParent(): IOwningParentVM | null { return this.group._parent; }
  selectChild(_vm: ComponentVMBase): void { /* no-op */ }
  deselectChild(_vm: ComponentVMBase): void { /* no-op */ }
  childDisposed(_vm: ComponentVMBase): void { /* no selection to clear */ }
  containsChild(vm: ComponentVMBase): boolean {
    return this.group._containsIdentity(vm);
  }
  detachForTransfer(vm: ComponentVMBase): ParentTransfer {
    return this.group._detachForTransfer(vm);
  }
}

/** Constructor options that do not change with the option vocabulary (#1593). */
export interface GroupVMInit {
  name: string;
  /** Defaults to `""`. */
  hint?: string;
  hub: IMessageHub;
  dispatcher: IDispatcher;
  autoConstructOnAdd?: boolean;
  /** Defaults to `"insertion"` (spec/07 §2, ADR-0161). */
  destructOrder?: ChildOrder;
  onConstruct?: (() => void) | null;
  onDestruct?: (() => void) | null;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * GroupVM<VM> — ordered peer-child container viewmodel (no selection slot).
 *
 * See spec/07-group-vm.md.
 */
export class GroupVM<VM extends ComponentVMBase>
  extends ComponentVMBase
  implements IBatchable, IVmCollection<VM>, ObservableMembershipSource<VM>
{
  readonly #autoConstructOnAdd: boolean;
  readonly #destructOrder: ChildOrder;
  readonly #childrenFactory: (() => Iterable<VM>) | null;
  /**
   * The ordered children. Subclasses read it and must not write it. A direct
   * write changes iteration and `count`, but not `containsChild` or the
   * population join, which read the membership index (#2503).
   */
  protected _children: VM[] = [];
  /**
   * Each member's ownership identity mapped to the member (#2503). It changes
   * only with `_children`, under the same gate, so membership checks are O(1).
   */
  readonly #members = new MemberIndex<VM>();
  #populated = false;
  /** Collects the children population started constructing (see `_onConstruct`). */
  #populationJoined: Set<ComponentVMBase> | null = null;
  /** The membership transaction flags and guards, shared with CompositeVMBase. */
  readonly #membership = new MembershipTransaction(() => this.dispose());
  readonly #batch = new ContainerBatch(
    (event) => this.#deliverCollectionChanged(event),
    this.#membership,
  );
  readonly #collectionChangedSubject = new Subject<CollectionChangedEvent>();
  readonly #groupParent: GroupParent<VM>;

  /**
   * @deprecated `childrenFactory` is renamed `children`, the builder and
   * `create()` name. 4.0.0 removes this signature (#1593).
   */
  constructor(opts: GroupVMInit & { childrenFactory: (() => Iterable<VM>) | null });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: GroupVMInit & {
    /** Without `children`, the group constructs with no children. */
    children?: (() => Iterable<VM>) | null;
  });
  constructor(opts: GroupVMInit & {
    children?: (() => Iterable<VM>) | null;
    childrenFactory?: (() => Iterable<VM>) | null;
  }) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(Self.prototype, (vm: GroupVM<ComponentVMBase>) => vm._children);
    this.#groupParent = new GroupParent(this);
    this.#autoConstructOnAdd = opts.autoConstructOnAdd ?? false;
    this.#destructOrder = requireChildOrder(opts.destructOrder ?? "insertion");
    this.#childrenFactory = opts.children ?? opts.childrenFactory ?? null;
  }

  get type(): ViewModelType {
    return ViewModelType.Group;
  }

  // ── collectionChanged ─────────────────────────────────────────────────────

  get collectionChanged(): Observable<CollectionChangedEvent> {
    return this.#collectionChangedSubject.asObservable();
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
    const item = Number.isInteger(index) ? this._children[index] : undefined;
    if (item === undefined) {
      this.#membership.end(false);
      throw indexOutOfRange(index);
    }
    index = emittedIndex(index);
    this._children.splice(index, 1);
    this.#members.remove(item);
    if (item._parent === this.#groupParent) item._parent = null;
    this.#membership.publishAndEnd(() => {
      this._emitCollectionChanged(
        makeCollectionChangedEvent("remove", { oldItems: [item], oldIndex: index }),
      );
    });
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
    const old = Number.isInteger(index) ? this._children[index] : undefined;
    if (old === undefined) {
      this.#membership.end();
      throw indexOutOfRange(index);
    }
    const slot = emittedIndex(index);
    const commitError = attachChild(this.#membership, value, {
      owner: this,
      parent: this.#groupParent,
      place: (child) => {
        this._children[slot] = child;
        this.#members.remove(old);
        this.#members.add(child);
        old._parent = null;
        child._parent = this.#groupParent;
      },
      unplace: (child) => {
        const actual = this._children.indexOf(child);
        if (actual >= 0) {
          this._children[actual] = old;
          this.#members.remove(child);
          this.#members.add(old);
        }
        old._parent = this.#groupParent;
        if (child._parent === this.#groupParent) child._parent = null;
      },
      autoConstruct: (child) => this._maybeAutoConstruct(child),
    });
    this.#membership.publishAndEnd(() => {
      this._emitCollectionChanged(
        makeCollectionChangedEvent("remove", { oldItems: [old], oldIndex: slot }),
      );
      this._emitCollectionChanged(
        makeCollectionChangedEvent("add", { newItems: [value], newIndex: slot }),
      );
    }, commitError);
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
    const removedAny = this._children.length > 0;
    for (const child of this._children) {
      if (child._parent === this.#groupParent) child._parent = null;
    }
    this._children = [];
    this.#members.clear();
    this.#membership.publishAndEnd(() => {
      if (removedAny) {
        this._emitCollectionChanged(makeCollectionChangedEvent("reset"));
      }
    });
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
    this.#membership.publishAndEnd(() => {
      this._emitCollectionChanged(
        makeCollectionChangedEvent("move", {
          newItems: [item],
          newIndex: toIndex,
          oldItems: [item],
          oldIndex: fromIndex,
        }),
      );
    });
  }

  // ── Batch updates (spec/07-group-vm.md §5) ──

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

  /** @internal */
  _containsIdentity(vm: ComponentVMBase): boolean {
    return this.#members.has(vm);
  }

  /** @internal */
  _detachForTransfer(vm: ComponentVMBase): ParentTransfer {
    this.#membership.begin();
    const index = this._children.findIndex((child) => child === vm);
    if (index < 0) {
      this.#membership.end();
      throw new Error("Recorded parent does not contain child identity");
    }
    const child = this._children[index] as VM;
    this._children.splice(index, 1);
    this.#members.remove(child);
    return new ParentTransfer(
      () => {
        this.#membership.publishAndEnd(() => {
          this._emitCollectionChanged(
            makeCollectionChangedEvent("remove", { oldItems: [child], oldIndex: index }),
          );
        });
      },
      () => {
        try {
          this._children.splice(Math.min(index, this._children.length), 0, child);
          this.#members.add(child);
          child._parent = this.#groupParent;
        } finally {
          this.#membership.end(false);
        }
      },
    );
  }

  /** Attaches `item` at `index` and publishes the add. The caller has begun the transaction. */
  #attachAt(item: VM, index: number): void {
    const commitError = attachChild(this.#membership, item, {
      owner: this,
      parent: this.#groupParent,
      place: (child) => {
        this._children.splice(index, 0, child);
        this.#members.add(child);
        child._parent = this.#groupParent;
      },
      unplace: (child) => this.#members.unplace(this._children, child, this.#groupParent),
      autoConstruct: (child) => this._maybeAutoConstruct(child),
    });
    this.#membership.publishAndEnd(() => {
      this._emitCollectionChanged(
        makeCollectionChangedEvent("add", { newItems: [item], newIndex: index }),
      );
    }, commitError);
  }

  private _maybeAutoConstruct(child: VM): void {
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
    // membership transaction defers does not supersede it; its population attach
    // is refused instead (ADR-0252 §2.4).
    if (this.#membership.disposeRequested || this.status === ConstructionStatus.Disposed) return;
    // Children whose construct population started are joined, not restarted.
    const joined = new Set<ComponentVMBase>();
    this.#populationJoined = joined;
    try {
      this._populateChildren();
    } finally {
      this.#populationJoined = null;
    }
    // Snapshot (parity with CompositeVMBase and dispose below): a child
    // lifecycle hook that mutates the group must not skip/repeat siblings.
    // spec/02 §6: the group settles only after every child has (a background
    // child defers the group's terminal status).
    this._transitionChildrenJoining(
      constructWalk(() => this._children, this.#autoConstructOnAdd, joined),
      true,
      undefined,
      joined,
      (child) => this.#members.isMember(child),
    );
  }

  protected override _onDestruct(): void {
    // spec/07 §2: children are destructed in the configured order (ADR-0161).
    this._transitionChildren(destructWalk(this._children, this.#destructOrder), false, () => {
      super._onDestruct();
    });
  }

  override dispose(): void {
    // R5.7: refused inside an evaluation frame before anything changes; the base call runs untracked.
    nativeTracking?.refuse("dispose()");
    if (this.#membership.disposePending) return;
    // R13.3 step 1 of registered reactive state starts at this call, also when the rest is deferred.
    startDisposal(this);
    if (this.#membership.active) {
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

  /** A child population left pending is joined by the child walk, never restarted. */
  #joinIfPending(child: VM): void {
    if (
      child.status !== ConstructionStatus.Constructed &&
      child.status !== ConstructionStatus.Disposed
    ) this.#populationJoined?.add(child);
  }

  private _populateChildren(): void {
    const native = nativeTracking;
    if (native === null) this.#populateChildren();
    // R15.2: a population is one write.
    else native.run(null, "mutation", () => {
      this.#populateChildren();
    });
  }

  #populateChildren(): void {
    if (this.#populated || this.#childrenFactory === null) return;
    const children = [...this.#childrenFactory()];
    for (const child of children) requireChild(child);
    if (new Set(children.map((child) => child._ownershipIdentity)).size !== children.length) {
      throw new Error(
        "Factory population contains a duplicate child identity (duplicate canonical child identity)",
      );
    }
    this.#membership.begin();
    const start = this._children.length;
    const commitError = attachPopulation(this.#membership, children, {
      owner: this,
      parent: this.#groupParent,
      place: (child) => {
        this._children.push(child);
        this.#members.add(child);
        child._parent = this.#groupParent;
      },
      unplace: (child) => this.#members.unplace(this._children, child, this.#groupParent),
      autoConstruct: (child) => this._maybeAutoConstruct(child),
      join: (child) => this.#joinIfPending(child),
    });
    this.#populated = true;
    this.#membership.publishAndEnd(() => {
      children.forEach((child, offset) => {
        this._emitCollectionChanged(
          makeCollectionChangedEvent("add", {
            newItems: [child],
            newIndex: start + offset,
          }),
        );
      });
    }, commitError);
  }

  /**
   * Starts an empty builder. A `children` argument sets the factory, as
   * `.children()` does, so `VM` is inferred from it (ADR-0328).
   */
  static builder<VM extends ComponentVMBase>(
    children?: () => Iterable<VM>,
  ): GroupVMBuilder<VM> {
    const b = new GroupVMBuilder<VM>();
    return arguments.length === 0 ? b : b.children(children as () => Iterable<VM>);
  }

  /**
   * Constructs a {@link GroupVM} from an options object in a single call — an
   * additive alternative to the fluent {@link GroupVMBuilder}. Delegates to that
   * builder, so the required-field validation ({@link BuilderValidationError} on
   * a missing name/services/children) and the resulting VM are identical to the
   * fluent path.
   */
  static create<VM extends ComponentVMBase>(options: GroupVMOptions<VM>): GroupVM<VM> {
    // Widen to Partial so the required-field guards remain meaningful for JS
    // callers / casts that bypass the type; validation is delegated to build().
    const o = options as Partial<GroupVMOptions<VM>>;
    let b = new GroupVMBuilder<VM>();
    if (o.children !== undefined) b = b.children(o.children);
    if (o.name !== undefined) b = b.name(o.name);
    if (o.hint !== undefined) b = b.hint(o.hint);
    if (o.hub !== undefined) b = b[optionHub](o.hub);
    if (o.dispatcher !== undefined) b = b[optionDispatcher](o.dispatcher);
    if (o.autoConstructOnAdd !== undefined) b = b.autoConstructOnAdd(o.autoConstructOnAdd);
    if (o.destructOrder !== undefined) b = b.destructOrder(o.destructOrder);
    if (o.onConstruct !== undefined) b = b.onConstruct(o.onConstruct);
    if (o.onDestruct !== undefined) b = b.onDestruct(o.onDestruct);
    return b.build();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof GroupVM = GroupVM;

/**
 * Options for the additive {@link GroupVM.create} construction form
 * (ADR-0055; spec/10-builders.md §7). A one-call alternative to the fluent
 * {@link GroupVMBuilder}.
 */
export interface GroupVMOptions<VM extends ComponentVMBase> {
  /** Required VM name. */
  name: string;
  /** Required message hub. */
  hub: IMessageHub;
  /** Required dispatcher. */
  dispatcher: IDispatcher;
  /** Required children factory (invoked lazily on construct; `() => []` for empty). */
  children: () => Iterable<VM>;
  /** Optional hint (default: ""). */
  hint?: string;
  /** Optional auto-construct-on-add flag (default: false). */
  autoConstructOnAdd?: boolean;
  /** Optional child destruct and dispose order (default: `"insertion"`; ADR-0161). */
  destructOrder?: ChildOrder;
  /** Optional OnConstruct lifecycle callback. */
  onConstruct?: () => void;
  /** Optional OnDestruct lifecycle callback. */
  onDestruct?: () => void;
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

interface GroupVMBuilderState<VM extends ComponentVMBase> {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  autoConstructOnAdd: boolean;
  destructOrder: ChildOrder;
  childrenFactory: (() => Iterable<VM>) | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
}

function groupVMBuilderDefaults<VM extends ComponentVMBase>(): GroupVMBuilderState<VM> {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    autoConstructOnAdd: false,
    destructOrder: "insertion",
    childrenFactory: null,
    onConstruct: null,
    onDestruct: null,
  };
}

/** Builds a {@link GroupVM}. Its build() validates the required fields (spec/10-builders.md). */
export class GroupVMBuilder<VM extends ComponentVMBase> {
  #state: Readonly<GroupVMBuilderState<VM>>;

  constructor(from?: GroupVMBuilder<VM>) {
    this.#state = from ? from.#state : groupVMBuilderDefaults<VM>();
  }

  #with(patch: Partial<GroupVMBuilderState<VM>>): GroupVMBuilder<VM> {
    const b = new GroupVMBuilder<VM>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): GroupVMBuilder<VM> {
    return this.#with({ name: value });
  }

  hint(value: string): GroupVMBuilder<VM> {
    return this.#with({ hint: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): GroupVMBuilder<VM> {
    return this.#with({ hub, dispatcher });
  }

  [optionHub](hub: IMessageHub): GroupVMBuilder<VM> {
    return this.#with({ hub });
  }

  [optionDispatcher](dispatcher: IDispatcher): GroupVMBuilder<VM> {
    return this.#with({ dispatcher });
  }

  autoConstructOnAdd(value: boolean): GroupVMBuilder<VM> {
    return this.#with({ autoConstructOnAdd: value });
  }

  /**
   * Sets the order in which the group destructs and disposes its children
   * (spec/07 §2, ADR-0161). `"insertion"` (the default) walks them first child
   * first; `"reverse"` walks them last child first. Construct order is
   * unchanged, and every child is still disposed before the group (LIFE-013).
   */
  destructOrder(order: ChildOrder): GroupVMBuilder<VM> {
    return this.#with({ destructOrder: requireChildOrder(order) });
  }

  children(factory: () => Iterable<VM>): GroupVMBuilder<VM> {
    return this.#with({ childrenFactory: factory });
  }

  onConstruct(cb: () => void): GroupVMBuilder<VM> {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): GroupVMBuilder<VM> {
    return this.#with({ onDestruct: cb });
  }

  build(): GroupVM<VM> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");
    if (isUnset(s.childrenFactory))
      throw new BuilderValidationError("children");
    return new GroupVM<VM>({
      name: s.name,
      hint: s.hint,
      hub: s.hub,
      dispatcher: s.dispatcher,
      autoConstructOnAdd: s.autoConstructOnAdd,
      destructOrder: s.destructOrder,
      children: s.childrenFactory,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
    });
  }
}
