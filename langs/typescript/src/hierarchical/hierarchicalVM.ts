/**
 * HierarchicalVM<TModel, TVM> — first-class recursive tree ViewModel.
 *
 * Each node carries a typed TModel and may contain children of the same
 * concrete type TVM. Children are lazy by default; eager materialization is
 * opt-in via the eagerChildren constructor option.
 *
 * See spec/18-hierarchical-vm.md and ADR-0028.
 */
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import { requireChild } from "../components/requireChild.js";
import { ViewModelType } from "../components/types.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { PropertyChangedMessage } from "../messages/propertyChanged.js";
import {
  TreeStructureChangedMessage,
  type TreeStructureChange,
} from "../messages/treeStructureChanged.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { MessageHub } from "../services/messageHub.js";
import { RxDispatcher } from "../services/dispatcher.js";
import type { IMessage } from "../messages/types.js";
import { activateAttached } from "../reactive/activation.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

const CHILDREN: readonly string[] = ["children"];
const PARENT: readonly string[] = ["parent"];

/** Options for constructing a HierarchicalVM node. */
export interface HierarchicalVMOptions<TModel, TVM> {
  model: TModel;
  childrenFactory: (parent: TVM) => Iterable<TVM>;
  hub?: IMessageHub;
  dispatcher?: IDispatcher;
  name?: string;
  hint?: string;
  /** When true, this node materializes and constructs its children at construct() time (depth-first, per node: spec/18 §4). */
  eagerChildren?: boolean;
}

/** Missing-parent retention policy for {@link HierarchicalVM.attachMany}. */
export enum MissingParentPolicy {
  Park = "park",
  Reject = "reject",
}

/** Typed reason why one batch item was not attached. */
export enum BatchAttachRejectionReason {
  DuplicateExistingKey = "duplicate_existing_key",
  DuplicateBatchKey = "duplicate_batch_key",
  AlreadyAttached = "already_attached",
  MissingParent = "missing_parent",
  Cycle = "cycle",
  SelectorFailed = "selector_failed",
  AttachmentFailed = "attachment_failed",
}

export interface BatchAttachOptions<TVM, TKey> {
  keyOf: (item: TVM) => TKey;
  /** A null parent key attaches the item directly beneath the structural root. */
  parentKeyOf: (item: TVM) => TKey | null;
  onMissingParent?: MissingParentPolicy;
}

export interface BatchAttachRejection<TVM> {
  item: TVM;
  reason: BatchAttachRejectionReason;
  detail?: string;
}

export interface BatchAttachResult<TVM> {
  added: readonly TVM[];
  duplicates: readonly TVM[];
  orphans: readonly TVM[];
  rejections: readonly BatchAttachRejection<TVM>[];
}

interface BatchAttachCandidate<TVM, TKey> {
  item: TVM;
  key: TKey;
  parentKey: TKey | null;
  retainIfMissing: boolean;
  /**
   * Keys and nodes of the candidate's materialized descendants, in pre-order
   * (spec/18 §6, ADR-0212). They join the index when the candidate attaches.
   */
  subtree: Array<readonly [TKey, TVM]>;
}

/**
 * The state one `attachMany` call threads through its four phases (spec/18 §6).
 * Each phase method reads and writes these fields in place.
 */
interface BatchAttachState<TVM, TKey> {
  readonly root: TVM;
  readonly options: BatchAttachOptions<TVM, TKey>;
  readonly parked: readonly TVM[];
  readonly incoming: readonly TVM[];
  readonly policy: MissingParentPolicy;
  readonly added: TVM[];
  readonly duplicates: TVM[];
  readonly orphans: TVM[];
  readonly rejections: BatchAttachRejection<TVM>[];
  /** The materialized tree's nodes, first node per key. */
  readonly existing: Map<TKey, TVM>;
  readonly candidates: BatchAttachCandidate<TVM, TKey>[];
  readonly candidateKeys: Set<TKey>;
  /**
   * Each accepted candidate's own key, by key (HIER-048). The subtree claims
   * stay in candidateKeys only.
   */
  readonly candidateOwnKeys: Map<TKey, TVM>;
  /** The descendant claims of accepted candidates, by key (ADR-0212). */
  readonly descendantClaims: Map<TKey, TVM>;
}

/** The result of one `attachMany` call, read from its state after the phases. */
function batchResult<TVM, TKey>(state: BatchAttachState<TVM, TKey>): BatchAttachResult<TVM> {
  const { added, duplicates, orphans, rejections } = state;
  return { added, duplicates, orphans, rejections };
}

/**
 * One node whose materialized children an iterative subtree invalidation is
 * visiting (ADR-0247 D3). `live` is the node's status when it was visited.
 */
