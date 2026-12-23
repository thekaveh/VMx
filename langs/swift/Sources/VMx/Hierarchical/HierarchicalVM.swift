import Combine
//
// HierarchicalVM<TModel, TVM> — first-class recursive tree ViewModel.
//
// Each node carries a typed `TModel` and may contain children of the same
// concrete type `TVM`. Children are lazy by default (the factory runs on first
// access, then the result is cached); eager materialization is opt-in via the
// `eagerChildren` constructor flag (HIER-007..009).
//
// This is the foundational tree-identity type for the hierarchical area,
// including structural mutation, capability composition, and fluent building.
//
// CRTP (curiously recurring template pattern), ADR-0028 §3.2: `TVM` is the
// concrete subclass — the canonical concrete shape is
// `final class MyNode: HierarchicalVM<MyModel, MyNode>`.
//
// CROSS-FLAVOR DIVERGENCE (ADR-0061 §2.1). C#/TS express the
// recursive bound directly (`where TVM : HierarchicalVM<TModel, TVM>` /
// `TVM extends HierarchicalVM<TModel, TVM>`). Swift's compiler REJECTS the
// equivalent class constraint `TVM: HierarchicalVM<TModel, TVM>` as a
// "self-referential generic requirement". So Swift binds `TVM: AnyObject` (the
// closest expressible bound) and recovers the recursive guarantee with two
// isolated, always-safe downcasts:
//   • `selfNode` (`self as! TVM`) — the concrete view of `self`, used wherever a
//     `TVM` is required (parent links, sibling identity, path elements).
//   • `node(_:)` (`vm as! HierarchicalVM<TModel, TVM>`) — the base view of a
//     neighbour, used to read its tree members (`parent`, `children`, `depth`).
// Both are sound because every `TVM` in this design IS a
// `HierarchicalVM<TModel, TVM>` subclass at runtime. Concentrating the casts in
// these two members keeps every other self/neighbour reference cast-free.
//
// See spec/18-hierarchical-vm.md and ADR-0028.
//
import Foundation

/// Errors from `HierarchicalVM` structural changes.
///
/// - `invalidReparent`: `reparentChild(_:)` would create a cycle (HIER-018):
///   the child is `self` or one of `self`'s ancestors. `addChild` and
///   `reparentChild` also report it for a child that has an owner.
/// - `invalidFactoryOutput`: the lazy children factory returned invalid output,
///   such as a child that has an owner, or a structural change re-entered
///   while children were loading (HIER-032).
///   `addChild` and `removeChild` return it; `reparentChild` throws it.
/// - `disposed`: a structural call reached a disposed node, or would take a
///   child out of a disposed parent (spec/18 §7.1, ADR-0190, HIER-041).
///   `addChild` and `removeChild` return it; `reparentChild` throws it.
public enum HierarchyError: Error {
    case invalidReparent
    case invalidFactoryOutput
    case disposed
}

extension HierarchyError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .invalidReparent:
            return
                "Reparenting would create a cycle: the child is this node or one of its ancestors."
        case .invalidFactoryOutput:
            return "The children factory returned invalid output, or a structural change "
                + "re-entered while children were loading."
        case .disposed:
            return "The structural operation reached a disposed node."
        }
    }
}

/// Missing-parent retention policy for batch hierarchy ingestion.
public enum MissingParentPolicy: Equatable {
    case park
    case reject
}

/// Typed reason why one batch item was not attached.
public enum BatchAttachRejectionReason: Equatable {
    case duplicateExistingKey
    case duplicateBatchKey
    case alreadyAttached
    case missingParent
    case cycle
    case selectorFailed
    case attachmentFailed
}

/// One typed, non-throwing batch-attachment rejection.
public struct BatchAttachRejection<TVM> {
    public let item: TVM
    public let reason: BatchAttachRejectionReason
    public let detail: String?

    init(item: TVM, reason: BatchAttachRejectionReason, detail: String? = nil) {
        self.item = item
        self.reason = reason
        self.detail = detail
    }
}

/// Structured result of one batch-attachment attempt.
public struct BatchAttachResult<TVM> {
    public let added: [TVM]
    public let duplicates: [TVM]
    public let orphans: [TVM]
    public let rejections: [BatchAttachRejection<TVM>]
}

private struct BatchAttachCandidate<TVM, Key: Hashable> {
    let item: TVM
    let key: Key
    let parentKey: Key?
    let retainIfMissing: Bool
    /// Keys and nodes of the candidate's materialized descendants, in
    /// pre-order (spec/18 §6, ADR-0212). They join the index on attach.
    let subtree: [(key: Key, node: TVM)]
}

/// Abstract recursive tree ViewModel. Concrete subclasses follow the CRTP
/// shape, e.g. `final class MyNode: HierarchicalVM<MyModel, MyNode>`.
///
/// - `TModel`: per-node domain model.
/// - `TVM`: the concrete subclass. Bound to `AnyObject` because Swift cannot
///   express the self-referential class constraint
///   `TVM: HierarchicalVM<TModel, TVM>` (see the file header); the recursive
///   relationship is upheld at runtime via `selfNode` / `node(_:)`.
open class HierarchicalVM<TModel, TVM: AnyObject>: ComponentVMBase {

    // ── Construction inputs ─────────────────────────────────────────────

    /// The domain model carried by this tree node.
    public let model: TModel

    /// Factory that produces this node's children. Invoked once, lazily, on
    /// first access to `children` (or eagerly at construct() time when
    /// `eagerChildren` is set).
    private let childrenFactory: (TVM) -> [TVM]

    /// When `true`, this node materializes and constructs its children at
    /// construct() time (depth-first, HIER-008/009). The option applies per
    /// node (spec/18 §4).
    private let eagerChildren: Bool

