//
// ContainerSupport — the collection-change delivery, late-child source and
// auto-construct-on-add helpers shared by `CompositeVM` and `GroupVM`
// (spec/06 §4, §5.1, spec/07), and the membership unit they share: the
// membership transaction, the deferred batch `Reset`, the member index and the
// attach bodies (`MembershipTransaction`). Each container passes its own state;
// its members only forward here.
//
import Combine
import Foundation

/// Helpers shared by composites and groups. Each container passes the
/// private state a helper reads: its membership gate, its start records, its
/// auto-construct-on-add flag and its collection-change subject.
enum ContainerSupport {
    /// Delivers `event` to local subscribers first, then publishes the
    /// equivalent `CollectionChangedMessage` on the container's `hub`, sent
    /// by the container (spec/01 §1.4, spec/06 §4, spec/07, ADR-0142). Like
    /// the local delivery, it runs outside `gate`; publication uses the hub's
    /// ordinary `send`, so hub transactions defer it. A container whose
    /// disposal is requested or deferred publishes nothing. The check runs
    /// after the local subscribers return, so a subscriber that disposes the
    /// container suppresses the hub message of that change (ADR-0190). The
    /// delivery is a library publication of the container (R9.8, R15.2): the
    /// container's queued announcements come first. The membership change
    /// committed the native `count` node where it was made.
    static func deliverCollectionChanged(
        _ event: CollectionChangedEvent,
        from container: ComponentVMBase,
        subject: PassthroughSubject<CollectionChangedEvent, Never>,
        gate: NSRecursiveLock,
        disposalPending: @escaping () -> Bool
    ) {
        container._librarySend {
            subject.send(event)
            guard !gate.withLock(disposalPending) else { return }
            container.hub.send(event.hubMessage(sentBy: container))
        }
    }

    /// Supplies the construct walk with each child added while it runs whose
    /// add starts it, with that add's start record; the walk joins such a
    /// child and never starts it. A late child no add starts is skipped
    /// (spec/02 §6, spec/06 §5.1). The final pull drops every record.
    /// `children` reads the container's current children under `gate`.
    static func lateChildSource<Container: ComponentVMBase, Child: ComponentVMBase>(
        for container: Container,
        after snapshot: [Child],
        scope: LateChildStarts.Scope?,
        autoConstructOnAdd: Bool,
        starts: LateChildStarts,
        gate: NSRecursiveLock,
        children: @escaping (Container) -> [Child]
    ) -> LateChildSource? {
        guard autoConstructOnAdd, let scope else { return nil }
        // Shared by the late pull and the commit-time seal.
        var visited = Set(snapshot.map(ObjectIdentifier.init))
        // Under `gate`: the next unvisited child with a start record in this
        // walk's scope; a child without one is skipped.
        let pullLocked: () -> (child: ComponentVMBase, record: LateChildStarts.Record)? = {
            [unowned container] in
            while true {
                guard
                    let late = children(container).first(where: {
                        !visited.contains(ObjectIdentifier($0))
                    })
                else { return nil }
                visited.insert(ObjectIdentifier(late))
                if let record = starts.take(late, from: scope) { return (late, record) }
            }
        }
        return LateChildSource(
            starts: starts,
            scope: scope,
            next: { [weak container] in
                guard let container else { return nil }
                let late = gate.withLock { pullLocked() }
                if late == nil { starts.probe(container, .lastScanDone) }
                return late
            },
            seal: { [weak container] in
                guard let container else { return .abandoned }
                // Commit or keep walking (spec/06 §5.1): with no late child
                // left, the commit step writes `.constructed` in this same
                // gate section, so a later add reads `.constructed`, and ends
                // the walk's scope. An abandoned walk writes nothing.
                let outcome: LateChildSeal = gate.withLock {
                    if let late = pullLocked() { return .late(late.child, late.record) }
                    let committed = container._flipConstructedForSeal()
                    starts.endWalk(scope)
                    return committed ? .sealed : .abandoned
                }
                if case .sealed = outcome { starts.probe(container, .sealed) }
                return outcome
            },
            willSeal: { [weak container] in
                guard let container else { return }
                starts.probe(container, .sealing)
            }
        )
    }