interface InvalidationFrame<TVM> {
  readonly node: TVM;
  readonly pending: readonly TVM[];
  next: number;
  readonly live: boolean;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * Abstract recursive tree ViewModel. Concrete subclasses must satisfy the
 * recursive generic constraint: `class MyNode extends HierarchicalVM<MyModel, MyNode>`.
 *
 * @typeParam TModel - Domain model type for each node.
 * @typeParam TVM - Concrete subclass type (recursive constraint per ADR-0028 §3.2).
 */
export abstract class HierarchicalVM<
  TModel,
  TVM extends HierarchicalVM<TModel, TVM>,
> extends ComponentVMBase {
  readonly #childrenFactory: (parent: TVM) => Iterable<TVM>;
  readonly #eagerChildren: boolean;

  #hierarchicalParent: TVM | null = null;
  /** The root of this node's tree; a root holds itself (ADR-0247 D1). */
  #root: TVM;
  #children: TVM[] | null = null;
  #pathCache: readonly TVM[] | null = null;
  #parkedAttachItems: TVM[] = [];
  #materializingChildren = false;
  #materializationReentered = false;

  readonly #model: TModel;

  // Two overloads, not one union, so that @deprecated marks only the form
  // without services.
  /** Builds a node that publishes its messages on `opts.hub`. */
  constructor(
    opts: HierarchicalVMOptions<TModel, TVM> & { hub: IMessageHub; dispatcher: IDispatcher },
  );
  /**
   * @deprecated Pass `hub` and `dispatcher`, or build the node with
   * `HierarchicalVMBuilder`. Without them the node publishes to a private hub
   * that no application observer sees. `@thekaveh/vmx` 4.0 requires both
   * (ADR-0009).
   */
  // eslint-disable-next-line @typescript-eslint/unified-signatures
  constructor(opts: HierarchicalVMOptions<TModel, TVM>);
  constructor(opts: HierarchicalVMOptions<TModel, TVM>) {
    const hub = opts.hub ?? new MessageHub();
    const dispatcher = opts.dispatcher ?? RxDispatcher.immediate();
    super({
      name: opts.name ?? new.target.name,
      hint: opts.hint ?? "",
      hub,
      dispatcher,
    });
    libraryClassMarked ||= markLibraryClass(
      Self.prototype,
      (vm: HierarchicalVM<unknown, never>) => vm.#children,
    );
    this.#model = opts.model;
    this.#childrenFactory = opts.childrenFactory;
    this.#eagerChildren = opts.eagerChildren ?? false;
    this.#root = this.#self;
  }

  // ── ViewModelType ────────────────────────────────────────────────────────

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // ── Model ────────────────────────────────────────────────────────────────

  /** The domain model carried by this tree node. */
  get model(): TModel {
    return this.#model;
  }

  // ── CRTP self-reference ──────────────────────────────────────────────────

  /**
   * The concrete-subclass (CRTP) view of `this`. The recursive
   * constraint `TVM extends HierarchicalVM<TModel, TVM>` guarantees `this` IS a
   * TVM at runtime, but TypeScript cannot prove it through the abstract base —
   * so the one unavoidable `as unknown as TVM` lives here, instead of being
   * scattered across every self-reference (sibling checks, structural-mutation
   * messages, the children factory, path building). See ADR-0028 §3.2.
   */
  get #self(): TVM {
    return this as unknown as TVM;
  }

  // ── Tree identity ────────────────────────────────────────────────────────

  // `parent` and `children` are the native nodes of registered reactive state (R15.1). The getters that derive from
  // them read them (R5.3): `isRoot` its own parent, `depth` and `path` the parent chain, `isLeaf` its children, and
  // `isFirst` and `isLast` its own parent and that parent's children.

  /** The parent node; null when this node is the root. */
  get parent(): TVM | null {
    nativeTracking?.track(this, "parent");
    return this.#hierarchicalParent;
  }

  /** true when parent is null. */
  get isRoot(): boolean {
    nativeTracking?.track(this, "parent");
    return this.#hierarchicalParent === null;
  }

  /** Distance from the root. Root is 0; child of root is 1; etc. */
  get depth(): number {
    this.#trackParentChain();
    let depth = 0;
    let ancestor = this.#hierarchicalParent;
    while (ancestor !== null) {
      depth += 1;
      ancestor = ancestor.#hierarchicalParent;
    }
    return depth;
  }

  /**
   * true when this node has no children.
   * Note: accessing this property materializes children if not yet done.
   */
  get isLeaf(): boolean {
    return this.children.length === 0;
  }