    // ── Tree links / caches ─────────────────────────────────────────────

    /// The parent node; `nil` when this node is the root.
    ///
    /// Weak to break the ARC retain cycle: a parent holds strong references to
    /// its children (via the materialized `children` array), so the upward link
    /// must be weak or the whole subtree would leak. `TVM: AnyObject`, so `weak`
    /// is well-formed. A native node: a read inside a frame is tracked
    /// (R15.1), and `depth`, `isRoot`, `isFirst`, `isLast` and `path` are
    /// tracked through it. `parentLink` stores the link. The `weak` keyword
    /// and the private setter are kept only so that the public API digest
    /// stays identical: the property used to be stored.
    public private(set) weak var parent: TVM? {
        get {
            _trackNative("parent")
            return parentLink
        }
        set { parentLink = newValue }
    }

    /// The weak parent link behind `parent`; the library reads it untracked.
    private weak var parentLink: TVM?

    /// Lazily-populated, cached children. `nil` until first materialization.
    private var _children: [TVM]?

    /// Cached root→self path. `nil` until first access. (Invalidation on
    /// reparent keeps the cached path consistent with structural mutation.)
    /// The cache holds weak references: a strong array would contain `self`
    /// and its ancestors and keep the node alive (the `parent` link is weak
    /// for the same reason).
    private var _pathCache: [WeakPathNode<TVM>]?

    /// The root of this node's tree (ADR-0247 D1). A root holds itself. A child
    /// takes its parent's root when it attaches, and a moved or detached subtree
    /// is restamped in the same traversal that clears its path caches, so the
    /// root of a node is read in O(1). The link is weak, like `parent`: a strong
    /// link would form an ARC cycle with the children array, and a root does not
    /// keep itself alive. A nil link means the root was released with its tree,
    /// and `treeRoot()` then walks the parent links to the topmost live
    /// ancestor, the root of the surviving subtree (ADR-0249, which amends
    /// ADR-0248 §2.3).
    private weak var rootLink: TVM?

    private var materializingChildren = false
    private var materializationReentered = false

    /// Missing-parent items retained on this structural root.
    private var parkedAttachItems: [TVM] = []

    // ── CRTP downcasts (isolated; see file header) ──────────────────────

    /// The concrete-subclass (CRTP) view of `self`. Every `TVM` IS a
    /// `HierarchicalVM<TModel, TVM>` at runtime, but the compiler cannot prove
    /// it through the generic base — so the one `self as! TVM` lives here.
    private var selfNode: TVM { self as! TVM }

    /// The base `HierarchicalVM` view of a neighbour `TVM`, recovered so its
    /// tree members can be read. Sound for the same reason as `selfNode`: every
    /// `TVM` is a `HierarchicalVM<TModel, TVM>` subclass. Isolated here rather
    /// than scattered across `depth` / `isFirst` / `isLast` / path building.
    private func node(_ vm: TVM) -> HierarchicalVM<TModel, TVM> {
        vm as! HierarchicalVM<TModel, TVM>
    }

    // ── Construction ────────────────────────────────────────────────────

    /// - Parameters:
    ///   - model: the per-node domain model.
    ///   - childrenFactory: produces children given the (CRTP) parent node;
    ///     invoked lazily on first `children` access.
    ///   - hub: required message hub (ADR-0052 — no implicit default).
    ///   - dispatcher: required dispatcher (ADR-0052 — no implicit default).
    ///   - name: node name; when empty, defaults to the concrete type name
    ///     (`String(describing: TVM.self)`) — the Swift expression of HIER-017's
    ///     "name defaults to the concrete VM type name". `TVM.self` is used
    ///     rather than `type(of: self)` because `self` is not available before
    ///     `super.init`; under the canonical `final class` CRTP shape the two
    ///     resolve to the same name.
    ///   - hint: optional hint string.
    ///   - eagerChildren: when `true`, this node materializes and constructs its
    ///     children at `construct()` time. The option applies to this node's
    ///     children only. It continues deeper only through children that are
    ///     eager themselves.
    public init(
        model: TModel,
        childrenFactory: @escaping (TVM) -> [TVM],
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        name: String = "",
        hint: String = "",
        eagerChildren: Bool = false
    ) {
        self.model = model
        self.childrenFactory = childrenFactory
        self.eagerChildren = eagerChildren
        let resolvedName = name.isEmpty ? String(describing: TVM.self) : name
        super.init(
            name: resolvedName,
            hint: hint,
            hub: hub,
            dispatcher: dispatcher
        )
        // A new node is the root of its own tree (ADR-0247 D1).
        rootLink = selfNode
    }

    // ── Tree identity ───────────────────────────────────────────────────

    /// `true` when this node has no parent.
    public var isRoot: Bool { parent == nil }

    /// Distance from the root. Root is 0; a child is `parent.depth + 1`.
    /// Inside a frame it reads the `parent` node of this node and of each
    /// ancestor (R5.2, R15.1).
    public var depth: Int {
        var count = 0
        var ancestor = parentLink
        while let current = ancestor {
            count += 1
            ancestor = node(current).parentLink
        }
        trackParentChain()
        return count
    }

    /// The ordered child nodes. Lazily materialized on first access — the
    /// factory runs once (seeding each child's `parent` to this node), then the
    /// result is cached for the lifetime of the node.
    ///
    /// Fails fast (traps) when the factory returns structurally invalid
    /// output (spec/18 §4). Use `tryChildren()` to handle that case; the tree
    /// utilities `walk`, `walkExpanded` and `find` read `tryChildren()` and
    /// throw instead (spec/13 §6.1, ADR-0170).
    public var children: [TVM] {
        switch tryChildren() {
        case .success(let children):
            return children
        case .failure:
            preconditionFailure("children factory returned structurally invalid output")
        }
    }

