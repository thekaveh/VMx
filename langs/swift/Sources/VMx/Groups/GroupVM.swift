//
// GroupVM<Child> — homogeneous peer-child container (no selection slot).
//
// See spec/07-group-vm.md. Coverage: add / remove / iteration / cascading
// lifecycle / batch updates (`batchUpdate()`, GRP-006).
//
import Combine
import Foundation

public struct GroupVMOptions<Child: ComponentVMBase> {
    public var name: String?
    public var hint: String
    public var hub: MessageHubProtocol?
    public var dispatcher: Dispatcher?
    public var children: (() -> [Child])?
    public var onConstruct: (() throws -> Void)?
    public var onDestruct: (() throws -> Void)?
    public var autoConstructOnAdd: Bool
    /// The order in which the group destructs and disposes its children
    /// (default `.insertion`, ADR-0161).
    public var destructOrder: ChildOrder

    public init(
        name: String? = nil,
        hint: String = "",
        hub: MessageHubProtocol? = nil,
        dispatcher: Dispatcher? = nil,
        children: (() -> [Child])? = nil,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        autoConstructOnAdd: Bool = false,
        destructOrder: ChildOrder = .insertion
    ) {
        self.name = name
        self.hint = hint
        self.hub = hub
        self.dispatcher = dispatcher
        self.children = children
        self.onConstruct = onConstruct
        self.onDestruct = onDestruct
        self.autoConstructOnAdd = autoConstructOnAdd
        self.destructOrder = destructOrder
    }
}

/// Internal parent adaptor — `GroupVM` has no "current child" concept,
/// so `selectChild`/`deselectChild` are deliberate no-ops (spec/07 —
/// children are peers; there is no slot to select into).
private final class GroupParent<Child: ComponentVMBase>: ParentVM, TransactionalOwnershipParentVM {
    weak var group: GroupVM<Child>?

    init(group: GroupVM<Child>) {
        self.group = group
    }

    var supportsChildSelection: Bool { false }
    var currentChild: ComponentVMBase? { nil }
    func selectChild(_ vm: ComponentVMBase) {
        // no-op
    }
    func deselectChild(_ vm: ComponentVMBase) {
        // no-op
    }

    var ownershipOwner: ComponentVMBase { group! }
    var ownershipOwnerParent: OwnershipParentVM? { group?._transferOwnershipParent }
    func containsIdentity(_ vm: ComponentVMBase) -> Bool {
        group?.containsIdentity(vm) ?? false
    }
    func detachForTransfer(_ vm: ComponentVMBase) throws -> ParentTransfer {
        guard let group else { throw ContainerOwnershipError.inconsistentParent }
        return try group.detachForTransfer(vm)
    }
    func detachForTransfer(
        _ vm: ComponentVMBase,
        transaction: ContainerOwnershipTransaction
    ) throws -> ParentTransfer {
        guard let group else { throw ContainerOwnershipError.inconsistentParent }
        return try group.detachForTransfer(vm, transaction: transaction)
    }
}