    /// Call under the container's membership gate, in the section that
    /// attaches `child`. Registers a start record when this add will start
    /// the child: with auto-construct-on-add while the container is
    /// `Constructing`.
    static func registerLateStartLocked(
        _ child: ComponentVMBase,
        in container: ComponentVMBase,
        autoConstructOnAdd: Bool,
        starts: LateChildStarts
    ) -> LateChildStarts.Record? {
        starts.attachLocked(
            child, starting: autoConstructOnAdd && container.status == .constructing
        )
    }

    /// Auto-construct-on-add of a child an add attached; returns the child's
    /// construct error. With a start `record` (the container was
    /// `Constructing` at the attach), a `Destructed` child starts now. A
    /// construct that another thread started after the status read is left
    /// alone: the walk joins it, and the add neither starts nor waits for it
    /// (ADR-0218 rule 6). Without a record, the child starts only when the
    /// container is `Constructed`: one attached before the walk's snapshot is
    /// constructed by the walk (spec/06 §5.1). This helper never marks the
    /// record done: the add calls `finishLateStart` after it ends its
    /// membership transaction, on success and after its undo, so a walk that
    /// waits on the record resumes only then (ADR-0186, ADR-0218 rule 4).
    static func autoConstructAttached(
        _ child: ComponentVMBase,
        in container: ComponentVMBase,
        record: LateChildStarts.Record?,
        autoConstructOnAdd: Bool,
        starts: LateChildStarts
    ) -> Error? {
        guard autoConstructOnAdd else { return nil }
        guard record != nil else {
            guard container.isConstructed else { return nil }
            do { try child.construct() } catch { return error }
            return nil
        }
        starts.probe(child, .attached)
        if child.status == .destructed {
            starts.probe(child, .starting)
            do {
                try child.construct()
            } catch let error as StatusTransitionError {
                guard child._isInTransition(.constructing) || child.status == .constructed else {
                    return error
                }
            } catch {
                return error
            }
        }
        return nil
    }

    /// Marks an add's start attempt done. The add calls it after it ended
    /// its membership transaction (ADR-0218 rule 4).
    static func finishLateStart(
        _ child: ComponentVMBase,
        _ record: LateChildStarts.Record?,
        in container: ComponentVMBase,
        starts: LateChildStarts
    ) {
        guard let record else { return }
        starts.finish(child, record, constructing: container.status == .constructing)
    }

    /// The lifecycle compensation of a child that a failed add, insert,
    /// index replacement or population attached (spec/06 §4.2). Only a child
    /// that was `Destructed` before the change is compensated. A child whose
    /// construct is still in flight is not waited for: once that construct
    /// settles at `Constructed` and the child has no parent, VMx calls its
    /// `destruct()`, and the failed change reports no failure of that call
    /// (ADR-0218 rule 7). A `Constructed` child is destructed now. Returns
    /// that destruct's error.
    static func compensateAutoConstruct(
        _ child: ComponentVMBase,
        originalStatus: ConstructionStatus
    ) -> Error? {
        guard originalStatus == .destructed else { return nil }
        let deferred = child._awaitSettle(from: .constructing) { [weak child] in
            guard let child, child.status == .constructed,
                child._transferOwnershipParent == nil
            else { return }
            // A background child reports a destruct hook failure through its
            // own background path; nobody waits for this call.
            try? child.destruct()
        }
        guard deferred == nil, child.status == .constructed else { return nil }
        do { try child.destruct() } catch { return error }
        return nil
    }
}

/// The inner error of `ContainerOwnershipError.attachmentFailed` when a
/// membership change finds the container's membership transaction in
/// progress, on this thread (ADR-0118) or on another thread (ADR-0187).
struct ContainerMembershipTransactionError: Error {}

/// The inner error of `ContainerOwnershipError.attachmentFailed` when a
/// membership change arrives after the container's disposal started.
struct ContainerDisposalAdmissionError: Error {}