    /// Materializes children after atomically validating the complete factory
    /// snapshot. Invalid output leaves the hierarchy unchanged and can be retried.
    /// A read of the native `children` node (R15.1); `children` and `isLeaf`
    /// read it through this call.
    public func tryChildren() -> Result<[TVM], HierarchyError> {
        _tracked("children", materializedChildren())
    }

    /// The cached children, materialized first when there are none. The
    /// factory runs untracked, and a getter is not refused inside an
    /// evaluation frame (R5.7).
    private func materializedChildren() -> Result<[TVM], HierarchyError> {
        if let cached = _children { return .success(cached) }
        if let probe = ReactiveThread.current.probe {
            // R19.1: a development check does not change the tree. It reads
            // the children that a read attaches, and detaches them at its end.
            let result = materializeChildren()
            if case .success(let children) = result {
                probe.onEnd { withExtendedLifetime(children) { self.detachCachedChildren() } }
            }
            return result
        }
        return ReactiveLibrary.run(.mutation) {
            let result = materializeChildren()
            // R4.2 c: children that materialize under an activated node are
            // activated at once.
            if case .success(let materialized) = result {
                _activateAttached(materialized.map { node($0) })
            }
            return result
        }
    }

    /// Runs the children factory and stores its output once it is valid.
    private func materializeChildren() -> Result<[TVM], HierarchyError> {
        if materializingChildren {
            materializationReentered = true
            return .failure(.invalidFactoryOutput)
        }
        materializingChildren = true
        materializationReentered = false
        defer {
            materializingChildren = false
            materializationReentered = false
        }
        let materialized = childrenFactory(selfNode)
        guard !materializationReentered else {
            return .failure(.invalidFactoryOutput)
        }
        // Only the root of this node's tree can be an ancestor of this node and
        // still have no parent (every other ancestor has one). The root link
        // gives that root in O(1), so materializing a deep chain costs O(1) per
        // node (ADR-0247 D2).
        let top = treeRoot()
        var seen = Set<ObjectIdentifier>()
        for child in materialized {
            let identity = ObjectIdentifier(child)
            guard seen.insert(identity).inserted,
                child !== top,
                node(child).parentLink == nil,
                // R11.3: a view-model that has an owner is refused before
                // any parent is set.
                node(child)._ownershipIdentity._memberOwner == nil
            else {
                return .failure(.invalidFactoryOutput)
            }
        }
        for child in materialized {
            node(child).parentLink = selfNode
            node(child)._commitNative(["parent"])
            restampSubtree(child, root: top)
        }
        _children = materialized
        return .success(materialized)
    }

    /// `true` when this node holds a child cache (spec/18 §4.1). It is `false`
    /// before the first read of `children`, after `invalidateChildren()`, and
    /// after a rejected factory hydration. Reading it calls no children factory,
    /// constructs no node and publishes no message.
    public var isChildrenMaterialized: Bool { _children != nil }

    /// `true` when this node has no children. Accessing this materializes
    /// children if not already done. Like `children`, it fails fast (traps)
    /// on structurally invalid factory output (spec/18 §4, ADR-0170); call
    /// `tryChildren()` first to handle that case.
    public var isLeaf: Bool { children.isEmpty }

    /// `true` when this is the first child in its parent's `children`
    /// (always `false` for the root). Uses reference identity (`===`).
    public var isFirst: Bool {
        guard let parent = parent, let first = node(parent).children.first else {
            return false
        }
        return first === selfNode
    }

    /// `true` when this is the last child in its parent's `children`
    /// (always `false` for the root). Uses reference identity (`===`).
    public var isLast: Bool {
        guard let parent = parent, let last = node(parent).children.last else {
            return false
        }
        return last === selfNode
    }

    /// Cached root-first path `[root, …, self]`. Built by walking up the
    /// `parent` chain on first access, then cached. Inside a frame it reads
    /// the `parent` node of each node on the path, also on a cache hit
    /// (R5.2, R15.1).
    public var path: [TVM] {
        let nodes = cachedPath()
        trackParentChain()
        return nodes
    }

    /// Records a read of the `parent` node of this node and of each ancestor
    /// in the running frame: the chain that `depth` and `path` follow, also
    /// when `path` comes from its cache. With the switch off, or outside every
    /// frame, it costs one switch read.
    private func trackParentChain() {
        guard Reactive.nativeTracking, ReactiveTracking.isTracking else { return }
        var current: TVM? = selfNode
        while let vm = current {
            node(vm)._trackNative("parent")
            current = node(vm).parentLink
        }
    }

    private func cachedPath() -> [TVM] {
        if let cached = _pathCache {
            let nodes = cached.compactMap(\.value)
            if nodes.count == cached.count { return nodes }
        }
        let built = buildPath()
        _pathCache = built.map(WeakPathNode.init)
        return built
    }

    // ── Lifecycle override — eager construction ──────────────────────────

    /// When `eagerChildren` is set, override `_onConstruct()` to materialize
    /// the child list and construct each direct child *before* this node's own
    /// `_onConstruct()` returns. Because `ComponentVMBase.construct()` sets
    /// status to `.constructed` only after `_onConstruct()` completes, the
    /// children reach `.constructed` before the parent does. The construction
    /// continues to a deeper level only through children that are eager
    /// themselves. This produces depth-first order (HIER-008, HIER-009). The
    /// children go through the child-transition walk (spec/02 §6.1, ADR-0189),
    /// so a `Disposed` child is skipped and a child already in transition is
    /// joined. The walk is synchronous and throwing (ADR-0053): if a child's
    /// construct fails, the error propagates up and the caller's `construct()`
    /// rolls the parent back to its prior status (LIFE-014). A child hook that
    /// disposes this node stops the walk, so no later sibling starts.
    open override func _onConstruct() throws {
        try super._onConstruct()
        guard eagerChildren else { return }
        // Invalid factory output is a catchable construct failure, not a trap.
        let children: [ComponentVMBase] = try tryChildren().get().map { node($0) }
        try _transitionChildren(children, construct: true)
    }

