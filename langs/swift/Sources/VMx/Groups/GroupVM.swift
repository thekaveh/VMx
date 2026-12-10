//
// GroupVM<Child> — homogeneous peer-child container (no selection slot).
//
// See spec/07-group-vm.md. Coverage: add / remove / iteration / cascading
// lifecycle / batch updates (`batchUpdate()`, GRP-006).
//
import Foundation
import Combine

private struct GroupDisposalAdmissionError: Error {}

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
    func selectChild(_ vm: ComponentVMBase) { /* no-op */ }
    func deselectChild(_ vm: ComponentVMBase) { /* no-op */ }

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
    ComponentVMBase, _Batchable, VMCollection, ObservableMembershipSource {
    private var children: [Child] = []
    /// Identity index of `children`: each member's ownership identity maps to
    /// that member. It changes under `membershipGate` with `children` (see
    /// `indexAdd`, `indexRemove`, `indexClear`), so a membership check is a
    /// key lookup (#2503). The values also keep the members alive.
    private var memberIndex: [ObjectIdentifier: Child] = [:]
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
    private var membershipTransactionActive = false
    private var membershipTransactionToken: ContainerOwnershipTransaction?
    private var membershipTransactionDepth = 0
    private var membershipTransactionOwner: UInt64?
    private var membershipTransactionCompletion: DispatchGroup?
    /// Membership wait edges on this container; guarded by `membershipGate`.
    private var membershipWaits = 0
    /// A batch `Reset` that completed while a membership transaction was open.
    /// It is published when that transaction ends (ADR-0266); guarded by
    /// `membershipGate`.
    private var batchResetDeferred = false
    private let membershipGate = NSRecursiveLock()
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
        batch.exit(deliver: deliverBatchReset)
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

    public var count: Int { membershipGate.withLock { children.count } }

    public func at(_ index: Int) -> Child { membershipGate.withLock { children[index] } }

    public func makeIterator() -> AnyIterator<Child> {
        var iterator = snapshot().makeIterator()
        return AnyIterator { iterator.next() }
    }

    public func snapshot() -> [Child] { membershipGate.withLock { children } }

    public func subscribeMembership(_ callback: @escaping () -> Void) -> AnyCancellable {
        collectionChanged.sink { _ in callback() }
    }

    fileprivate func containsIdentity(_ vm: ComponentVMBase) -> Bool {
        let key = ObjectIdentifier(vm._ownershipIdentity)
        return membershipGate.withLock { memberIndex[key] != nil }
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
                guard let index = children.firstIndex(where: {
                    $0._ownershipIdentity === identity
                }) else {
                    throw ContainerOwnershipError.inconsistentParent
                }
                let removed = children.remove(at: index)
                indexRemove(removed)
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
                    self.indexAdd(child)
                    child._linkParent(self.groupParent)
                }
            }
        )
    }

    public func add(_ child: Child) {
        if case let .failure(error) = addResult(child) {
            assertionFailure("GroupVM.add failed — \(error)")
        }
    }

    @discardableResult
    public func addResult(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        let transaction: ContainerOwnershipTransaction
        do { transaction = try beginMembershipTransaction() } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        var lateStart: LateChildStarts.Record?
        // Ends the start attempt after the membership transaction, on success
        // and after an undo (ADR-0186, ADR-0218 rule 4).
        defer { finishLateStart(child, lateStart) }
        defer { endMembershipTransaction() }
        let originalStatus = child.status
        let transfer: ParentTransfer?
        do {
            transfer = try beginParentTransfer(child, to: groupParent, transaction: transaction)
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        membershipGate.lock()
        do {
            try requireTransactionCanContinueLocked()
        } catch {
            membershipGate.unlock()
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        children.append(child)
        indexAdd(child)
        child._linkParent(groupParent)
        lateStart = registerLateStartLocked(child)
        membershipGate.unlock()
        // When autoConstructOnAdd is set and the group is already Constructed,
        // construct the child BEFORE emitting the Add event (GRP-005). `add` is
        // non-throwing per the public API contract; failures surface through
        // assertionFailure in debug/test builds.
        // Divergence from TS (which throws on failure) is recorded in ADR-0060.
        if let error = autoConstructAttached(child, record: lateStart) {
            membershipGate.withLock {
                lateStarts.remove(child, lateStart)
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children.remove(at: attached))
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        do {
            try membershipGate.withLock { try requireTransactionCanContinueLocked() }
        } catch {
            membershipGate.withLock {
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children.remove(at: attached))
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            let compensationError = ContainerSupport.compensateAutoConstruct(
                child, originalStatus: originalStatus
            )
            transfer?.rollback()
            if let compensationError {
                return .failure(.attachmentFailed(ContainerRollbackError(
                    originalError: error, compensationError: compensationError
                )))
            }
            return .failure(.attachmentFailed(error))
        }
        transfer?.commit()
        // Emit AFTER the child is appended, parent is wired, and (if
        // autoConstructOnAdd) the child has been constructed.
        let index = membershipGate.withLock {
            children.firstIndex(where: { $0 === child }) ?? Swift.max(children.count - 1, 0)
        }
        emit(.added(child, at: index))
        return .success(())
    }

    public func insert(_ child: Child, at index: Int) {
        _ = insertResult(child, at: index)
    }

    @discardableResult
    public func insertResult(
        _ child: Child,
        at index: Int
    ) -> Result<Void, ContainerOwnershipError> {
        let transaction: ContainerOwnershipTransaction
        do { transaction = try beginMembershipTransaction() } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        var lateStart: LateChildStarts.Record?
        // Ends the start attempt after the membership transaction, on success
        // and after an undo (ADR-0186, ADR-0218 rule 4).
        defer { finishLateStart(child, lateStart) }
        defer { endMembershipTransaction() }
        let originalStatus = child.status
        let childCount = membershipGate.withLock { children.count }
        guard index >= 0 && index <= childCount else {
            return .failure(.attachmentFailed(VMCollectionIndexError(index: index, count: childCount)))
        }
        let transfer: ParentTransfer?
        do {
            transfer = try beginParentTransfer(child, to: groupParent, transaction: transaction)
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        membershipGate.lock()
        do {
            try requireTransactionCanContinueLocked()
        } catch {
            membershipGate.unlock()
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        children.insert(child, at: index)
        indexAdd(child)
        child._linkParent(groupParent)
        lateStart = registerLateStartLocked(child)
        membershipGate.unlock()
        if let error = autoConstructAttached(child, record: lateStart) {
            membershipGate.withLock {
                lateStarts.remove(child, lateStart)
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children.remove(at: attached))
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        do {
            try membershipGate.withLock { try requireTransactionCanContinueLocked() }
        } catch {
            membershipGate.withLock {
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children.remove(at: attached))
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            let compensationError = ContainerSupport.compensateAutoConstruct(
                child, originalStatus: originalStatus
            )
            transfer?.rollback()
            if let compensationError {
                return .failure(.attachmentFailed(ContainerRollbackError(
                    originalError: error, compensationError: compensationError
                )))
            }
            return .failure(.attachmentFailed(error))
        }
        transfer?.commit()
        emit(.added(child, at: index))
        return .success(())
    }

    public func remove(_ child: Child) -> Bool {
        // An open transaction on any thread (ADR-0187) or a disposed group
        // leaves the group unchanged.
        guard (try? beginMembershipTransaction()) != nil else { return false }
        defer { endMembershipTransaction() }
        let removed: (Child, Int)? = membershipGate.withLock {
            guard let index = children.firstIndex(where: { $0 === child }) else { return nil }
            let item = children.remove(at: index)
            indexRemove(item)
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
        do { _ = try beginMembershipTransaction() } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        defer { endMembershipTransaction() }
        let childCount = membershipGate.withLock { children.count }
        guard index >= 0 && index < childCount else {
            return .failure(.attachmentFailed(VMCollectionIndexError(index: index, count: childCount)))
        }
        let child: Child = membershipGate.withLock {
            let removed = children.remove(at: index)
            indexRemove(removed)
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
        let transaction: ContainerOwnershipTransaction
        do { transaction = try beginMembershipTransaction() } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        var lateStart: LateChildStarts.Record?
        // Ends the start attempt after the membership transaction, on success
        // and after an undo (ADR-0186, ADR-0218 rule 4).
        defer { finishLateStart(child, lateStart) }
        defer { endMembershipTransaction() }
        let originalStatus = child.status
        let childCount = membershipGate.withLock { children.count }
        guard index >= 0 && index < childCount else {
            return .failure(.attachmentFailed(VMCollectionIndexError(index: index, count: childCount)))
        }
        let transfer: ParentTransfer?
        do {
            transfer = try beginParentTransfer(child, to: groupParent, transaction: transaction)
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        membershipGate.lock()
        do {
            try requireTransactionCanContinueLocked()
        } catch {
            membershipGate.unlock()
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        let old = children[index]
        children[index] = child
        indexRemove(old)
        indexAdd(child)
        old._unlinkParent()
        child._linkParent(groupParent)
        lateStart = registerLateStartLocked(child)
        membershipGate.unlock()
        if let error = autoConstructAttached(child, record: lateStart) {
            membershipGate.withLock {
                lateStarts.remove(child, lateStart)
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children[attached])
                    children[attached] = old
                    indexAdd(old)
                    old._linkParent(groupParent)
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        do {
            try membershipGate.withLock { try requireTransactionCanContinueLocked() }
        } catch {
            membershipGate.withLock {
                if let attached = children.firstIndex(where: { $0 === child }) {
                    indexRemove(children[attached])
                    children[attached] = old
                    indexAdd(old)
                    old._linkParent(groupParent)
                }
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            let compensationError = ContainerSupport.compensateAutoConstruct(
                child, originalStatus: originalStatus
            )
            transfer?.rollback()
            if let compensationError {
                return .failure(.attachmentFailed(ContainerRollbackError(
                    originalError: error, compensationError: compensationError
                )))
            }
            return .failure(.attachmentFailed(error))
        }
        transfer?.commit()
        emit(.removed(old, at: index))
        emit(.added(child, at: index))
        return .success(())
    }

    public func clear() {
        guard (try? beginMembershipTransaction()) != nil else { return }
        defer { endMembershipTransaction() }
        let removedAny: Bool = membershipGate.withLock {
            let removedAny = !children.isEmpty
            for child in children {
                child._unlinkParent(ifOwnedBy: groupParent)
            }
            children.removeAll()
            indexClear()
            return removedAny
        }
        guard removedAny else { return }
        emit(.reset())
    }

    public func move(from fromIndex: Int, to toIndex: Int) throws {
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
            // A move keeps the member set, so `memberIndex` does not change.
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
            disposalPending: { disposeRequested || disposeDeferred }
        )
    }

    private enum BatchResetStart { case deferred, opened, disposing }

    /// Delivers the batch `Reset` of the outermost completion (ADR-0266). It
    /// holds the membership transaction through its publication, as every
    /// structural publication does, and opens one when none is open. A
    /// transaction already open on any thread defers the `Reset` until that
    /// transaction ends (`endMembershipTransaction`). A disposing group has no
    /// transaction to open, so it publishes as before: the hub stays silent.
    private func deliverBatchReset(_ event: CollectionChangedEvent) {
        let start: BatchResetStart = membershipGate.withLock {
            if membershipTransactionActive {
                batchResetDeferred = true
                return .deferred
            }
            do {
                try beginMembershipTransactionLocked(ContainerOwnershipTransaction(), allowJoin: false)
                return .opened
            } catch {
                return .disposing
            }
        }
        switch start {
        case .deferred:
            return
        case .disposing:
            deliverCollectionChanged(event)
        case .opened:
            defer { endMembershipTransaction() }
            deliverCollectionChanged(event)
        }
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

    /// Test-only seam: runs at each `LateChildStage` of this container's
    /// late-child start records. Production code never sets it.
    var lateChildProbeForTesting: ((ComponentVMBase, LateChildStage) -> Void)? {
        get { lateStarts.probeForTesting }
        set { lateStarts.probeForTesting = newValue }
    }

    /// Test-only: the start records the current construct walk holds.
    var lateStartRecordCountForTesting: Int { lateStarts.recordCountForTesting }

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
        membershipGate.withLock { memberLocked(identicalTo: child) != nil }
    }

    // ── Identity index (#2503) ──────────────────────────────────────────

    /// Call under `membershipGate`, with each write that adds a member to
    /// `children`.
    private func indexAdd(_ child: Child) {
        memberIndex[ObjectIdentifier(child._ownershipIdentity)] = child
    }

    /// Call under `membershipGate`, with each write that removes a member from
    /// `children`. It removes the entry only while the entry is `child`.
    private func indexRemove(_ child: Child) {
        let key = ObjectIdentifier(child._ownershipIdentity)
        if let entry = memberIndex[key], entry === child {
            memberIndex[key] = nil
        }
    }

    /// Call under `membershipGate`, with `children.removeAll()`.
    private func indexClear() {
        memberIndex.removeAll()
    }

    /// The member that is `vm` itself, or `nil`. Call under `membershipGate`.
    private func memberLocked(identicalTo vm: ComponentVMBase) -> Child? {
        let key = ObjectIdentifier(vm._ownershipIdentity)
        if let entry = memberIndex[key], entry === vm { return entry }
        return nil
    }

    private func attachPopulation(
        _ candidates: [Child]
    ) -> Result<Void, ContainerOwnershipError> {
        var identities = Set<ObjectIdentifier>()
        guard candidates.allSatisfy({
            identities.insert(ObjectIdentifier($0._ownershipIdentity)).inserted
        }) else {
            return .failure(.duplicate)
        }
        let transaction: ContainerOwnershipTransaction
        do {
            transaction = try beginMembershipTransaction()
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        defer { endMembershipTransaction() }
        let start = membershipGate.withLock { children.count }

        var transfers: [ParentTransfer] = []
        var originalStatuses: [ConstructionStatus] = []
        do {
            try withOwnershipReservationBatch(candidates) {
                for child in candidates {
                    let transfer = try beginParentTransfer(
                        child,
                        to: groupParent,
                        transaction: transaction
                    )
                    transfers.append(transfer)
                    originalStatuses.append(child.status)
                }
            }
            try membershipGate.withLock {
                try requireTransactionCanContinueLocked()
                for child in candidates {
                    children.append(child)
                    indexAdd(child)
                    child._linkParent(groupParent)
                }
            }
            // Make the entire snapshot visible before any child hook runs.
            for child in candidates {
                if _autoConstructOnAdd && isConstructed { try child.construct() }
                if status == .constructing && child.status != .constructed {
                    try child.construct()
                    // A child population left pending is joined, never restarted.
                    if child.status != .constructed && child.status != .disposed {
                        populationJoined?.append(child)
                    }
                }
            }
            try membershipGate.withLock { try requireTransactionCanContinueLocked() }
        } catch let attachmentError {
            var compensationError: Error?
            for (offset, child) in candidates.enumerated().reversed() {
                guard offset < originalStatuses.count else { continue }
                membershipGate.withLock {
                    if let attached = children.firstIndex(where: { $0 === child }) {
                        indexRemove(children.remove(at: attached))
                    }
                }
                // Detached first: a deferred compensation destructs only a
                // child with no parent (ADR-0218 rule 7).
                child._unlinkParent(ifOwnedBy: groupParent)
                if let error = ContainerSupport.compensateAutoConstruct(
                    child, originalStatus: originalStatuses[offset]
                ), compensationError == nil {
                    compensationError = error
                }
            }
            for transfer in transfers.reversed() { transfer.rollback() }
            if let compensationError {
                return .failure(.attachmentFailed(ContainerRollbackError(
                    originalError: attachmentError, compensationError: compensationError
                )))
            }
            if let ownershipError = attachmentError as? ContainerOwnershipError {
                return .failure(ownershipError)
            }
            return .failure(.attachmentFailed(attachmentError))
        }

        for transfer in transfers { transfer.commit() }
        for child in candidates {
            if let index = membershipGate.withLock({
                children.firstIndex(where: { $0 === child })
            }), index >= start {
                emit(.added(child, at: index))
            }
        }
        return .success(())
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
        let caller = ThreadWaitGraph.currentThread
        while true {
            var waitForTransaction: DispatchGroup?
            var snapshot: [Child]?
            let shouldReturn: Bool = membershipGate.withLock {
                if disposeRequested { return true }
                if membershipTransactionActive {
                    if membershipTransactionOwner == caller {
                        disposeDeferred = true
                        return true
                    }
                    if let owner = membershipTransactionOwner,
                       let completion = membershipTransactionCompletion {
                        // The owner already waits on this thread (#703): record
                        // the terminal intent; `endMembershipTransaction` disposes.
                        guard registerMembershipWaitLocked(owner: owner) else {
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

    private func beginMembershipTransactionLocked(
        _ transaction: ContainerOwnershipTransaction,
        allowJoin: Bool
    ) throws {
        guard !disposeRequested && !disposeDeferred else {
            throw ContainerOwnershipError.attachmentFailed(GroupDisposalAdmissionError())
        }
        if membershipTransactionActive {
            guard allowJoin, membershipTransactionToken === transaction else {
                throw ContainerOwnershipError.attachmentFailed(ContainerMembershipTransactionError())
            }
            membershipTransactionDepth += 1
            // The join is a selection-input scope too; each end closes one (ADR-0242).
            SelectionInputScope.enter()
            return
        }
        membershipTransactionActive = true
        membershipTransactionToken = transaction
        membershipTransactionDepth = 1
        membershipTransactionOwner = ThreadWaitGraph.currentThread
        let completion = DispatchGroup()
        completion.enter()
        membershipTransactionCompletion = completion
        // The transaction is a selection-input scope (ADR-0242). Its end closes it.
        SelectionInputScope.enter()
    }

    private func beginMembershipTransaction() throws -> ContainerOwnershipTransaction {
        let transaction = ContainerOwnershipTransaction()
        try enterMembershipTransaction(transaction, allowJoin: false)
        return transaction
    }

    private func joinMembershipTransaction(
        _ transaction: ContainerOwnershipTransaction
    ) throws {
        try enterMembershipTransaction(transaction, allowJoin: true)
    }

    /// Opens or joins a membership transaction. While any thread holds this
    /// container's transaction, a change that does not join it fails at once
    /// with `ContainerMembershipTransactionError`, on the owner thread
    /// (ADR-0118) and on any other thread (ADR-0187). It never waits: only
    /// disposal waits for the transaction boundary.
    private func enterMembershipTransaction(
        _ transaction: ContainerOwnershipTransaction,
        allowJoin: Bool
    ) throws {
        try membershipGate.withLock {
            try beginMembershipTransactionLocked(transaction, allowJoin: allowJoin)
        }
    }

    private func requireTransactionCanContinueLocked() throws {
        guard !disposeRequested && !disposeDeferred else {
            throw ContainerOwnershipError.attachmentFailed(GroupDisposalAdmissionError())
        }
    }

    /// Records, under `membershipGate`, a disposal's wait for another
    /// thread's open transaction. Returns `false` when the wait would close a
    /// cycle.
    private func registerMembershipWaitLocked(owner: UInt64) -> Bool {
        guard beginMembershipWait(owner: owner, container: self) else { return false }
        membershipWaits += 1
        return true
    }

    private func endMembershipTransaction() {
        var completion: DispatchGroup?
        var shouldPublishReset = false
        var shouldDispose = false
        membershipGate.withLock {
            precondition(membershipTransactionDepth > 0)
            membershipTransactionDepth -= 1
            if membershipTransactionDepth == 0 {
                membershipTransactionActive = false
                membershipTransactionToken = nil
                membershipTransactionOwner = nil
                completion = membershipTransactionCompletion
                membershipTransactionCompletion = nil
                if membershipWaits > 0 {
                    membershipWaits = 0
                    releaseMembershipWaiters(of: self)
                }
                // A batch `Reset` that waited for this transaction (ADR-0266).
                shouldPublishReset = batchResetDeferred
                batchResetDeferred = false
                // `dispose()` clears the deferral when it admits the disposal.
                shouldDispose = disposeDeferred
            }
        }
        completion?.leave()
        // Closes the scope after the gate is released: a queued Select and
        // Deselect notification runs with no container lock held (ADR-0242).
        SelectionInputScope.leave()
        if shouldPublishReset { deliverBatchReset(.reset()) }
        if shouldDispose { dispose() }
    }
}