open class GroupVM<Child: ComponentVMBase>:
    ComponentVMBase, _Batchable, VMCollection, ObservableMembershipSource
{
    /// Each change commits the native membership node `count`, which `count`,
    /// `at(_:)`, `snapshot()` and iteration read, where it is made (R15.1,
    /// R15.2): under `membershipGate`, inside the library mutation.
    private var children: [Child] = [] {
        didSet { _commitNative(["count"]) }
    }
    /// The membership unit: the transaction, the deferred batch `Reset`, the
    /// member identity index (#2503) and the attach bodies (ContainerSupport.swift).
    private let membership = MembershipTransaction<Child>(
        disposalRefusal: ContainerDisposalAdmissionError()
    )
    private var membershipGate: NSRecursiveLock { membership.gate }
    private let childrenFactory: (() -> [Child])?
    private var populated = false
    /// Collects the children population started constructing (see `_onConstruct`).
    private var populationJoined: [ComponentVMBase]?
    /// Set once in `init`, before the group is shared, so threads never race
    /// to create it (a `lazy var` could create two, #1546).
    private var groupParent: GroupParent<Child>!
    private let _autoConstructOnAdd: Bool
    /// The order of the destruct walk and the dispose cascade (ADR-0161).
    let destructOrder: ChildOrder
    private var disposeRequested = false
    private var disposeDeferred = false
    /// Start records of the auto-construct adds the construct walk can pull
    /// as late children (spec/06 §5.1).
    private let lateStarts = LateChildStarts()

    // ── Batch-update state ──────────────────────────────────────────────

    private let batch = ContainerBatch()

    // ── CollectionChanged publisher ─────────────────────────────────────

    private let collectionChangedSubject = PassthroughSubject<CollectionChangedEvent, Never>()

    /// Emits a `CollectionChangedEvent` after each `add` or `remove` mutation.
    /// During a batch, granular events are suppressed; `dispose()` on the
    /// returned `BatchUpdateHandle` emits a single `.reset` (if dirty).
    ///
    /// Each event is followed by one `CollectionChangedMessage<ComponentVMBase>`
    /// sent by this group on `hub` (spec/01 §1.4, ADR-0142).
    public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never> {
        collectionChangedSubject.eraseToAnyPublisher()
    }

    /// Begin a batch update. Per-mutation `CollectionChanged` events are
    /// suppressed until `dispose()` is called on the returned handle, at which
    /// point a single `.reset` event is emitted (only if a mutation occurred).
    /// Nested `batchUpdate()` calls are supported via a reference counter; the
    /// reset fires only when the outermost batch ends.
    public func batchUpdate() -> BatchUpdateHandle {
        batch.enter()
        return BatchUpdateHandle(owner: self)
    }

    /// Called by `BatchUpdateHandle.dispose()` — do not call directly.
    func _exitBatch() {
        // R15.2: the commits of the batch's mutations settle once, after its
        // `.reset`.
        ReactiveLibrary.run(.mutation) {
            batch.exit(deliver: { membership.deliverBatchReset($0, hooks: membershipHooks) })
        }
    }

    /// The scope of a membership mutation: one write, or, inside an open
    /// batch, part of the batch's one write (R15.2).
    private var membershipMutation: ReactiveLibrary.Kind {
        Reactive.nativeTracking && batch.isOpen ? .batchedMutation : .mutation
    }

    public init(
        name: String,
        hint: String = "",
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        childrenFactory: (() -> [Child])? = nil,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        autoConstructOnAdd: Bool = false,
        destructOrder: ChildOrder = .insertion
    ) {
        self.childrenFactory = childrenFactory
        self._autoConstructOnAdd = autoConstructOnAdd
        self.destructOrder = destructOrder
        super.init(
            name: name, hint: hint,
            hub: hub, dispatcher: dispatcher,
            onConstruct: onConstruct, onDestruct: onDestruct
        )
        groupParent = GroupParent(group: self)
    }

    open override var type: ViewModelType { .group }

    // `count`, `at(_:)`, `snapshot()` and iteration read the native
    // membership node `count` (R15.1).

    public var count: Int { _tracked("count", membershipGate.withLock { children.count }) }

    public func at(_ index: Int) -> Child {
        _tracked("count", membershipGate.withLock { children[index] })
    }

    /// `at(_:)` that returns `nil` outside the bounds: the reconcile helper
    /// reads it while another thread can change the children.
    func _childIfPresent(at index: Int) -> Child? {
        membershipGate.withLock { children.indices.contains(index) ? children[index] : nil }
    }

    public func makeIterator() -> AnyIterator<Child> {
        var iterator = snapshot().makeIterator()
        return AnyIterator { iterator.next() }
    }

    public func snapshot() -> [Child] { _tracked("count", membershipGate.withLock { children }) }

    public func subscribeMembership(_ callback: @escaping () -> Void) -> AnyCancellable {
        collectionChanged.sink { _ in callback() }
    }

    fileprivate func containsIdentity(_ vm: ComponentVMBase) -> Bool {
        membershipGate.withLock { membership.containsMemberLocked(identityOf: vm) }
    }

    fileprivate func detachForTransfer(_ vm: ComponentVMBase) throws -> ParentTransfer {
        try detachForTransfer(vm, transaction: ContainerOwnershipTransaction())
    }

    fileprivate func detachForTransfer(
        _ vm: ComponentVMBase,
        transaction: ContainerOwnershipTransaction
    ) throws -> ParentTransfer {
        try joinMembershipTransaction(transaction)
        let detached: (Int, Child)
        do {
            detached = try membershipGate.withLock {
                let identity = vm._ownershipIdentity
                guard
                    let index = children.firstIndex(where: {
                        $0._ownershipIdentity === identity
                    })
                else {
                    throw ContainerOwnershipError.inconsistentParent
                }
                let removed = children.remove(at: index)
                membership.indexRemove(removed)
                return (index, removed)
            }
        } catch {
            endMembershipTransaction()
            throw error
        }
        let (index, child) = detached
        return ParentTransfer(
            commit: {
                defer { self.endMembershipTransaction() }
                child._unlinkParent(ifOwnedBy: self.groupParent)
                self.emit(.removed(child, at: index))
            },
            rollback: {
                defer { self.endMembershipTransaction() }
                self.membershipGate.withLock {
                    guard !self.disposeRequested else {
                        child._unlinkParent()
                        return
                    }
                    self.children.insert(child, at: Swift.min(index, self.children.count))
                    self.membership.indexAdd(child)
                    child._linkParent(self.groupParent)
                }
            }
        )
    }

    public func add(_ child: Child) {
        if case .failure(let error) = addResult(child) {
            assertionFailure("GroupVM.add failed — \(error)")
        }
    }

    // When autoConstructOnAdd is set and the group is already Constructed,
    // the child is constructed BEFORE the Added event (GRP-005). `add` is
    // non-throwing per the public API contract; failures surface through
    // assertionFailure in debug/test builds. Divergence from TS (which throws
    // on failure) is recorded in ADR-0060. Inside an evaluation frame it traps
    // (R5.7, R16.7), as every membership mutation that cannot throw does;
    // `move` throws. A mutation is one write of the native nodes it commits
    // (R15.2).
    @discardableResult
    public func addResult(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        ReactiveLibrary.trap("addResult(_:)")
        // R4.2 c: after the membership transaction, an attached child of an
        // activated group is activated.
        return ReactiveLibrary.run(membershipMutation) {
            _activateAttached([child], after: addAttached(child))
        }
    }

    private func addAttached(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        membership.attachChild(
            child,
            parent: groupParent,
            container: self,
            starts: lateStarts,
            autoConstructOnAdd: _autoConstructOnAdd,
            hooks: membershipHooks,
            indexCheck: { nil },
            placeLocked: {
                children.append(child)
                membership.indexAdd(child)
                child._linkParent(groupParent)
                return children.count - 1
            },
            undoLocked: { removeAttachedLocked($0) },
            publish: { appendedIndex in
                // Emit AFTER the child is appended, parent is wired, and (if
                // autoConstructOnAdd) the child has been constructed. The
                // membership transaction refuses nested structural calls from
                // the append to here (#1915), so the child is still last and the
                // search from the end costs O(1) (#2743).
                let index = membershipGate.withLock {
                    children.lastIndex(where: { $0 === child }) ?? appendedIndex
                }
                emit(.added(child, at: index))
            }
        )
    }

    public func insert(_ child: Child, at index: Int) {
        _ = insertResult(child, at: index)
    }

    @discardableResult
    public func insertResult(
        _ child: Child,
        at index: Int
    ) -> Result<Void, ContainerOwnershipError> {
        ReactiveLibrary.trap("insertResult(_:at:)")
        return ReactiveLibrary.run(membershipMutation) {
            _activateAttached([child], after: insertAttached(child, at: index))
        }
    }

    private func insertAttached(
        _ child: Child,
        at index: Int
    ) -> Result<Void, ContainerOwnershipError> {
        membership.attachChild(
            child,
            parent: groupParent,
            container: self,
            starts: lateStarts,
            autoConstructOnAdd: _autoConstructOnAdd,
            hooks: membershipHooks,
            indexCheck: {
                let childCount = membershipGate.withLock { children.count }
                guard index >= 0 && index <= childCount else {
                    return VMCollectionIndexError(index: index, count: childCount)
                }
                return nil
            },
            placeLocked: {
                children.insert(child, at: index)
                membership.indexAdd(child)
                child._linkParent(groupParent)
                return index
            },
            undoLocked: { removeAttachedLocked($0) },
            publish: { placed in
                emit(.added(child, at: placed))
            }
        )
    }

    public func remove(_ child: Child) -> Bool {
        ReactiveLibrary.trap("remove(_:)")
        return ReactiveLibrary.run(membershipMutation) { removeMember(child) }
    }

    private func removeMember(_ child: Child) -> Bool {
        // An open transaction on any thread (ADR-0187) or a disposed group
        // leaves the group unchanged.
        guard (try? beginMembershipTransaction()) != nil else { return false }
        defer { endMembershipTransaction() }
        let removed: (Child, Int)? = membershipGate.withLock {
            guard let index = children.firstIndex(where: { $0 === child }) else { return nil }
            let item = children.remove(at: index)
            membership.indexRemove(item)
            item._unlinkParent(ifOwnedBy: groupParent)
            return (item, index)
        }
        guard let (item, index) = removed else { return false }
        // Emit AFTER the child has been removed and parent cleared.
        emit(.removed(item, at: index))
        return true
    }

    /// Removes the child at `index`. An index outside `[0, count)` or a
    /// refused membership transaction changes nothing; `removeAtResult(_:)`
    /// reports it (ADR-0217).
    public func removeAt(_ index: Int) {
        _ = removeAtResult(index)
    }

    /// Catchable form of `removeAt(_:)` (ADR-0217), in the `Result` pattern
    /// of `insertResult` and `replaceResult` (ADR-0107). An index outside
    /// `[0, count)` returns `.attachmentFailed(VMCollectionIndexError)`,
    /// changes nothing and emits nothing.
    @discardableResult
    public func removeAtResult(_ index: Int) -> Result<Void, ContainerOwnershipError> {
        ReactiveLibrary.trap("removeAtResult(_:)")
        return ReactiveLibrary.run(membershipMutation) { removeMember(at: index) }
    }

    private func removeMember(at index: Int) -> Result<Void, ContainerOwnershipError> {
        do { _ = try beginMembershipTransaction() } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        defer { endMembershipTransaction() }
        let childCount = membershipGate.withLock { children.count }
        guard index >= 0 && index < childCount else {
            return .failure(
                .attachmentFailed(VMCollectionIndexError(index: index, count: childCount)))
        }
        let child: Child = membershipGate.withLock {
            let removed = children.remove(at: index)
            membership.indexRemove(removed)
            removed._unlinkParent(ifOwnedBy: groupParent)
            return removed
        }
        emit(.removed(child, at: index))
        return .success(())
    }

    public func replace(at index: Int, with child: Child) {
        _ = replaceResult(at: index, with: child)
    }

    @discardableResult
    public func replaceResult(
        at index: Int,
        with child: Child
    ) -> Result<Void, ContainerOwnershipError> {
        ReactiveLibrary.trap("replaceResult(at:with:)")
        return ReactiveLibrary.run(membershipMutation) {
            _activateAttached([child], after: replaceAttached(at: index, with: child))
        }
    }

    private func replaceAttached(
        at index: Int,
        with child: Child
    ) -> Result<Void, ContainerOwnershipError> {
        // The child that the replacement takes out of `index`. `placeLocked` sets
        // it under the gate; the undo and the publication read it.
        var replaced: Child?
        return membership.attachChild(
            child,
            parent: groupParent,
            container: self,
            starts: lateStarts,
            autoConstructOnAdd: _autoConstructOnAdd,
            hooks: membershipHooks,
            indexCheck: {
                let childCount = membershipGate.withLock { children.count }
                guard index >= 0 && index < childCount else {
                    return VMCollectionIndexError(index: index, count: childCount)
                }
                return nil
            },
            placeLocked: {
                let old = children[index]
                replaced = old
                children[index] = child
                membership.indexRemove(old)
                membership.indexAdd(child)
                old._unlinkParent()
                child._linkParent(groupParent)
                return index
            },
            undoLocked: { member in
                if let attached = children.firstIndex(where: { $0 === member }), let old = replaced
                {
                    membership.indexRemove(children[attached])
                    children[attached] = old
                    membership.indexAdd(old)
                    old._linkParent(groupParent)
                }
            },
            publish: { placed in
                if let old = replaced {
                    emit(.removed(old, at: placed))
                }
                emit(.added(child, at: placed))
            }
        )
    }

    public func clear() {
        ReactiveLibrary.trap("clear()")
        ReactiveLibrary.run(membershipMutation) { clearMembers() }
    }

    private func clearMembers() {
        guard (try? beginMembershipTransaction()) != nil else { return }
        defer { endMembershipTransaction() }
        let removedAny: Bool = membershipGate.withLock {
            let removedAny = !children.isEmpty
            for child in children {
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            children.removeAll()
            membership.indexClear()
            return removedAny
        }
        guard removedAny else { return }
        emit(.reset())
    }

    public func move(from fromIndex: Int, to toIndex: Int) throws {
        try ReactiveLibrary.refuse("move(from:to:)")
        try ReactiveLibrary.run(membershipMutation) { try moveMember(from: fromIndex, to: toIndex) }
    }

    private func moveMember(from fromIndex: Int, to toIndex: Int) throws {
        // Opens the membership transaction before the first change and ends it
        // after the publication (ADR-0264). A group whose disposal is requested
        // or deferred, or a transaction open on any thread, refuses the move before
        // it changes.
        _ = try beginMembershipTransaction()
        defer { endMembershipTransaction() }
        let child: Child? = try membershipGate.withLock {
            try validateMoveIndex(fromIndex)
            try validateMoveIndex(toIndex)
            guard fromIndex != toIndex else { return nil }
            // A move keeps the member set, so the member index does not change.
            let item = children.remove(at: fromIndex)
            children.insert(item, at: toIndex)
            return item
        }
        guard let child else { return }
        emit(.moved(child, from: fromIndex, to: toIndex))
    }

    private func validateMoveIndex(_ index: Int) throws {
        guard index >= 0 && index < children.count else {
            throw VMCollectionIndexError(index: index, count: children.count)
        }
    }

    private func emit(_ event: CollectionChangedEvent) {
        batch.emit(event, deliver: deliverCollectionChanged)
    }

    /// Delivers `event` locally, then publishes it on `hub` (see
    /// `ContainerSupport.deliverCollectionChanged`). A disposed group
    /// publishes nothing.
    private func deliverCollectionChanged(_ event: CollectionChangedEvent) {
        ContainerSupport.deliverCollectionChanged(
            event,
            from: self,
            subject: collectionChangedSubject,
            gate: membershipGate,
            disposalPending: { self.disposeRequested || self.disposeDeferred }
        )
    }

    /// Supplies the construct walk with each late child whose add starts it
    /// (see `ContainerSupport.lateChildSource`).
    private func lateChildSource(
        after snapshot: [Child],
        scope: LateChildStarts.Scope?
    ) -> LateChildSource? {
        ContainerSupport.lateChildSource(
            for: self,
            after: snapshot,
            scope: scope,
            autoConstructOnAdd: _autoConstructOnAdd,
            starts: lateStarts,
            gate: membershipGate,
            children: { $0.children }
        )
    }

    /// Call under `membershipGate`, in the section that attaches `child`
    /// (see `ContainerSupport.registerLateStartLocked`).
    private func registerLateStartLocked(_ child: Child) -> LateChildStarts.Record? {
        ContainerSupport.registerLateStartLocked(
            child, in: self, autoConstructOnAdd: _autoConstructOnAdd, starts: lateStarts
        )
    }

    /// Auto-construct-on-add of a child an add attached; returns the child's
    /// construct error (see `ContainerSupport.autoConstructAttached`).
    private func autoConstructAttached(
        _ child: Child,
        record: LateChildStarts.Record?
    ) -> Error? {
        ContainerSupport.autoConstructAttached(
            child,
            in: self,
            record: record,
            autoConstructOnAdd: _autoConstructOnAdd,
            starts: lateStarts
        )
    }

    /// Marks an add's start attempt done after its membership transaction
    /// ended (see `ContainerSupport.finishLateStart`).
    private func finishLateStart(_ child: Child, _ record: LateChildStarts.Record?) {
        ContainerSupport.finishLateStart(child, record, in: self, starts: lateStarts)
    }

    #if DEBUG
        /// Test-only seam: runs at each `LateChildStage` of this container's
        /// late-child start records. Production code never sets it.
        var lateChildProbeForTesting: ((ComponentVMBase, LateChildStage) -> Void)? {
            get { lateStarts.probeForTesting }
            set { lateStarts.probeForTesting = newValue }
        }

        /// Test-only: the start records the current construct walk holds.
        var lateStartRecordCountForTesting: Int { lateStarts.recordCountForTesting }
    #endif

    open override func _onConstruct() throws {
        try super._onConstruct()
        // A foreign `dispose()` superseded the hook: population and the walk
        // are post-hook container actions, so neither runs, and `construct()`
        // returns without an error (spec/02 §2.4, ADR-0218 rule 5).
        if _isDisposalRequested() { return }
        // Children whose construct population started are joined, not restarted.
        var joined: [ComponentVMBase] = []
        if !populated, let factory = childrenFactory {
            populationJoined = []
            defer {
                joined = populationJoined ?? []
                populationJoined = nil
            }
            try attachPopulation(factory()).get()
            populated = true
        }
        // A peer's throwing `construct()` (ADR-0053) propagates up the cascade.
        // Snapshot first so the lifecycle iteration is stable; membership
        // mutations from population hooks are rejected until commit/rollback.
        // A background peer defers Constructed until every peer is (spec/02 §6).
        // Begin this walk's start-record scope with the snapshot, so an add
        // attached after the snapshot registers its record in this walk.
        let (snapshot, scope) = membershipGate.withLock {
            (children, _autoConstructOnAdd ? lateStarts.beginWalkLocked() : nil)
        }
        try _transitionContainerChildren(
            snapshot,
            construct: true,
            joined: joined,
            lateChild: lateChildSource(after: snapshot, scope: scope),
            membership: ChildMembership { [weak self] child in self?.isMember(child) ?? false }
        )
    }

    /// Whether `child` is in `children` now; the construct walk counts
    /// members only (spec/06 §5.1, ADR-0186).
    private func isMember(_ child: ComponentVMBase) -> Bool {
        membershipGate.withLock { membership.memberLocked(identicalTo: child) != nil }
    }

    /// The undo of an add or an insert: removes `child` from the children, if it
    /// is still attached. Call under `membershipGate`.
    private func removeAttachedLocked(_ child: Child) {
        if let attached = children.firstIndex(where: { $0 === child }) {
            membership.indexRemove(children.remove(at: attached))
        }
    }

    private func attachPopulation(
        _ candidates: [Child]
    ) -> Result<Void, ContainerOwnershipError> {
        // R15.2: a population is one write.
        ReactiveLibrary.run(membershipMutation) { attachPopulationNow(candidates) }
    }

    private func attachPopulationNow(
        _ candidates: [Child]
    ) -> Result<Void, ContainerOwnershipError> {
        let attachment = membership.attachPopulation(
            candidates,
            parent: groupParent,
            hooks: membershipHooks,
            startCount: { children.count },
            placeLocked: { placed in
                for child in placed {
                    children.append(child)
                    membership.indexAdd(child)
                    child._linkParent(groupParent)
                }
            },
            undoLocked: { removeAttachedLocked($0) },
            constructChild: { child in
                if _autoConstructOnAdd && isConstructed { try child.construct() }
                if status == .constructing && child.status != .constructed {
                    try child.construct()
                    // A child population left pending is joined, never restarted.
                    if child.status != .constructed && child.status != .disposed {
                        populationJoined?.append(child)
                    }
                }
            },
            publish: { start in
                // The candidates were appended in order from `start`, so each is
                // normally at `start + offset`; the scan is the fallback (#2743).
                for (offset, child) in candidates.enumerated() {
                    let found: Int? = membershipGate.withLock {
                        let expected = start + offset
                        if expected < children.count && children[expected] === child {
                            return expected
                        }
                        return children.firstIndex(where: { $0 === child })
                    }
                    if let index = found, index >= start {
                        emit(.added(child, at: index))
                    }
                }
            }
        )
        // R4.2 c: a population that committed is activated with the group.
        return _activateAttached(candidates, after: attachment.result)
    }

    open override func _onDestruct() throws {
        // `destructOrder` orders the walk and its waits (ADR-0161).
        let snapshot = destructOrder.arrange(snapshot())
        try _transitionContainerChildren(snapshot, construct: false) {
            try super._onDestruct()
        }
    }

    /// Completes `collectionChanged` once the container is disposed, as the
    /// other flavors do, so derived views and sinks observe termination.
    open override func _onDispose() {
        super._onDispose()
        collectionChangedSubject.send(completion: .finished)
    }

    open override func dispose() {
        // R13.3 steps 1 and 2: the disposal starts at this call, also when a
        // membership transaction defers the rest, and the reactions that started
        // are torn down here, while the children are still alive. No membership
        // lock is held, because the cleanups are user code.
        if _startReactiveDisposal() { _tearDownReactions() }
        let caller = ThreadWaitGraph.currentThread
        while true {
            var waitForTransaction: DispatchGroup?
            var snapshot: [Child]?
            let shouldReturn: Bool = membershipGate.withLock {
                if disposeRequested { return true }
                if membership.isActive {
                    if membership.owner == caller {
                        disposeDeferred = true
                        return true
                    }
                    if let owner = membership.owner,
                        let completion = membership.completion
                    {
                        // The owner already waits on this thread (#703): record
                        // the terminal intent; `endMembershipTransaction` disposes.
                        guard membership.registerMembershipWaitLocked(owner: owner) else {
                            disposeDeferred = true
                            return true
                        }
                        waitForTransaction = completion
                    }
                    return false
                }
                // Admit the disposal. A deferral stays set until here, so no
                // foreign structural operation slips in during the handoff
                // from `endMembershipTransaction` (#1153).
                disposeRequested = true
                disposeDeferred = false
                snapshot = children
                return false
            }
            if shouldReturn { return }
            if let waitForTransaction {
                awaitMembershipTransaction(waitForTransaction)
                continue
            }
            guard let snapshot else { return }
            // LIFE-013 at the base's admitted-hook boundary (LIFE-015): the
            // children are disposed in `destructOrder`, and a foreign disposal
            // disposes none while this container's hook runs. No lock is held.
            _disposeWithChildren(destructOrder.arrange(snapshot))
            return
        }
    }

    public static func builder() -> GroupVMBuilder<Child> {
        GroupVMBuilder<Child>()
    }

    public static func create(_ options: GroupVMOptions<Child>) throws -> GroupVM<Child> {
        var b = GroupVM<Child>.builder()
            .hint(options.hint)
            .autoConstructOnAdd(options.autoConstructOnAdd)
            .destructOrder(options.destructOrder)
        if let name = options.name { b = b.name(name) }
        if let hub = options.hub { b = b._optionHub(hub) }
        if let dispatcher = options.dispatcher { b = b._optionDispatcher(dispatcher) }
        if let children = options.children { b = b.children(children) }
        if let onConstruct = options.onConstruct { b = b.onConstruct(onConstruct) }
        if let onDestruct = options.onDestruct { b = b.onDestruct(onDestruct) }
        return try b.build()
    }

    /// The group's container state for the membership unit: the disposal
    /// checks and the collection-change delivery. A group has no `Current`
    /// publication, so its deferred disposal runs as soon as the transaction ends.
    private var membershipHooks: MembershipHooks {
        MembershipHooks(
            disposalPending: { self.disposeRequested || self.disposeDeferred },
            deferredDisposalRuns: { self.disposeDeferred },
            publish: { self.deliverCollectionChanged($0) },
            dispose: { self.dispose() }
        )
    }

    private func beginMembershipTransaction() throws -> ContainerOwnershipTransaction {
        try membership.openTransaction(hooks: membershipHooks)
    }

    private func joinMembershipTransaction(
        _ transaction: ContainerOwnershipTransaction
    ) throws {
        try membership.joinTransaction(transaction, hooks: membershipHooks)
    }

    private func endMembershipTransaction() {
        membership.endTransaction(hooks: membershipHooks)
    }
}