    // ── Structural mutation ─────────────────────────────────────────────

    /// Appends `child` to this node's children list, wires its parent backpointer,
    /// invalidates path caches in the subtree, and publishes two messages on the hub:
    ///
    /// 1. `TreeStructureChangedMessage(.added, …)` (HIER-011).
    /// 2. `PropertyChangedMessage("parent")` with `sender == child` (HIER-010, HIER-049).
    ///
    /// Returns `.failure(.disposed)` and changes nothing when this node or the
    /// child's current parent is disposed (spec/18 §7.1, HIER-041).
    ///
    /// Inside an evaluation frame it traps (R5.7, R16.7), as `removeChild`,
    /// `attachMany`, `invalidateChildren` and `invalidateSubtree` do;
    /// `reparentChild` throws. A structural call is one write of the native
    /// nodes it commits (R15.2).
    @discardableResult
    public func addChild(_ child: TVM) -> Result<Void, HierarchyError> {
        ReactiveLibrary.trap("addChild(_:)")
        return ReactiveLibrary.run(.mutation) {
            if rejectStructuralReentry() { return .failure(.invalidFactoryOutput) }
            if isDisposedNode { return .failure(.disposed) }
            return attachChild(child, explicitReparent: false)
        }
    }

    /// Removes `child` from this node's children list, clears its parent, invalidates
    /// path caches, and publishes `TreeStructureChangedMessage(.removed, …)` (HIER-011).
    ///
    /// Lazy children are materialized first, as every other flavor does. Invalid
    /// factory output returns `.failure(.invalidFactoryOutput)` and changes nothing,
    /// as `addChild` does (spec/18 §6). A `child` that is not a member is a no-op.
    /// A disposed node returns `.failure(.disposed)`, also for a non-member
    /// (spec/18 §7.1, HIER-041).
    @discardableResult
    public func removeChild(_ child: TVM) -> Result<Void, HierarchyError> {
        ReactiveLibrary.trap("removeChild(_:)")
        return ReactiveLibrary.run(.mutation) { detachChild(child) }
    }

    private func detachChild(_ child: TVM) -> Result<Void, HierarchyError> {
        if rejectStructuralReentry() { return .failure(.invalidFactoryOutput) }
        if isDisposedNode { return .failure(.disposed) }
        let current: [TVM]
        switch materializedChildren() {
        case .success(let children):
            current = children
        case .failure(let error):
            return .failure(error)
        }
        guard let idx = current.firstIndex(where: { $0 === child }) else { return .success(()) }
        _children!.remove(at: idx)
        _commitNative(["children"])
        setHierarchicalParent(of: child, to: nil, notify: false)
        // R9.8: the structure message is a send of this node.
        _libraryPublication {
            hub.send(
                TreeStructureChangedMessage(
                    sender: selfNode,
                    senderName: name,
                    change: .removed,
                    affected: node(child),
                    index: idx
                ))
        }
        // The structure message goes first; the child's Parent message follows,
        // so a change made by a Parent subscriber is published after it (ADR-0284).
        notifyParentChanged(of: child)  // → PropertyChangedMessage
        return .success(())
    }

    /// Moves `child` from its current parent to this node and publishes
    /// `TreeStructureChangedMessage(.reparented, index: -1, …)` (HIER-011).
    ///
    /// - Throws: `HierarchyError.invalidReparent` when `child` is `self` or one of
    ///   `self`'s ancestors — attaching would create a parent cycle (HIER-018).
    ///   `HierarchyError.invalidFactoryOutput` when this node's lazy children
    ///   factory returns invalid output. `HierarchyError.disposed` when this
    ///   node or the child's current parent is disposed (spec/18 §7.1,
    ///   HIER-041). On rejection the tree is completely unchanged and no
    ///   message is published.
    public func reparentChild(_ child: TVM) throws {
        try ReactiveLibrary.refuse("reparentChild(_:)")
        try ReactiveLibrary.run(.mutation) {
            if rejectStructuralReentry() { throw HierarchyError.invalidFactoryOutput }
            if isDisposedNode { throw HierarchyError.disposed }
            try attachChild(child, explicitReparent: true).get()
        }
    }