/// The container state that a membership step reads under the membership gate
/// and the deliveries it makes after the gate is released. Each container builds
/// it per call from its own members, so the membership unit holds no reference
/// to the container.
struct MembershipHooks {
    /// `disposeRequested || disposeDeferred`: a membership change is refused.
    let disposalPending: () -> Bool
    /// Whether a deferred disposal may run when the transaction ends. The group
    /// passes `disposeDeferred`; the composite also waits for its `Current`
    /// publication leases (spec/06 §4.3 rule 5).
    let deferredDisposalRuns: () -> Bool
    /// Publishes a collection change, outside the gate (`deliverCollectionChanged`).
    let publish: (CollectionChangedEvent) -> Void
    /// Runs the deferred disposal, outside the gate.
    let dispose: () -> Void
}

/// The membership unit of one container (`CompositeVM`, `GroupVM`): the state
/// and the begin, join, wait and end steps of its membership transaction
/// (spec/07 §1.1, ADR-0118, ADR-0122, ADR-0187), the deferred batch `Reset`
/// delivery (ADR-0266), the member identity index (#2503), and the attach bodies
/// that every single-child and population change runs through (spec/06 §4.2,
/// ADR-0218). The unit owns the container's membership gate and adds no lock.
final class MembershipTransaction<Child: ComponentVMBase> {
    /// The container's membership gate. It guards every field below and the
    /// container's children, and the container takes it for its own sections.
    let gate = NSRecursiveLock()
    /// The error of a change that disposal refuses; each container passes its own.
    private let disposalRefusal: Error
    private(set) var isActive = false
    private var token: ContainerOwnershipTransaction?
    private var depth = 0
    /// The thread that holds the open transaction, or `nil`.
    private(set) var owner: UInt64?
    /// Ends the open transaction for a disposal that waits for it.
    private(set) var completion: DispatchGroup?
    /// Membership wait edges on this container.
    private var waits = 0
    /// A batch `Reset` that completed while the transaction was open. It is
    /// published when that transaction ends (ADR-0266).
    private var batchResetDeferred = false
    /// Each member's ownership identity maps to that member, so a membership
    /// check is a key lookup (#2503). The values also keep the members alive.
    private var memberIndex: [ObjectIdentifier: Child] = [:]

    init(disposalRefusal: Error) {
        self.disposalRefusal = disposalRefusal
    }

    // ── Transaction ─────────────────────────────────────────────────────

    /// Opens the transaction on this thread, or joins it when `allowJoin` and
    /// `transaction` is its token. Call under `gate`. While any thread holds the
    /// transaction, a change that does not join it fails at once (ADR-0118,
    /// ADR-0187); only disposal waits for it.
    func beginMembershipTransactionLocked(
        _ transaction: ContainerOwnershipTransaction,
        allowJoin: Bool,
        disposalPending: Bool
    ) throws {
        guard !disposalPending else {
            throw ContainerOwnershipError.attachmentFailed(disposalRefusal)
        }
        if isActive {
            guard allowJoin, token === transaction else {
                throw ContainerOwnershipError.attachmentFailed(
                    ContainerMembershipTransactionError())
            }
            depth += 1
            // The join is a selection-input scope too; each end closes one (ADR-0242).
            SelectionInputScope.enter()
            return
        }
        isActive = true
        token = transaction
        depth = 1
        owner = ThreadWaitGraph.currentThread
        let ended = DispatchGroup()
        ended.enter()
        completion = ended
        // The transaction is a selection-input scope (ADR-0242). Its end closes it.
        SelectionInputScope.enter()
    }

    /// Opens a transaction that the caller owns, and returns its token.
    func openTransaction(hooks: MembershipHooks) throws -> ContainerOwnershipTransaction {
        let transaction = ContainerOwnershipTransaction()
        try enterTransaction(transaction, allowJoin: false, hooks: hooks)
        return transaction
    }

    /// Joins the open transaction that `transaction` names.
    func joinTransaction(_ transaction: ContainerOwnershipTransaction, hooks: MembershipHooks)
        throws
    {
        try enterTransaction(transaction, allowJoin: true, hooks: hooks)
    }