  /** true when this is the first child in its parent's children list. */
  get isFirst(): boolean {
    nativeTracking?.track(this, "parent");
    if (this.#hierarchicalParent === null) return false;
    const sibs = this.#hierarchicalParent.children;
    return sibs.length > 0 && sibs[0] === (this.#self);
  }

  /** true when this is the last child in its parent's children list. */
  get isLast(): boolean {
    nativeTracking?.track(this, "parent");
    if (this.#hierarchicalParent === null) return false;
    const sibs = this.#hierarchicalParent.children;
    return (
      sibs.length > 0 &&
      sibs[sibs.length - 1] === (this.#self)
    );
  }

  // ── Children ─────────────────────────────────────────────────────────────

  /** The ordered list of child nodes (lazily materialized by default). */
  get children(): readonly TVM[] {
    nativeTracking?.track(this, "children");
    return this.#requireChildren();
  }

  /**
   * True if and only if this node holds a child cache: false before the first
   * `children` read, after `invalidateChildren`, and after a rejected
   * hydration. Reading it calls no children factory (spec/18 §4.1).
   */
  get isChildrenMaterialized(): boolean {
    return this.#children !== null;
  }

  /**
   * A snapshot of this node followed by its materialized descendants in
   * pre-order, as a new array on each call. It calls no children factory,
   * constructs no node and publishes no message (spec/18 §4.1).
   */
  materializedSubtree(): TVM[] {
    return this.#materializedSubtree();
  }

  // Private, so a subclass override of the public read does not change the walk
  // that attachMany indexes with (ADR-0337).
  #materializedSubtree(): TVM[] {
    const nodes: TVM[] = [];
    const stack: TVM[] = [this.#self];
    while (stack.length > 0) {
      const node = stack.pop() as TVM;
      nodes.push(node);
      if (node.#children !== null) stack.push(...[...node.#children].reverse());
    }
    return nodes;
  }

  // ── Path ─────────────────────────────────────────────────────────────────

  /**
   * Materialized, cached path from the root to this node (inclusive).
   * Invalidated when parent changes.
   */
  get path(): readonly TVM[] {
    // Also on a cache hit, the chain is a dependency (R5.2).
    this.#trackParentChain();
    if (this.#pathCache === null) {
      this.#pathCache = this.#buildPath();
    }
    return this.#pathCache;
  }

  // ── Symbol.iterator — supports walk / walkExpanded ───────────────────────

  [Symbol.iterator](): Iterator<TVM> {
    return this.children[Symbol.iterator]();
  }

  // ── Lifecycle override — eager construction ───────────────────────────────

  protected override _onConstruct(): void {
    super._onConstruct();
    if (this.#eagerChildren) {
      // Depth-first: materialize and construct children; the node settles
      // only after every child has (spec/02 §6).
      this._transitionChildren([...this.children], true);
    }
  }

  // ── Structural mutation ──────────────────────────────────────────────────

  /**
   * Adds child to this node's children list, sets its parent, and publishes
   * a TreeStructureChangedMessage(Added) on the hub.
   */
  addChild(child: TVM): void {
    const native = nativeTracking;
    if (native === null) this.#addChild(child);
    // R5.7, R15.2: each structural call is one library mutation while native tracking is on.
    else native.run("addChild()", "mutation", () => {
      this.#addChild(child);
    });
  }

  #addChild(child: TVM): void {
    this.#rejectStructuralReentry();
    // Runtime guard: callers may pass null/undefined from untyped contexts.
    requireChild(child);
    this.#rejectIfDisposed();
    this.#attachChild(child, false);
  }

  /**
   * Removes child from this node's children list and publishes
   * a TreeStructureChangedMessage(Removed) on the hub.
   */
  removeChild(child: TVM): void {
    const native = nativeTracking;
    if (native === null) this.#removeChild(child);
    else native.run("removeChild()", "mutation", () => {
      this.#removeChild(child);
    });
  }

  #removeChild(child: TVM): void {
    this.#rejectStructuralReentry();
    // Runtime guard: callers may pass null/undefined from untyped contexts.
    requireChild(child);
    this.#rejectIfDisposed();
    const list = this.#requireChildren();
    const index = list.indexOf(child);
    if (index < 0) return; // not a child — no-op
    list.splice(index, 1);
    child.#setHierarchicalParent(null);
    // R15.2: every changed node commits before the first send.
    nativeTracking?.commit(this, CHILDREN);
    nativeTracking?.commit(child, PARENT);
    this.#send(
      new TreeStructureChangedMessage(
        this.#self,
        this._name,
        "removed" satisfies TreeStructureChange,
        child,
        index,
      ),
    );
    // The structure message goes first; the child's Parent message follows,
    // so a change made by a Parent subscriber is published after it (ADR-0284).
    child.#notifyParentChanged();
  }

  /**
   * Moves child from its current parent to this node and publishes
   * a TreeStructureChangedMessage(Reparented) on the hub.
   */
  reparentChild(child: TVM): void {
    const native = nativeTracking;
    if (native === null) this.#reparentChild(child);
    else native.run("reparentChild()", "mutation", () => {
      this.#reparentChild(child);
    });
  }

  #reparentChild(child: TVM): void {
    this.#rejectStructuralReentry();
    // Runtime guard: callers may pass null/undefined from untyped contexts.
    requireChild(child);
    this.#rejectIfDisposed();
    this.#attachChild(child, true);
  }

  #attachChild(child: TVM, explicitReparent: boolean): void {
    // spec/18 §7.1: a disposed parent's child list is frozen, so a transfer
    // out of it refuses before any other check.
    if (child.#hierarchicalParent !== null) child.#hierarchicalParent.#rejectIfDisposed();
    if (child.#hierarchicalParent === this.#self) return;

    // HIER-018: reparenting this node or one of its ancestors under
    // itself would create a parent cycle and corrupt depth/path/walk.
    if (this.#isSelfOrAncestor(child)) {
      throw new Error(
        `Cannot reparent '${child.name}' under '${this.name}': ` +
          `it is this node or one of its ancestors (HIER-018).`,
      );
    }

    // Materialize both lists before mutation so a factory failure cannot
    // detach the child from its original parent.
    const list = this.#requireChildren();
    const oldParent = child.#hierarchicalParent;
    let oldList: TVM[] | null = null;
    let oldIndex = -1;
    if (oldParent !== null) {
      oldList = oldParent.#requireChildren();
      oldIndex = oldList.indexOf(child);
    }

    const newIndex = list.length;
    if (oldList !== null && oldIndex >= 0) oldList.splice(oldIndex, 1);
    try {
      list.push(child);
      child.#setHierarchicalParent(this.#self);
    } catch (error) {
      const inserted = list.indexOf(child);
      if (inserted >= 0) list.splice(inserted, 1);
      if (oldList !== null && oldIndex >= 0) oldList.splice(oldIndex, 0, child);
      if (child.#hierarchicalParent !== oldParent) {
        child.#setHierarchicalParent(oldParent);
      }
      throw error;
    }

    // R15.2: every changed node commits before the first send.
    const native = nativeTracking;
    if (native !== null) {
      native.commit(this, CHILDREN);
      if (oldParent !== null) native.commit(oldParent, CHILDREN);
      native.commit(child, PARENT);
    }
    const reparented = explicitReparent || oldParent !== null;
    // HIER-047: items parked while the child was a structural root join the
    // receiver's structural root. This runs only after the link succeeded.
    if (child.#parkedAttachItems.length > 0) {
      this.#treeRoot().#parkedAttachItems.push(...child.#parkedAttachItems);
      child.#parkedAttachItems = [];
    }
    // Trigger (c) of registered reactive state: the linked child of an activated node is activated before the
    // structure message (R4.2).
    activateAttached(this, [child]);
    this.#send(
      new TreeStructureChangedMessage(
        this.#self,
        this._name,
        (reparented ? "reparented" : "added") satisfies TreeStructureChange,
        child,
        reparented ? -1 : newIndex,
      ),
    );
    // The structure message goes first; the child's Parent message follows,
    // so a change made by a Parent subscriber is published after it (ADR-0284).
    child.#notifyParentChanged();
  }

  /** Number of missing-parent items retained on this node's structural root. */
  get parkedAttachCount(): number {
    return this.#treeRoot().#parkedAttachItems.length;
  }

  /**
   * Attach an out-of-order, consumer-keyed batch beneath the structural root.
   * Ordinary ingestion anomalies are returned as typed rejections and never
   * replace an already-materialized node with the same key.
   */
  attachMany<TKey>(
    items: Iterable<TVM>,
    options: BatchAttachOptions<TVM, TKey>,
  ): BatchAttachResult<TVM> {
    const native = nativeTracking;
    if (native === null) return this.#attachMany(items, options);
    return native.run("attachMany()", "mutation", () => this.#attachMany(items, options));
  }

  #attachMany<TKey>(
    items: Iterable<TVM>,
    options: BatchAttachOptions<TVM, TKey>,
  ): BatchAttachResult<TVM> {
    this.#rejectStructuralReentry();
    this.#rejectIfDisposed();
    const root = this.#treeRoot();
    root.#rejectIfDisposed();
    const incoming = Array.from(items);
    const parked = [...root.#parkedAttachItems];
    root.#parkedAttachItems = [];
    const state: BatchAttachState<TVM, TKey> = {
      root,
      options,
      parked,
      incoming,
      policy: options.onMissingParent ?? MissingParentPolicy.Park,
      added: [],
      duplicates: [],
      orphans: [],
      rejections: [],
      existing: new Map<TKey, TVM>(),
      candidates: [],
      candidateKeys: new Set<TKey>(),
      candidateOwnKeys: new Map<TKey, TVM>(),
      descendantClaims: new Map<TKey, TVM>(),
    };
    if (!this.#indexExisting(state)) return batchResult(state);
    this.#classify(state);
    const unresolved = this.#resolveParents(state);
    this.#classifyUnresolved(state, unresolved);
    return batchResult(state);
  }

  /**
   * Phase 1 (spec/18 §6): index the keys of the existing tree. Returns false
   * when a selector failed: every parked and incoming item is then rejected as
   * SelectorFailed, and the parked list is kept.
   */
  #indexExisting<TKey>(state: BatchAttachState<TVM, TKey>): boolean {
    const { root, options, parked, incoming, existing, rejections } = state;
    try {
      for (const node of root.#materializedSubtree()) {
        const key = options.keyOf(node);
        this.#validateBatchKey(key);
        if (!existing.has(key)) existing.set(key, node);
      }
    } catch (error) {
      root.#parkedAttachItems.push(...parked);
      // A parked instance and a repeated incoming instance are each rejected
      // once (HIER-029, ADR-0281 rule 2).
      const seen = new Set<TVM>(parked);
      const fresh: TVM[] = [];
      for (const item of incoming) {
        if (seen.has(item)) continue;
        seen.add(item);
        fresh.push(item);
      }
      for (const item of [...parked, ...fresh]) {
        rejections.push(this.#rejection(
          item,
          BatchAttachRejectionReason.SelectorFailed,
          error,
        ));
      }
      return false;
    }
    return true;
  }

  /**
   * Phase 2 (spec/18 §6, ADR-0212): classify each parked item, then each
   * incoming item, as a candidate, a duplicate or a rejection. A candidate
   * claims the keys of its materialized subtree.
   */
  #classify<TKey>(state: BatchAttachState<TVM, TKey>): void {
    const {
      root,
      options,
      parked,
      incoming,
      policy,
      existing,
      duplicates,
      rejections,
      candidates,
      candidateKeys,
      candidateOwnKeys,
      descendantClaims,
    } = state;
    const activeItems: Array<readonly [TVM, boolean]> = [
      ...parked.map((item) => [item, true] as const),
      ...incoming.map((item) => [item, false] as const),
    ];
    const seen = new Set<TVM>();
    for (const [item, wasParked] of activeItems) {
      // A later copy of an instance this batch already classified gets no
      // report; the first copy keeps its outcome (HIER-029, ADR-0281).
      if (seen.has(item)) continue;
      seen.add(item);
      let key: TKey;
      let parentKey: TKey | null;
      try {
        key = options.keyOf(item);
        this.#validateBatchKey(key);
        parentKey = options.parentKeyOf(item);
        if (parentKey !== null) this.#validateBatchKey(parentKey);
      } catch (error) {
        if (wasParked) root.#parkedAttachItems.push(item);
        rejections.push(this.#rejection(
          item,
          BatchAttachRejectionReason.SelectorFailed,
          error,
        ));
        continue;
      }

      if (existing.has(key)) {
        duplicates.push(item);
        rejections.push({ item, reason: BatchAttachRejectionReason.DuplicateExistingKey });
        continue;
      }
      if (descendantClaims.get(key) === item) {
        // The item is a descendant of an earlier candidate, so it is attached
        // outside the indexed tree (spec/18 §6, ADR-0212).
        rejections.push({ item, reason: BatchAttachRejectionReason.AlreadyAttached });
        continue;
      }
      if (candidateOwnKeys.get(key) === item) {
        // HIER-048: the same instance as the candidate that holds its key is one
        // entry, so a parked item sent again is neither reported nor attached twice.
        continue;
      }
      if (candidateKeys.has(key)) {
        duplicates.push(item);
        rejections.push({ item, reason: BatchAttachRejectionReason.DuplicateBatchKey });
        continue;
      }
      if (item.#hierarchicalParent !== null) {
        rejections.push({ item, reason: BatchAttachRejectionReason.AlreadyAttached });
        continue;
      }

      // The candidate also claims every key of its materialized subtree
      // (spec/18 §6, ADR-0212); the first claim of a key stays authoritative.
      const subtree: Array<readonly [TKey, TVM]> = [];
      const claimed = new Set<TKey>([key]);
      let subtreeRejection: BatchAttachRejectionReason | null = null;
      let subtreeError: unknown = undefined;
      for (const descendant of item.#materializedSubtree().slice(1)) {
        let descendantKey: TKey;
        try {
          descendantKey = options.keyOf(descendant);
          this.#validateBatchKey(descendantKey);
        } catch (error) {
          subtreeRejection = BatchAttachRejectionReason.SelectorFailed;
          subtreeError = error;
          break;
        }
        if (existing.has(descendantKey)) {
          subtreeRejection = BatchAttachRejectionReason.DuplicateExistingKey;
          break;
        }
        if (candidateKeys.has(descendantKey) || claimed.has(descendantKey)) {
          subtreeRejection = BatchAttachRejectionReason.DuplicateBatchKey;
          break;
        }
        claimed.add(descendantKey);
        subtree.push([descendantKey, descendant]);
      }
      if (subtreeRejection === BatchAttachRejectionReason.SelectorFailed) {
        if (wasParked) root.#parkedAttachItems.push(item);
        rejections.push(this.#rejection(item, subtreeRejection, subtreeError));
        continue;
      }
      if (subtreeRejection !== null) {
        duplicates.push(item);
        rejections.push({ item, reason: subtreeRejection });
        continue;
      }

      for (const claim of claimed) candidateKeys.add(claim);
      candidateOwnKeys.set(key, item);
      for (const [subtreeKey, node] of subtree) descendantClaims.set(subtreeKey, node);
      candidates.push({
        item,
        key,
        parentKey,
        retainIfMissing: wasParked || policy === MissingParentPolicy.Park,
        subtree,
      });
    }
  }