    private func attachChild(
        _ child: TVM,
        explicitReparent: Bool
    ) -> Result<Void, HierarchyError> {
        // Already our child → no-op (parity with C#/Python/TS): re-appending would
        // reorder the sibling list and emit a spurious `.reparented` message.
        if node(child).parentLink === selfNode { return .success(()) }
        // HIER-041: a disposed parent keeps its child list.
        if let oldParent = node(child).parentLink, node(oldParent).isDisposedNode {
            return .failure(.disposed)
        }
        // HIER-018: child is self or one of self's ancestors → cycle (ADR-0248 R2).
        // R11.3: a child that has an owner is refused the same way, before any
        // change. Like the rest of a structural call, the check is not
        // synchronized; `member(_:)` checks the hierarchical parent under the
        // child's ownership gate.
        if createsCycle(child) || node(child)._ownershipIdentity._memberOwner != nil {
            return .failure(.invalidReparent)
        }

        // Materialize both lists before mutation so a factory failure cannot
        // leave the child detached from its original parent.
        // Report invalid lazy factory output as a failure rather than trapping
        // in the fail-fast `children` accessor (spec/18 §6).
        if _children == nil, case .failure(let error) = materializedChildren() {
            return .failure(error)
        }
        let oldParent = node(child).parentLink
        if let oldParent, node(oldParent)._children == nil,
            case .failure(let error) = node(oldParent).materializedChildren()
        {
            return .failure(error)
        }
        let oldIndex = oldParent.flatMap { parent in
            node(parent)._children?.firstIndex(where: { $0 === child })
        }
        let newIndex = _children!.count
        if let oldParent, let oldIndex {
            node(oldParent)._children!.remove(at: oldIndex)
            node(oldParent)._commitNative(["children"])
        }
        _children!.append(child)
        _commitNative(["children"])
        setHierarchicalParent(of: child, to: selfNode, notify: false)
        // HIER-047: items parked while the child was a structural root join the
        // receiver's structural root. This runs only after the link succeeded.
        if !node(child).parkedAttachItems.isEmpty {
            node(treeRoot()).parkedAttachItems.append(contentsOf: node(child).parkedAttachItems)
            node(child).parkedAttachItems.removeAll()
        }
        let reparented = explicitReparent || oldParent != nil
        // R9.8: the structure message is a send of this node.
        _libraryPublication {
            hub.send(
                TreeStructureChangedMessage(
                    sender: selfNode,
                    senderName: name,
                    change: reparented ? .reparented : .added,
                    affected: node(child),
                    index: reparented ? -1 : newIndex
                ))
        }
        // The structure message goes first; the child's Parent message follows,
        // so a change made by a Parent subscriber is published after it (ADR-0284).
        notifyParentChanged(of: child)  // → PropertyChangedMessage
        // R4.2 c: a child added, reparented or attached by a batch under an
        // activated node is activated.
        _activateAttached([node(child)])
        return .success(())
    }

    /// `true` when attaching `child` under this node would create a parent
    /// cycle (HIER-018, ADR-0248 R2). The cases run in order, and only case (d)
    /// walks ancestors:
    /// (a) `child` is this node;
    /// (b) the stored roots differ, so no cycle is possible;
    /// (c) the roots agree and `child` has no parent, so `child` is that root;
    /// (d) the roots agree and `child` has a parent: a cycle exists only when
    ///     `child` is one of this node's ancestors.
    private func createsCycle(_ child: TVM) -> Bool {
        if child === selfNode { return true }
        let receiverRoot = treeRoot()
        if node(child).parentLink == nil {
            return child === receiverRoot
        }
        if node(child).treeRoot() !== receiverRoot { return false }
        var ancestor = parentLink
        while let current = ancestor {
            if current === child { return true }
            ancestor = node(current).parentLink
        }
        return false
    }

    /// Number of missing-parent items retained on the structural root.
    public var parkedAttachCount: Int {
        node(treeRoot()).parkedAttachItems.count
    }

    /// Attaches an out-of-order, consumer-keyed batch beneath the structural
    /// root. A nil parent key means a direct child of that root. Ordinary
    /// ingestion anomalies are returned as typed rejections. When this node or
    /// the structural root is disposed, every item is an `attachmentFailed`
    /// rejection and nothing changes (spec/18 §7.1, HIER-041).
    public func attachMany<Key: Hashable>(
        _ items: [TVM],
        keyOf: (TVM) throws -> Key,
        parentKeyOf: (TVM) throws -> Key?,
        onMissingParent: MissingParentPolicy = .park
    ) -> BatchAttachResult<TVM> {
        ReactiveLibrary.trap("attachMany(_:keyOf:parentKeyOf:onMissingParent:)")
        return ReactiveLibrary.run(.mutation) {
            attachBatch(
                items, keyOf: keyOf, parentKeyOf: parentKeyOf, onMissingParent: onMissingParent)
        }
    }

    private func attachBatch<Key: Hashable>(
        _ items: [TVM],
        keyOf: (TVM) throws -> Key,
        parentKeyOf: (TVM) throws -> Key?,
        onMissingParent: MissingParentPolicy
    ) -> BatchAttachResult<TVM> {
        if rejectStructuralReentry() {
            return rejectAll(items, detail: "children factory structural reentry")
        }
        let rootNode = treeRoot()
        let root = node(rootNode)
        if isDisposedNode || root.isDisposedNode {
            return rejectAll(items, detail: "disposed")
        }
        var batch = BatchAttach<Key>(
            owner: self,
            root: root,
            rootNode: rootNode,
            items: items,
            onMissingParent: onMissingParent
        )
        if batch.indexExisting(keyOf: keyOf) {
            batch.classify(keyOf: keyOf, parentKeyOf: parentKeyOf)
            batch.resolveParents()
            batch.classifyUnresolved()
        }
        return batch.result
    }

    /// The state of one `attachMany` call. `attachMany` runs the four phase
    /// methods in order, and each phase moves the batch one step on. The phase
    /// bodies are the batch rules of spec/18 §6 (ADR-0088, ADR-0212, ADR-0281).
    private struct BatchAttach<Key: Hashable> {
        let owner: HierarchicalVM<TModel, TVM>
        let root: HierarchicalVM<TModel, TVM>
        let rootNode: TVM
        let items: [TVM]
        let onMissingParent: MissingParentPolicy
        /// The root's parked items, taken before phase 1.
        let parked: [TVM]
        var added: [TVM] = []
        var duplicates: [TVM] = []
        var orphans: [TVM] = []
        var rejections: [BatchAttachRejection<TVM>] = []
        var existing: [Key: TVM] = [:]
        var candidates: [BatchAttachCandidate<TVM, Key>] = []
        var candidateKeys = Set<Key>()
        // Each accepted candidate's own key, by key (HIER-048). The subtree claims
        // stay in candidateKeys only.
        var candidateOwnKeys: [Key: TVM] = [:]
        // The descendant claims of accepted candidates, by key (ADR-0212).
        var descendantClaims: [Key: TVM] = [:]
        var unresolved: [BatchAttachCandidate<TVM, Key>] = []