    private func enterTransaction(
        _ transaction: ContainerOwnershipTransaction,
        allowJoin: Bool,
        hooks: MembershipHooks
    ) throws {
        try gate.withLock {
            try beginMembershipTransactionLocked(
                transaction, allowJoin: allowJoin, disposalPending: hooks.disposalPending()
            )
        }
    }

    /// Refuses a change once a disposal is requested or deferred. Call under `gate`.
    func requireTransactionCanContinueLocked(hooks: MembershipHooks) throws {
        guard !hooks.disposalPending() else {
            throw ContainerOwnershipError.attachmentFailed(disposalRefusal)
        }
    }

    /// Records, under `gate`, a disposal's wait for `owner`'s open transaction
    /// (ADR-0122, ADR-0153). Returns `false`, and records nothing, when the wait
    /// would close a cycle.
    func registerMembershipWaitLocked(owner: UInt64) -> Bool {
        guard beginMembershipWait(owner: owner, container: self) else { return false }
        waits += 1
        return true
    }

    /// Ends one level of the transaction. The deferred batch `Reset` and the
    /// deferred disposal run after the gate is released (ADR-0266, ADR-0122).
    func endTransaction(hooks: MembershipHooks) {
        var ending: DispatchGroup?
        var shouldPublishReset = false
        var shouldDispose = false
        gate.withLock {
            precondition(depth > 0)
            depth -= 1
            if depth == 0 {
                isActive = false
                token = nil
                owner = nil
                ending = completion
                completion = nil
                if waits > 0 {
                    waits = 0
                    releaseMembershipWaiters(of: self)
                }
                // A batch `Reset` that waited for this transaction (ADR-0266).
                shouldPublishReset = batchResetDeferred
                batchResetDeferred = false
                // `dispose()` clears the deferral when it admits the disposal.
                shouldDispose = hooks.deferredDisposalRuns()
            }
        }
        ending?.leave()
        // Closes the scope after the gate is released: a queued Select and
        // Deselect notification runs with no container lock held (ADR-0242).
        SelectionInputScope.leave()
        if shouldPublishReset { deliverBatchReset(.reset(), hooks: hooks) }
        if shouldDispose { hooks.dispose() }
    }

    // ── Deferred batch Reset ────────────────────────────────────────────

    private enum BatchResetStart { case deferred, opened, disposing }

    /// Delivers a batch `Reset` of the outermost completion (ADR-0266). It holds
    /// the membership transaction through its publication, as every structural
    /// publication does, and opens one when none is open. A transaction already
    /// open on any thread defers the `Reset` until that transaction ends. A
    /// disposing container has no transaction to open, so it publishes as before.
    func deliverBatchReset(_ event: CollectionChangedEvent, hooks: MembershipHooks) {
        let start: BatchResetStart = gate.withLock {
            if isActive {
                batchResetDeferred = true
                return .deferred
            }
            do {
                try beginMembershipTransactionLocked(
                    ContainerOwnershipTransaction(),
                    allowJoin: false,
                    disposalPending: hooks.disposalPending()
                )
                return .opened
            } catch {
                return .disposing
            }
        }
        switch start {
        case .deferred:
            return
        case .disposing:
            hooks.publish(event)
        case .opened:
            defer { endTransaction(hooks: hooks) }
            hooks.publish(event)
        }
    }

    // ── Member index (#2503) ────────────────────────────────────────────

    /// Call under `gate`, with each write that adds a member to the children.
    func indexAdd(_ child: Child) {
        memberIndex[ObjectIdentifier(child._ownershipIdentity)] = child
    }

    /// Call under `gate`, with each write that removes a member from the
    /// children. It removes the entry only while the entry is `child`.
    func indexRemove(_ child: Child) {
        let key = ObjectIdentifier(child._ownershipIdentity)
        if let entry = memberIndex[key], entry === child {
            memberIndex[key] = nil
        }
    }

    /// Call under `gate`, with the children's `removeAll()`.
    func indexClear() {
        memberIndex.removeAll()
    }