  /**
   * Phase 3 (spec/18 §6): attach each candidate whose parent is in the tree,
   * in rounds, until a round attaches nothing. Returns the candidates that
   * remain unattached.
   */
  #resolveParents<TKey>(
    state: BatchAttachState<TVM, TKey>,
  ): BatchAttachCandidate<TVM, TKey>[] {
    const { root, existing, candidates, added, rejections } = state;
    let unresolved = candidates;
    while (unresolved.length > 0) {
      const next: BatchAttachCandidate<TVM, TKey>[] = [];
      let progressed = false;
      for (const candidate of unresolved) {
        const parent = candidate.parentKey === null
          ? root
          : existing.get(candidate.parentKey);
        if (parent === undefined) {
          next.push(candidate);
          continue;
        }
        // HIER-047: the candidate's parked items, read before its attach. A
        // rolled-back attach returns them to the candidate.
        const carriedParked = [...candidate.item.#parkedAttachItems];
        try {
          parent.addChild(candidate.item);
        } catch (error) {
          this.#rollbackBatchAttach(parent, candidate.item);
          if (carriedParked.length > 0) {
            root.#parkedAttachItems = root.#parkedAttachItems.filter(
              (item) => !carriedParked.includes(item),
            );
            candidate.item.#parkedAttachItems = carriedParked;
          }
          rejections.push(this.#rejection(
            candidate.item,
            BatchAttachRejectionReason.AttachmentFailed,
            error,
          ));
          continue;
        }
        existing.set(candidate.key, candidate.item);
        for (const [subtreeKey, node] of candidate.subtree) existing.set(subtreeKey, node);
        added.push(candidate.item);
        progressed = true;
      }
      unresolved = next;
      if (!progressed) break;
    }
    return unresolved;
  }

  /**
   * Phase 4 (spec/18 §6, ADR-0281): drop the parked copies of items this batch
   * attached, then classify the unattached rest as cycles, orphans or parked
   * items.
   */
  #classifyUnresolved<TKey>(
    state: BatchAttachState<TVM, TKey>,
    unresolved: BatchAttachCandidate<TVM, TKey>[],
  ): void {
    const { root, added, orphans, rejections } = state;
    // An item this batch attached is in the tree now, so an earlier move of its parked
    // copy onto the root's list is stale and is dropped (ADR-0281).
    const attachedHere = new Set<TVM>(added);
    root.#parkedAttachItems = root.#parkedAttachItems.filter((item) => !attachedHere.has(item));

    // A subtree key maps to the candidate that claims it, so a parent key
    // that names the candidate's own descendant is a cycle (ADR-0212).
    const unresolvedByKey = new Map<TKey, BatchAttachCandidate<TVM, TKey>>();
    for (const candidate of unresolved) {
      unresolvedByKey.set(candidate.key, candidate);
      for (const [subtreeKey] of candidate.subtree) unresolvedByKey.set(subtreeKey, candidate);
    }
    for (const candidate of unresolved) {
      const isCycle = this.#batchParentChainCycles(candidate, unresolvedByKey);
      const reason = isCycle
        ? BatchAttachRejectionReason.Cycle
        : BatchAttachRejectionReason.MissingParent;
      rejections.push({ item: candidate.item, reason });
      if (!isCycle) {
        orphans.push(candidate.item);
        if (candidate.retainIfMissing) root.#parkedAttachItems.push(candidate.item);
      }
    }
  }

  /**
   * Drops this node's materialized child cache. The next `children` access
   * invokes `childrenFactory` again. Invalidating an unmaterialized node is a
   * no-op.
   */
  invalidateChildren(): void {
    const native = nativeTracking;
    if (native === null) this.#invalidateChildren();
    else native.run("invalidateChildren()", "mutation", () => {
      this.#invalidateChildren();
    });
  }

  #invalidateChildren(): void {
    this.#rejectStructuralReentry();
    this.#rejectIfDisposed();
    if (this.#children === null) return;
    for (const child of this.#children) {
      if (child.#hierarchicalParent !== this.#self) continue;
      child.#hierarchicalParent = null;
      child.#root = child;
      child.#pathCache = null;
      child.#invalidatePathCacheDescendants();
      nativeTracking?.commit(child, PARENT);
    }
    this.#children = null;
    nativeTracking?.commit(this, CHILDREN);
    this.#send(
      PropertyChangedMessage.create(
        this.#self,
        this._name,
        "children",
      ),
    );
  }

  /**
   * Drops cached children for this node and all materialized descendants.
   *
   * The traversal uses an explicit stack, so the depth of the tree is not
   * limited by the call stack (ADR-0247 D3). It keeps the recursive order: a
   * node's children are visited first, then the node's own child cache is
   * dropped. A disposed descendant keeps its own cache, but its children are
   * still visited (spec/18 §7.1).
   */
  invalidateSubtree(): void {
    const native = nativeTracking;
    if (native === null) this.#invalidateSubtree();
    else native.run("invalidateSubtree()", "mutation", () => {
      this.#invalidateSubtree();
    });
  }

  #invalidateSubtree(): void {
    this.#rejectStructuralReentry();
    this.#rejectIfDisposed();
    const top = this.#invalidationFrame(true);
    if (top === null) return;
    const stack: InvalidationFrame<TVM>[] = [top];
    while (stack.length > 0) {
      const frame = stack[stack.length - 1] as InvalidationFrame<TVM>;
      if (frame.next < frame.pending.length) {
        const child = frame.pending[frame.next] as TVM;
        frame.next += 1;
        const childFrame = child.#invalidationFrame(
          child.status !== ConstructionStatus.Disposed,
        );
        if (childFrame !== null) stack.push(childFrame);
        continue;
      }
      stack.pop();
      if (frame.live) frame.node.invalidateChildren();
    }
  }

  /**
   * The frame that visits this node's materialized children, or null when
   * there are none. It is one step of {@link invalidateSubtree}.
   */
  #invalidationFrame(live: boolean): InvalidationFrame<TVM> | null {
    this.#rejectStructuralReentry();
    if (this.#children === null) return null;
    return { node: this.#self, pending: [...this.#children], next: 0, live };
  }

  protected override _onDispose(): void {
    this.#parkedAttachItems = [];
    super._onDispose();
  }

  // ── Private helpers ──────────────────────────────────────────────────────

  #materializeChildren(): TVM[] {
    if (this.#materializingChildren) {
      this.#materializationReentered = true;
      throw new Error("children factory re-entered structural materialization");
    }
    this.#materializingChildren = true;
    this.#materializationReentered = false;
    try {
      const children = Array.from(
        this.#childrenFactory(this.#self),
      );
      if (this.#didMaterializationReenter()) {
        throw new Error("children factory re-entered a structural operation");
      }
      const seen = new Set<TVM>();
      for (const child of children) {
        const candidate: unknown = child;
        if (candidate == null) {
          throw new Error("children factory returned null or undefined");
        }
        if (seen.has(child)) {
          throw new Error("children factory returned duplicate child identity");
        }
        seen.add(child);
        // The HIER-018 test runs first, so an ancestor keeps its message. A
        // parentless child is tested in O(1). A parented child walks the
        // ancestors only when it shares this tree, and the walk only chooses the
        // message (ADR-0248 R1, which keeps ADR-0247 D2 for factory children).
        if (this.#isSelfOrAncestor(child)) {
          throw new Error("children factory returned this node or one of its ancestors");
        }
        if (child.#hierarchicalParent !== null) {
          throw new Error("children factory returned an already-parented child");
        }
      }
      for (const child of children) {
        child.#hierarchicalParent = this.#self;
        child.#root = this.#root;
        child.#pathCache = null;
        child.#invalidatePathCacheDescendants();
        nativeTracking?.commit(child, PARENT);
      }
      return children;
    } finally {
      this.#materializingChildren = false;
      this.#materializationReentered = false;
    }
  }

  #rejectStructuralReentry(): void {
    if (!this.#materializingChildren) return;
    this.#materializationReentered = true;
    throw new Error(
      "children factory re-entered a structural operation on its receiver",
    );
  }

  /** spec/18 §7.1: a disposed node refuses structural calls (ADR-0190). */
  #rejectIfDisposed(): void {
    if (this.status !== ConstructionStatus.Disposed) return;
    throw new Error(
      `'${this.name}' is disposed; its child list no longer changes (spec/18 §7.1)`,
    );
  }

  #didMaterializationReenter(): boolean {
    return this.#materializationReentered;
  }

  #treeRoot(): TVM {
    return this.#root;
  }

  /**
   * The HIER-018 test for a candidate child, in the order of ADR-0248 R2.
   * (a) The receiver itself is a cycle. (b) A candidate with another stored
   * root is in another tree, so no cycle is possible and the test is O(1).
   * (c) In this tree, a parentless candidate is the root, which is an ancestor
   * of the receiver, so the test is O(1). (d) Otherwise the candidate has a
   * parent in this tree, and only this case walks the receiver's ancestors.
   */
  #isSelfOrAncestor(candidate: TVM): boolean {
    if (candidate === this.#self) return true;
    if (candidate.#root !== this.#root) return false;
    if (candidate.#hierarchicalParent === null) return true;
    for (
      let node: TVM | null = this.#self;
      node !== null;
      node = node.#hierarchicalParent
    ) {
      if (node === candidate) return true;
    }
    return false;
  }

  #validateBatchKey(key: unknown): void {
    if (key == null) throw new Error("keyOf must not return null or undefined");
  }

  #batchParentChainCycles<TKey>(
    candidate: BatchAttachCandidate<TVM, TKey>,
    unresolved: Map<TKey, BatchAttachCandidate<TVM, TKey>>,
  ): boolean {
    const seen = new Set<TKey>();
    let current: BatchAttachCandidate<TVM, TKey> | undefined = candidate;
    while (current !== undefined) {
      if (seen.has(current.key)) return true;
      seen.add(current.key);
      if (current.parentKey === null) return false;
      current = unresolved.get(current.parentKey);
    }
    return false;
  }

  #rollbackBatchAttach(parent: TVM, child: TVM): void {
    if (parent.#children !== null) {
      const index = parent.#children.indexOf(child);
      if (index >= 0) parent.#children.splice(index, 1);
    }
    child.#hierarchicalParent = null;
    child.#root = child;
    child.#pathCache = null;
    child.#invalidatePathCacheDescendants();
    nativeTracking?.commit(parent, CHILDREN);
    nativeTracking?.commit(child, PARENT);
  }

  #rejection(
    item: TVM,
    reason: BatchAttachRejectionReason,
    error: unknown,
  ): BatchAttachRejection<TVM> {
    const detail = error instanceof Error ? error.message : String(error);
    return { item, reason, detail };
  }

  #ensureChildrenMaterialized(): void {
    if (this.#children !== null) return;
    const native = nativeTracking;
    if (native === null) this.#materialize();
    // R5.7, R15.2: the factory runs untracked as one library mutation, also when a frame's read materializes the
    // children, which is not refused. Inside an evaluation the commits wait until the outermost evaluation returns.
    else native.run(null, "mutation", () => {
      this.#materialize();
    });
  }

  #materialize(): void {
    const children = this.#materializeChildren();
    this.#children = children;
    // Trigger (c) of registered reactive state: the children of an activated node are activated after the
    // assignment, so a baseline that reads `children` does not call the factory again (R4.2).
    activateAttached(this, children);
  }

  /** Materialize if needed and return the non-null children list. */
  #requireChildren(): TVM[] {
    this.#ensureChildrenMaterialized();
    // Safe: #ensureChildrenMaterialized guarantees #children is non-null.
    return this.#children as TVM[];
  }

  #buildPath(): readonly TVM[] {
    const chain: TVM[] = [];
    let node: TVM | null = this.#self;
    while (node !== null) {
      chain.push(node);
      node = node.#hierarchicalParent;
    }
    chain.reverse();
    return chain;
  }

  /**
   * Links this node to parent and restamps its subtree. It publishes nothing: a
   * structural call calls #notifyParentChanged after its own
   * TreeStructureChangedMessage (ADR-0284).
   */
  #setHierarchicalParent(parent: TVM | null): void {
    if (this.#hierarchicalParent === parent) return;
    this.#hierarchicalParent = parent;
    this.#root = parent === null ? this.#self : parent.#root;
    this.#pathCache = null; // Invalidate path cache.
    this.#invalidatePathCacheDescendants();
  }

  /** Publishes the Parent PropertyChangedMessage for this node on its hub. */
  #notifyParentChanged(): void {
    this.#send(
      PropertyChangedMessage.create(
        this.#self,
        this._name,
        "parent",
      ),
    );
  }

  /**
   * Sends `message` from this node on its hub. With native tracking on, it is a publication of this node: its queued
   * announcements go first (R9.8). The structural call committed the changed nodes before (R15.2). The flush can
   * dispose this node, which then sends nothing more (spec/02 invariant 3).
   */
  #send(message: IMessage): void {
    const native = nativeTracking;
    if (native === null) this._hub.send(message);
    else native.publish(this, () => {
      if (this.status !== ConstructionStatus.Disposed) this._hub.send(message);
    });
  }

  /** Records a read of the `parent` node of this node and of each ancestor: the chain of `depth` and `path` (R5.3). */
  #trackParentChain(): void {
    const native = nativeTracking;
    if (native === null) return;
    for (let node: TVM | null = this.#self; node !== null; node = node.#hierarchicalParent) {
      native.track(node, "parent");
    }
  }

  /**
   * Clears the path cache of every materialized descendant and restamps it
   * with this node's root (ADR-0247 D1). The caller sets this node's own root
   * first. The restamp shares this pass, so a move costs one traversal of the
   * materialized subtree.
   */
  #invalidatePathCacheDescendants(): void {
    const stack: TVM[] = [this.#self];
    while (stack.length > 0) {
      const node = stack.pop() as TVM;
      if (node.#children === null) continue;
      for (const child of node.#children) {
        child.#pathCache = null;
        child.#root = this.#root;
        stack.push(child);
      }
    }
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof HierarchicalVM = HierarchicalVM;

// ---------------------------------------------------------------------------
// Builder (colocated per the canonical TS builder pattern; see
// `componentVM.ts` for the reference structure). Per ADR-0035 §2 H1 / H2.
// ---------------------------------------------------------------------------

/**
 * Context object passed to a {@link HierarchicalVMBuilder}'s `vmFactory`
 * callable. Carries the settled, validated construction options so the
 * factory can instantiate the concrete TVM subclass.
 *
 * It is {@link HierarchicalVMOptions} with `hub` and `dispatcher` required:
 * `build()` always supplies both, so `super(context)` binds the constructor
 * overload with services rather than the deprecated one.
 */
export type HierarchicalVMConstructionContext<TModel, TVM> =
  HierarchicalVMOptions<TModel, TVM> & { hub: IMessageHub; dispatcher: IDispatcher };

/**
 * Immutable fluent builder for {@link HierarchicalVM}.
 *
 * Required setters: {@link model}, {@link childrenFactory}, {@link services},
 * {@link vmFactory}.
 *
 * Optional setters: {@link name}, {@link hint}, {@link eagerChildren}.
 *
 * Withers: {@link withDefaultServices} — explicit opt-in to default
 * `MessageHub` + `RxDispatcher.immediate()` wiring (mirrors Python's
 * `with_default_services()`; ADR-0035 §2 H2).
 *
 * `vmFactory` is required because TS classes erase their generic-type
 * identity at runtime: the builder cannot itself instantiate a concrete TVM
 * subclass. Consumers supply a factory `(ctx) => new MyNode(ctx)` instead.
 *
 * Each setter returns a NEW builder instance (BLD-001). `build()` validates
 * each required field and throws {@link BuilderValidationError} on the first
 * missing one (BLD-002).
 */
interface HierarchicalVMBuilderState<TModel, TVM extends HierarchicalVM<TModel, TVM>> {
  model: TModel | undefined;
  modelSet: boolean;
  childrenFactory: ((parent: TVM) => Iterable<TVM>) | null;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  name: string | null;
  hint: string;
  eagerChildren: boolean;
  vmFactory: ((ctx: HierarchicalVMConstructionContext<TModel, TVM>) => TVM) | null;
}

function hierarchicalVMBuilderDefaults<
  TModel,
  TVM extends HierarchicalVM<TModel, TVM>,
>(): HierarchicalVMBuilderState<TModel, TVM> {
  return {
    model: undefined,
    modelSet: false,
    childrenFactory: null,
    hub: null,
    dispatcher: null,
    name: null,
    hint: "",
    eagerChildren: false,
    vmFactory: null,
  };
}

/** Builds a {@link HierarchicalVM}. Its build() validates the required fields (spec/10-builders.md). */
export class HierarchicalVMBuilder<
  TModel,
  TVM extends HierarchicalVM<TModel, TVM>,
> {
  #state: Readonly<HierarchicalVMBuilderState<TModel, TVM>>;

  constructor(from?: HierarchicalVMBuilder<TModel, TVM>) {
    this.#state = from
      ? from.#state
      : hierarchicalVMBuilderDefaults<TModel, TVM>();
  }

  #with(
    patch: Partial<HierarchicalVMBuilderState<TModel, TVM>>,
  ): HierarchicalVMBuilder<TModel, TVM> {
    const b = new HierarchicalVMBuilder<TModel, TVM>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  /** Set the required domain model carried by the node. */
  model(value: TModel): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ model: value, modelSet: true });
  }

  /** Set the required children factory `(parent) => Iterable<TVM>`. */
  childrenFactory(
    fn: (parent: TVM) => Iterable<TVM>,
  ): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ childrenFactory: fn });
  }

  /** Set the required message hub + dispatcher pair. */
  services(
    hub: IMessageHub,
    dispatcher: IDispatcher,
  ): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ hub, dispatcher });
  }

  /** Set the optional `name` (default: concrete class name). */
  name(value: string): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ name: value });
  }

  /** Set the optional `hint` (default: empty string). */
  hint(value: string): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ hint: value });
  }

  /**
   * When `true`, this node materializes and constructs its children at
   * construct() time (depth-first). The option applies per node (spec/18 §4).
   * Default: `false`.
   */
  eagerChildren(value: boolean): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ eagerChildren: value });
  }

  /**
   * Set the required factory that instantiates the concrete TVM subclass.
   *
   * TS erases generic-type identity at runtime, so the builder cannot
   * instantiate a concrete TVM directly — consumers wire a factory:
   *
   * ```ts
   * .vmFactory((ctx) => new MyNode(ctx))
   * ```
   */
  vmFactory(
    fn: (ctx: HierarchicalVMConstructionContext<TModel, TVM>) => TVM,
  ): HierarchicalVMBuilder<TModel, TVM> {
    return this.#with({ vmFactory: fn });
  }

  /**
   * Chainable Wither that wires a fresh {@link MessageHub} +
   * {@link RxDispatcher.immediate} pair in a single call. Mirrors Python's
   * `with_default_services()` per ADR-0035 §2 H2 — makes the implicit-default
   * behavior of {@link HierarchicalVM}'s constructor visible at the call site.
   */
  withDefaultServices(): HierarchicalVMBuilder<TModel, TVM> {
    return this.services(new MessageHub(), RxDispatcher.immediate());
  }

  /**
   * Validate required fields and construct the concrete TVM by invoking
   * `vmFactory` with the settled options.
   *
   * @throws {BuilderValidationError} If `model`, `childrenFactory`,
   *   `services`, or `vmFactory` is not set.
   */
  build(): TVM {
    const s = this.#state;
    if (!s.modelSet) throw new BuilderValidationError("model");
    if (isUnset(s.childrenFactory))
      throw new BuilderValidationError("childrenFactory");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");
    if (isUnset(s.vmFactory)) throw new BuilderValidationError("vmFactory");

    const ctx: HierarchicalVMConstructionContext<TModel, TVM> = {
      model: s.model as TModel,
      childrenFactory: s.childrenFactory,
      hub: s.hub,
      dispatcher: s.dispatcher,
      eagerChildren: s.eagerChildren,
      hint: s.hint,
    };
    if (s.name !== null) ctx.name = s.name;

    // The builder stays the receiver, so a `function` factory sees it as `this`.
    return s.vmFactory.call(this, ctx);
  }
}