        init(
            owner: HierarchicalVM<TModel, TVM>,
            root: HierarchicalVM<TModel, TVM>,
            rootNode: TVM,
            items: [TVM],
            onMissingParent: MissingParentPolicy
        ) {
            self.owner = owner
            self.root = root
            self.rootNode = rootNode
            self.items = items
            self.onMissingParent = onMissingParent
            parked = root.parkedAttachItems
            root.parkedAttachItems.removeAll()
        }

        /// The batch result, built from the lists as they stand.
        var result: BatchAttachResult<TVM> {
            BatchAttachResult(
                added: added,
                duplicates: duplicates,
                orphans: orphans,
                rejections: rejections
            )
        }

        private func node(_ vm: TVM) -> HierarchicalVM<TModel, TVM> {
            owner.node(vm)
        }

        /// Phase 1: indexes the keys of the existing tree. A selector failure
        /// keeps the parked items on the root, rejects every item and returns
        /// `false`, so the caller stops.
        mutating func indexExisting(keyOf: (TVM) throws -> Key) -> Bool {
            do {
                for materialized in root.materializedSubtree() {
                    let key = try keyOf(materialized)
                    if existing[key] == nil { existing[key] = materialized }
                }
            } catch {
                root.parkedAttachItems.append(contentsOf: parked)
                // A parked instance and a repeated incoming instance are each
                // rejected once (HIER-029, ADR-0281 rule 2).
                var seen = Set(parked.map { ObjectIdentifier($0) })
                let fresh = items.filter { seen.insert(ObjectIdentifier($0)).inserted }
                rejections.append(
                    contentsOf: (parked + fresh).map {
                        BatchAttachRejection(
                            item: $0,
                            reason: .selectorFailed,
                            detail: String(describing: error)
                        )
                    })
                return false
            }
            return true
        }

        /// Phase 2: classifies each parked and incoming candidate, and claims
        /// the keys of its materialized subtree (ADR-0212).
        mutating func classify(
            keyOf: (TVM) throws -> Key,
            parentKeyOf: (TVM) throws -> Key?
        ) {
            let active = parked.map { ($0, true) } + items.map { ($0, false) }
            var seen = Set<ObjectIdentifier>()
            for (item, wasParked) in active {
                // A later copy of an instance this batch already classified
                // gets no report; the first copy keeps its outcome (HIER-029,
                // ADR-0281).
                guard seen.insert(ObjectIdentifier(item)).inserted else { continue }
                let key: Key
                let parentKey: Key?
                do {
                    key = try keyOf(item)
                    parentKey = try parentKeyOf(item)
                } catch {
                    if wasParked { root.parkedAttachItems.append(item) }
                    rejections.append(
                        BatchAttachRejection(
                            item: item,
                            reason: .selectorFailed,
                            detail: String(describing: error)
                        ))
                    continue
                }

                if existing[key] != nil {
                    duplicates.append(item)
                    rejections.append(
                        BatchAttachRejection(item: item, reason: .duplicateExistingKey))
                    continue
                }
                if let claimHolder = descendantClaims[key], claimHolder === item {
                    // The item is a descendant of an earlier candidate, so it is
                    // attached outside the indexed tree (spec/18 §6, ADR-0212).
                    rejections.append(BatchAttachRejection(item: item, reason: .alreadyAttached))
                    continue
                }
                if let holder = candidateOwnKeys[key], holder === item {
                    // HIER-048: the same instance as the candidate that holds its key is
                    // one entry, so a parked item sent again is neither reported nor attached twice.
                    continue
                }
                if candidateKeys.contains(key) {
                    duplicates.append(item)
                    rejections.append(BatchAttachRejection(item: item, reason: .duplicateBatchKey))
                    continue
                }
                if node(item).parentLink != nil {
                    rejections.append(BatchAttachRejection(item: item, reason: .alreadyAttached))
                    continue
                }
                // The candidate also claims every key of its materialized subtree
                // (spec/18 §6, ADR-0212); the first claim of a key stays
                // authoritative.
                var subtree: [(key: Key, node: TVM)] = []
                var claimed: Set<Key> = [key]
                var subtreeRejection: BatchAttachRejectionReason?
                var subtreeDetail: String?
                for descendant in node(item).materializedSubtree().dropFirst() {
                    let descendantKey: Key
                    do {
                        descendantKey = try keyOf(descendant)
                    } catch {
                        subtreeRejection = .selectorFailed
                        subtreeDetail = String(describing: error)
                        break
                    }
                    if existing[descendantKey] != nil {
                        subtreeRejection = .duplicateExistingKey
                        break
                    }
                    if candidateKeys.contains(descendantKey)
                        || !claimed.insert(descendantKey).inserted
                    {
                        subtreeRejection = .duplicateBatchKey
                        break
                    }
                    subtree.append((key: descendantKey, node: descendant))
                }
                if subtreeRejection == .selectorFailed {
                    if wasParked { root.parkedAttachItems.append(item) }
                    rejections.append(
                        BatchAttachRejection(
                            item: item,
                            reason: .selectorFailed,
                            detail: subtreeDetail
                        ))
                    continue
                }
                if let duplicateReason = subtreeRejection {
                    duplicates.append(item)
                    rejections.append(BatchAttachRejection(item: item, reason: duplicateReason))
                    continue
                }

                candidateKeys.formUnion(claimed)
                candidateOwnKeys[key] = item
                for claim in subtree { descendantClaims[claim.key] = claim.node }
                candidates.append(
                    BatchAttachCandidate(
                        item: item,
                        key: key,
                        parentKey: parentKey,
                        retainIfMissing: wasParked || onMissingParent == .park,
                        subtree: subtree
                    ))
            }
        }