    /// The member that is `vm` itself, or `nil`. Call under `gate`.
    func memberLocked(identicalTo vm: ComponentVMBase) -> Child? {
        let key = ObjectIdentifier(vm._ownershipIdentity)
        if let entry = memberIndex[key], entry === vm { return entry }
        return nil
    }

    /// Whether a member has the ownership identity of `vm`. Call under `gate`.
    func containsMemberLocked(identityOf vm: ComponentVMBase) -> Bool {
        memberIndex[ObjectIdentifier(vm._ownershipIdentity)] != nil
    }

    // ── Attach bodies (spec/06 §4.2, ADR-0218) ──────────────────────────

    /// Attaches one child for an add, an insert or a replacement. The container
    /// supplies its steps: `indexCheck` runs before the transfer, `placeLocked`
    /// makes the change in the lock section that attaches the child and returns
    /// the child's index, and `undoLocked` reverts that change. The composite also
    /// supplies its admission staging. The body runs the transaction, the parent
    /// transfer, the auto-construct with its compensation, the commit and the
    /// publication, in that order.
    func attachChild(
        _ child: Child,
        parent: OwnershipParentVM,
        container: ComponentVMBase,
        starts: LateChildStarts,
        autoConstructOnAdd: Bool,
        hooks: MembershipHooks,
        indexCheck: () -> Error?,
        placeLocked: () -> Int,
        undoLocked: (Child) -> Void,
        stageLocked: ((Child) -> Void)? = nil,
        unstageLocked: ((Child) -> Void)? = nil,
        admitLocked: ((Child) -> Void)? = nil,
        publish: (Int) -> Void
    ) -> Result<Void, ContainerOwnershipError> {
        let transaction: ContainerOwnershipTransaction
        do {
            transaction = try openTransaction(hooks: hooks)
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        var lateStart: LateChildStarts.Record?
        // Ends the start attempt after the membership transaction, on success
        // and after an undo (ADR-0186, ADR-0218 rule 4).
        defer { ContainerSupport.finishLateStart(child, lateStart, in: container, starts: starts) }
        defer { endTransaction(hooks: hooks) }
        let originalStatus = child.status
        if let error = indexCheck() {
            return .failure(.attachmentFailed(error))
        }
        let transfer: ParentTransfer?
        do {
            transfer = try beginParentTransfer(child, to: parent, transaction: transaction)
        } catch let error as ContainerOwnershipError {
            return .failure(error)
        } catch {
            return .failure(.attachmentFailed(error))
        }
        gate.lock()
        do {
            try requireTransactionCanContinueLocked(hooks: hooks)
        } catch {
            gate.unlock()
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        let index = placeLocked()
        stageLocked?(child)
        lateStart = ContainerSupport.registerLateStartLocked(
            child, in: container, autoConstructOnAdd: autoConstructOnAdd, starts: starts
        )
        gate.unlock()
        // When autoConstructOnAdd is set and the container is already Constructed,
        // the child is constructed BEFORE the Added event (COMP-012, GRP-005).
        if let error = ContainerSupport.autoConstructAttached(
            child, in: container, record: lateStart,
            autoConstructOnAdd: autoConstructOnAdd, starts: starts
        ) {
            gate.withLock {
                starts.remove(child, lateStart)
                unstageLocked?(child)
                undoLocked(child)
                child._unlinkParent(ifOwnedBy: parent)
            }
            transfer?.rollback()
            return .failure(.attachmentFailed(error))
        }
        do {
            try gate.withLock { try requireTransactionCanContinueLocked(hooks: hooks) }
        } catch {
            gate.withLock {
                unstageLocked?(child)
                undoLocked(child)
                child._unlinkParent(ifOwnedBy: parent)
            }
            // Detached first: a deferred compensation destructs only a child with
            // no parent (ADR-0218 rule 7).
            let compensationError = ContainerSupport.compensateAutoConstruct(
                child, originalStatus: originalStatus
            )
            transfer?.rollback()
            if let compensationError {
                return .failure(
                    .attachmentFailed(
                        ContainerRollbackError(
                            originalError: error, compensationError: compensationError
                        )))
            }
            return .failure(.attachmentFailed(error))
        }
        // Commit the old-parent removal before publishing the destination add.
        transfer?.commit()
        if let admitLocked {
            gate.withLock { admitLocked(child) }
        }
        publish(index)
        return .success(())
    }

    /// Attaches a factory population (spec/06 §4.2, ADR-0218): the candidates
    /// attach in one transaction, with their parent transfers, one lock section
    /// that places them all, their constructions, and one compensation pass when
    /// a step fails. `refused` reports a failure before the first child hook ran
    /// (spec/06 §6), which the composite uses for refused-population disposal.
    func attachPopulation(
        _ candidates: [Child],
        parent: OwnershipParentVM,
        hooks: MembershipHooks,
        startCount: () -> Int,
        placeLocked: ([Child]) -> Void,
        undoLocked: (Child) -> Void,
        unstageLocked: ((Child) -> Void)? = nil,
        admitLocked: ((Child) -> Void)? = nil,
        constructChild: (Child) throws -> Void,
        publish: (Int) -> Void
    ) -> (result: Result<Void, ContainerOwnershipError>, refused: Bool) {
        var identities = Set<ObjectIdentifier>()
        guard
            candidates.allSatisfy({
                identities.insert(ObjectIdentifier($0._ownershipIdentity)).inserted
            })
        else {
            return (.failure(.duplicate), true)
        }
        let transaction: ContainerOwnershipTransaction
        do {
            transaction = try openTransaction(hooks: hooks)
        } catch let error as ContainerOwnershipError {
            return (.failure(error), true)
        } catch {
            return (.failure(.attachmentFailed(error)), true)
        }
        defer { endTransaction(hooks: hooks) }
        let start = gate.withLock { startCount() }

        var transfers: [ParentTransfer] = []
        var originalStatuses: [ConstructionStatus] = []
        var hooksStarted = false
        do {
            try withOwnershipReservationBatch(candidates) {
                for child in candidates {
                    let transfer = try beginParentTransfer(
                        child,
                        to: parent,
                        transaction: transaction
                    )
                    transfers.append(transfer)
                    originalStatuses.append(child.status)
                }
            }
            try gate.withLock {
                try requireTransactionCanContinueLocked(hooks: hooks)
                placeLocked(candidates)
            }
            // Make the entire snapshot visible before any child hook runs.
            hooksStarted = true
            for child in candidates {
                try constructChild(child)
            }
            try gate.withLock { try requireTransactionCanContinueLocked(hooks: hooks) }
        } catch let attachmentError {
            let refused = !hooksStarted
            var compensationError: Error?
            for (offset, child) in candidates.enumerated().reversed() {
                guard offset < originalStatuses.count else { continue }
                gate.withLock {
                    unstageLocked?(child)
                    undoLocked(child)
                }
                // Detached first: a deferred compensation destructs only a
                // child with no parent (ADR-0218 rule 7).
                child._unlinkParent(ifOwnedBy: parent)
                if let error = ContainerSupport.compensateAutoConstruct(
                    child, originalStatus: originalStatuses[offset]
                ), compensationError == nil {
                    compensationError = error
                }
            }
            for transfer in transfers.reversed() { transfer.rollback() }
            if let compensationError {
                return (
                    .failure(
                        .attachmentFailed(
                            ContainerRollbackError(
                                originalError: attachmentError, compensationError: compensationError
                            ))), refused
                )
            }
            if let ownershipError = attachmentError as? ContainerOwnershipError {
                return (.failure(ownershipError), refused)
            }
            return (.failure(.attachmentFailed(attachmentError)), refused)
        }

        for transfer in transfers { transfer.commit() }
        // Admitted after the old parents' detach commits, as in `attachChild`
        // (COMP-006, spec/06 §4.3 rule 2).
        if let admitLocked {
            gate.withLock {
                for child in candidates { admitLocked(child) }
            }
        }
        publish(start)
        return (.success(()), false)
    }
}