        /// Phase 3: attaches candidates in rounds until no candidate makes
        /// progress. Then drops the parked copies that this batch attached
        /// (ADR-0281).
        mutating func resolveParents() {
            unresolved = candidates
            while !unresolved.isEmpty {
                var next: [BatchAttachCandidate<TVM, Key>] = []
                var progressed = false
                for candidate in unresolved {
                    let parent: TVM?
                    if let parentKey = candidate.parentKey {
                        parent = existing[parentKey]
                    } else {
                        parent = rootNode
                    }
                    guard let parent = parent else {
                        next.append(candidate)
                        continue
                    }

                    // addChild validates before mutating, so a failure leaves the
                    // links unchanged; record it and continue the batch (spec/18 §6).
                    if case .failure = node(parent).addChild(candidate.item) {
                        rejections.append(
                            BatchAttachRejection(
                                item: candidate.item,
                                reason: .attachmentFailed
                            ))
                        progressed = true
                        continue
                    }
                    existing[candidate.key] = candidate.item
                    for claim in candidate.subtree { existing[claim.key] = claim.node }
                    added.append(candidate.item)
                    progressed = true
                }
                unresolved = next
                if !progressed { break }
            }

            // An item this batch attached is in the tree now, so an earlier move of its parked
            // copy onto the root's list is stale and is dropped (ADR-0281).
            root.parkedAttachItems.removeAll { item in added.contains { $0 === item } }
        }

        /// Phase 4: classifies each unresolved candidate as a cycle, an orphan
        /// or a parked item.
        mutating func classifyUnresolved() {
            // A subtree key maps to the candidate that claims it, so a parent key
            // that names the candidate's own descendant is a cycle (ADR-0212).
            var unresolvedByKey: [Key: BatchAttachCandidate<TVM, Key>] = [:]
            for candidate in unresolved {
                unresolvedByKey[candidate.key] = candidate
                for claim in candidate.subtree { unresolvedByKey[claim.key] = candidate }
            }
            for candidate in unresolved {
                let isCycle = owner.batchParentChainCycles(candidate, unresolved: unresolvedByKey)
                let reason: BatchAttachRejectionReason = isCycle ? .cycle : .missingParent
                rejections.append(BatchAttachRejection(item: candidate.item, reason: reason))
                if !isCycle {
                    orphans.append(candidate.item)
                    if candidate.retainIfMissing { root.parkedAttachItems.append(candidate.item) }
                }
            }
        }
    }

    /// Drops this node's materialized child cache. The next `children` access
    /// invokes the children factory again. Invalidating an unmaterialized node
    /// is a no-op. A disposed node returns without a change (spec/18 §7.1,
    /// HIER-041).
    ///
    /// The detached children's `parent` and this node's `children` commit
    /// before the message, although no `parent` message is sent (R15.2).
    public func invalidateChildren() {
        ReactiveLibrary.trap("invalidateChildren()")
        ReactiveLibrary.run(.mutation) { dropChildren() }
    }

    private func dropChildren() {
        if rejectStructuralReentry() { return }
        if isDisposedNode { return }
        guard _children != nil else { return }
        detachCachedChildren()
        _commitNative(["children"])
        // R9.8: the message is a send of this node.
        _libraryPublication {
            hub.send(
                PropertyChangedMessage(
                    sender: selfNode,
                    senderName: name,
                    propertyName: "children"
                ))
        }
    }

    /// Clears the child cache and the parent links that lead to this node.
    private func detachCachedChildren() {
        for child in _children ?? [] {
            let childNode = node(child)
            guard childNode.parentLink === selfNode else { continue }
            childNode.parentLink = nil
            childNode._commitNative(["parent"])
            // A detached child is the root of its own tree (ADR-0247 D1).
            restampSubtree(child, root: child)
        }
        _children = nil
    }

    /// Drops cached children for this node and all materialized descendants.
    /// A disposed node returns without a change. A disposed descendant keeps
    /// its own cache, but its materialized children are still visited
    /// (spec/18 §7.1, HIER-041).
    public func invalidateSubtree() {
        ReactiveLibrary.trap("invalidateSubtree()")
        ReactiveLibrary.run(.mutation) {
            if rejectStructuralReentry() { return }
            if isDisposedNode { return }
            invalidateMaterializedSubtree()
        }
    }

    /// Drops the materialized caches below and at this node, children first.
    /// `invalidateChildren` skips a disposed node, so the walk only skips it.
    ///
    /// An explicit stack replaces the recursion, so the depth of the
    /// materialized subtree is not limited by the call stack (ADR-0247 D3). The
    /// walk visits nodes in the order of the recursive walk, and it reads each
    /// node's cached children when it enters that node, as the recursion did.
    private func invalidateMaterializedSubtree() {
        // Each frame is a node whose cached children are being visited.
        var frames: [(vm: TVM, children: [TVM], next: Int)] = []
        // Enters `vm` as the recursive walk did: a reentrant node is skipped, and
        // a node with no materialized cache has nothing below it to drop.
        func enter(_ vm: TVM) {
            if node(vm).rejectStructuralReentry() { return }
            guard let cached = node(vm)._children else { return }
            frames.append((vm: vm, children: cached, next: 0))
        }
        enter(selfNode)
        while let top = frames.indices.last {
            if frames[top].next < frames[top].children.count {
                let child = frames[top].children[frames[top].next]
                frames[top].next += 1
                enter(child)
            } else {
                // All children are done, so this node's cache is dropped last.
                let finished = frames.removeLast()
                node(finished.vm).dropChildren()
            }
        }
    }

    open override func _onDispose() {
        parkedAttachItems.removeAll()
        super._onDispose()
    }

    // ── Private helpers ─────────────────────────────────────────────────

    /// The root of this node's tree, read from the root link in O(1) (ADR-0247
    /// D1). A nil link means the stored root was released with its tree, so the
    /// parent links are walked up to the topmost live ancestor instead (ADR-0249).
    /// That walk costs O(depth) and runs only for a subtree whose root was
    /// released.
    private func treeRoot() -> TVM {
        if let root = rootLink { return root }
        var current = selfNode
        while let parent = node(current).parentLink { current = parent }
        return current
    }

    /// `true` once this node's status is `.disposed` (spec/18 §7.1).
    private var isDisposedNode: Bool { status == .disposed }

    /// Rejects every batch item as `attachmentFailed` with `detail`.
    private func rejectAll(_ items: [TVM], detail: String) -> BatchAttachResult<TVM> {
        BatchAttachResult(
            added: [],
            duplicates: [],
            orphans: [],
            rejections: items.map {
                BatchAttachRejection(item: $0, reason: .attachmentFailed, detail: detail)
            }
        )
    }

    private func rejectStructuralReentry() -> Bool {
        guard materializingChildren else { return false }
        materializationReentered = true
        return true
    }

    /// The node first, then its materialized descendants in pre-order: each
    /// node before its children, in child order (spec/18 §4.1). The read calls
    /// no children factory, constructs no node and publishes no message. It
    /// returns a new array on each call, and a disposed node answers it.
    public func materializedSubtree() -> [TVM] {
        var result: [TVM] = []
        var stack: [TVM] = [selfNode]
        while let current = stack.popLast() {
            result.append(current)
            if let cached = node(current)._children {
                stack.append(contentsOf: cached.reversed())
            }
        }
        return result
    }

    private func batchParentChainCycles<Key: Hashable>(
        _ candidate: BatchAttachCandidate<TVM, Key>,
        unresolved: [Key: BatchAttachCandidate<TVM, Key>]
    ) -> Bool {
        var seen = Set<Key>()
        var current: BatchAttachCandidate<TVM, Key>? = candidate
        while let value = current {
            if !seen.insert(value.key).inserted { return true }
            guard let parentKey = value.parentKey else { return false }
            current = unresolved[parentKey]
        }
        return false
    }

    /// Walks up the `parent` chain from this node, then reverses so the root
    /// comes first.
    private func buildPath() -> [TVM] {
        var chain: [TVM] = []
        var current: TVM? = selfNode
        while let vm = current {
            chain.append(vm)
            current = node(vm).parentLink
        }
        chain.reverse()
        return chain
    }

    /// Sets `child`'s parent backpointer to `newParent` and invalidates path caches
    /// for the child's subtree. No-op when the parent is unchanged. With `notify`
    /// true it also publishes `PropertyChangedMessage("parent")` through
    /// `notifyParentChanged(of:)`. A structural call passes `false` and notifies
    /// after its own `TreeStructureChangedMessage` (ADR-0284).
    private func setHierarchicalParent(of child: TVM, to newParent: TVM?, notify: Bool = true) {
        let childNode = node(child)
        // Skip when parent is already newParent (compare by reference identity).
        let alreadySame: Bool = {
            switch (childNode.parentLink, newParent) {
            case (.none, .none): return true
            case (.some(let a), .some(let b)): return a === b
            default: return false
            }
        }()
        if alreadySame { return }

        childNode.parentLink = newParent
        childNode._commitNative(["parent"])
        // The moved subtree takes the root of its new parent, or stands alone
        // as a root when it is detached (ADR-0247 D1).
        restampSubtree(child, root: newParent.map { node($0).treeRoot() } ?? child)
        if notify { notifyParentChanged(of: child) }
    }

    /// Publishes `PropertyChangedMessage("parent")` with `sender == child` on the
    /// child's hub: a send of the child (R9.8).
    private func notifyParentChanged(of child: TVM) {
        let childNode = node(child)
        childNode._libraryPublication {
            childNode.hub.send(
                PropertyChangedMessage(
                    sender: child,
                    senderName: childNode.name,
                    propertyName: "parent"
                ))
        }
    }

    /// Stamps `vm` and every materialized descendant with `root` and clears
    /// their path caches (ADR-0247 D1). One explicit stack visits the subtree,
    /// so neither its depth nor the call stack limits the walk.
    private func restampSubtree(_ vm: TVM, root: TVM) {
        var pending: [TVM] = [vm]
        while let current = pending.popLast() {
            let currentNode = node(current)
            currentNode.rootLink = root
            currentNode._pathCache = nil
            if let kids = currentNode._children { pending.append(contentsOf: kids) }
        }
    }
}

// MARK: - Activation cascade (R4.1 step 2, R4.2 d)

extension HierarchicalVM: ReactiveMaterializedChildren {
    /// The materialized children; a lazy node lists none, so the activation
    /// cascade materializes nothing.
    var reactiveMaterializedChildren: [ComponentVMBase] {
        _children?.map { node($0) } ?? []
    }
}

// MARK: - Owner links (R11.3)

/// A view-model that can have a hierarchical parent. `HierarchicalVM` is
/// generic, so the member refusal and the owner-cycle walk of
/// `ComponentVMBase` read the parent through this protocol (R11.3).
protocol _HierarchicalNode: AnyObject {
    /// The hierarchical parent, read untracked; `nil` for a root.
    var _hierarchicalParentNode: ComponentVMBase? { get }
}

extension HierarchicalVM: _HierarchicalNode {
    var _hierarchicalParentNode: ComponentVMBase? { parentLink.map { node($0) } }
}

/// A weak reference to one node of a cached hierarchical path.
struct WeakPathNode<Node: AnyObject> {
    weak var value: Node?

    init(_ value: Node) {
        self.value = value
    }
}
