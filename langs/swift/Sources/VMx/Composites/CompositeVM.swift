//
// CompositeVM<VM> — homogeneous-child container with a `current`
// selection slot.
//
// See spec/06-composite-vm.md. The Swift flavor is at full library parity as
// of v3.1.0; this type covers child mutation, selection, lifecycle cascade,
// batch updates, async selection, and CollectionChanged events.
//
import Combine
import Foundation

private let compositeCurrentChangeCoordinator = NSRecursiveLock()

public struct CompositeVMOptions<Child: ComponentVMBase> {
    public var name: String?
    public var hint: String
    public var hub: MessageHubProtocol?
    public var dispatcher: Dispatcher?
    public var children: (() -> [Child])?
    public var current: (([Child]) -> Child?)?
    public var onCurrentChanged: ((Child?) -> Void)?
    public var onConstruct: (() throws -> Void)?
    public var onDestruct: (() throws -> Void)?
    public var autoConstructOnAdd: Bool
    public var asyncSelection: Bool
    /// The order in which the composite destructs and disposes its children
    /// (default `.insertion`, ADR-0161).
    public var destructOrder: ChildOrder

    public init(
        name: String? = nil,
        hint: String = "",
        hub: MessageHubProtocol? = nil,
        dispatcher: Dispatcher? = nil,
        children: (() -> [Child])? = nil,
        current: (([Child]) -> Child?)? = nil,
        onCurrentChanged: ((Child?) -> Void)? = nil,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        autoConstructOnAdd: Bool = false,
        asyncSelection: Bool = false,
        destructOrder: ChildOrder = .insertion
    ) {
        self.name = name
        self.hint = hint
        self.hub = hub
        self.dispatcher = dispatcher
        self.children = children
        self.current = current
        self.onCurrentChanged = onCurrentChanged
        self.onConstruct = onConstruct
        self.onDestruct = onDestruct
        self.autoConstructOnAdd = autoConstructOnAdd
        self.asyncSelection = asyncSelection
        self.destructOrder = destructOrder
    }
}

open class CompositeVM<Child: ComponentVMBase>:
    ComponentVMBase, ParentVM, TransactionalOwnershipParentVM, ChildDisposalObserver, _Batchable,
    SelectableVMCollection, ObservableMembershipSource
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
    /// Guards the members and `current`. The member hooks run under it.
    final var membershipGate: NSRecursiveLock { membership.gate }
    private var _current: Child?
    private let childrenFactory: (() -> [Child])?
    private let currentSelector: (([Child]) -> Child?)?
    private let onCurrentChanged: ((Child?) -> Void)?
    private var populated = false
    /// Set by CompositeVMOf: a refused projection disposes its unowned candidates (spec/06 §6, ADR-0224, ADR-0286).
    var _disposesRefusedPopulation = false
    /// Collects the children population started constructing (see `_onConstruct`).
    private var populationJoined: [ComponentVMBase]?
    private let _autoConstructOnAdd: Bool
    private let _asyncSelection: Bool
    /// The order of the destruct walk and the dispose cascade (ADR-0161).
    let destructOrder: ChildOrder
    private var disposeRequested = false
    private var disposeDeferred = false
    private var activeCurrentPublications = 0
    /// The threads that hold a current-publication lease, one entry per
    /// lease (spec/06 §4.3 rule 5); guarded by `membershipGate`.
    private var currentPublicationThreads: [UInt64] = []
    /// Children that an add, insert, replacement or population attached but
    /// has not admitted yet. They are not members for selection (spec/06
    /// §4.3 rule 2); guarded by `membershipGate`.
    private var pendingAdmissions = Set<ObjectIdentifier>()
    /// Children detached from this composite for a transfer whose commit or
    /// rollback has not run (spec/06 §4.3 rule 4); guarded by `membershipGate`.
    private var pendingTransferDetaches = 0
    /// Set once the composite's dispose hook has run. Selection is then inert,
    /// as it was before ADR-0173 (chapter 01 §4); guarded by `membershipGate`.
    private var disposeCompleted = false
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
    /// sent by this composite on `hub` (spec/01 §1.4, ADR-0142).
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
        currentSelector: (([Child]) -> Child?)? = nil,
        onCurrentChanged: ((Child?) -> Void)? = nil,
        autoConstructOnAdd: Bool = false,
        asyncSelection: Bool = false,
        destructOrder: ChildOrder = .insertion
    ) {
        self.childrenFactory = childrenFactory
        self.currentSelector = currentSelector
        self.onCurrentChanged = onCurrentChanged
        self._autoConstructOnAdd = autoConstructOnAdd
        self._asyncSelection = asyncSelection
        self.destructOrder = destructOrder
        super.init(
            name: name, hint: hint,
            hub: hub, dispatcher: dispatcher,
            onConstruct: onConstruct, onDestruct: onDestruct
        )
    }

    open override var type: ViewModelType { .composite }

    // ── ParentVM ────────────────────────────────────────────────────────

    public var supportsChildSelection: Bool { true }

    /// A read of the native `current` node (R15.1).
    public var currentChild: ComponentVMBase? {
        _tracked("current", membershipGate.withLock { _current })
    }

    /// Inside an evaluation frame it traps (R5.7, R16.7), as
    /// `deselectChild(_:)` does. Each selection call is one library mutation:
    /// untracked, and one write of `current` and both `isCurrent` nodes
    /// (R15.2).
    public func selectChild(_ vm: ComponentVMBase) {
        ReactiveLibrary.trap("selectChild(_:)")
        ReactiveLibrary.run(.mutation) {
            // Mirror C# `CanSelectComponent`: the target must be a member *and*
            // Constructed. C# throws on a violation; Swift keeps the existing
            // no-op rather than introducing an (uncatchable) trap — the
            // trap-vs-throw recoverability gap is tracked separately (ADR-0037).
            // Every other refusal of spec/06 §4.3 is a silent no-op here too, as
            // in every flavor (spec/05 §6, ADR-0188). The commit checks
            // Constructed again under its locks (#1220).
            guard vm.status == .constructed,
                let child = membershipGate.withLock({ membership.memberLocked(identicalTo: vm) })
            else { return }
            _ = _requestSelection(.selection(child, requireConstructed: true))
        }
    }

    public func deselectChild(_ vm: ComponentVMBase) {
        ReactiveLibrary.trap("deselectChild(_:)")
        ReactiveLibrary.run(.mutation) {
            guard let child = membershipGate.withLock({ _current }), child === vm else { return }
            _ = _requestSelection(.selection(nil, expectedCurrent: child))
        }
    }

    /// The dispose clear (spec/06 §4.3 rule 9, ADR-0189): `vm` published
    /// Disposed from its own `dispose()`. Clears `current` only while the
    /// child with `vm`'s ownership identity is still current, so a
    /// forwarding decorator works. It is not a selection call, so rules 3,
    /// 4 and 8 never refuse it. The composite's own dispose cascade skips
    /// it: the clear does not run while disposal of the composite is
    /// requested or deferred, or after Disposed.
    func childDisposed(_ vm: ComponentVMBase) {
        // R15.2: the clear is one write.
        ReactiveLibrary.run(.mutation) { _clearDisposedChild(vm) }
    }

    private func _clearDisposedChild(_ vm: ComponentVMBase) {
        let identity = vm._ownershipIdentity
        let caller = ThreadWaitGraph.currentThread
        let disposed = _isDisposalRequested()
        let outcome: CompositeSelectionOutcome<Child> = {
            return compositeCurrentChangeCoordinator.withLock {
                return membershipGate.withLock {
                    guard !disposed, !disposeRequested, !disposeDeferred, !disposeCompleted,
                        let current = _current, current._ownershipIdentity === identity
                    else { return .unchanged }
                    return _commitSelectionLocked(
                        .clear(expectedCurrent: current),
                        caller: caller,
                        disposed: disposed
                    )
                }
            }
        }()
        _publishSelection(outcome, to: nil)
    }

    var ownershipOwner: ComponentVMBase { self }
    // The parent of this ownership identity, including a forwarding
    // decorator's parent when only the decorator is parented (#724).
    var ownershipOwnerParent: OwnershipParentVM? { _transferOwnershipParent }

    func containsIdentity(_ vm: ComponentVMBase) -> Bool {
        membershipGate.withLock { membership.containsMemberLocked(identityOf: vm) }
    }

    func detachForTransfer(_ vm: ComponentVMBase) throws -> ParentTransfer {
        try detachForTransfer(vm, transaction: ContainerOwnershipTransaction())
    }

    func detachForTransfer(
        _ vm: ComponentVMBase,
        transaction: ContainerOwnershipTransaction
    ) throws -> ParentTransfer {
        try joinMembershipTransaction(transaction)
        let detached: (Int, Child, Bool)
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
                let child = children.remove(at: index)
                membership.indexRemove(child)
                // Uncommitted until the commit or rollback runs (spec/06 §4.3
                // rule 4).
                pendingTransferDetaches += 1
                return (index, child, _current === child)
            }
        } catch {
            endMembershipTransaction()
            throw error
        }
        let (index, child, wasCurrent) = detached
        return ParentTransfer(
            commit: {
                defer { self.endMembershipTransaction() }
                self.membershipGate.withLock {
                    self.pendingTransferDetaches -= 1
                    self._memberLeftLocked(child)
                }
                child._unlinkParent(ifOwnedBy: self)
                // Clear only while the detached child is still current: a
                // selection made after the detach stays (spec/06 §4.3 rule 6).
                if wasCurrent { self._clearDetachedCurrent(child) }
                self.emit(.removed(child, at: index))
            },
            rollback: {
                defer { self.endMembershipTransaction() }
                self.membershipGate.withLock {
                    self.pendingTransferDetaches -= 1
                    guard !self.disposeRequested else {
                        child._unlinkParent()
                        return
                    }
                    self.children.insert(child, at: Swift.min(index, self.children.count))
                    self.membership.indexAdd(child)
                    child._linkParent(self)
                }
            }
        )
    }

    // ── Public collection surface ───────────────────────────────────────
    //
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

    /// The selected child, or `nil`.
    ///
    /// The **setter traps** (`preconditionFailure`) where `setCurrent(_:)`
    /// throws: on a value that is not an admitted member of this composite
    /// or is Disposed (spec/06 §3 — `Current` must be a member; ADR-0189),
    /// on a non-`nil` value while
    /// disposal of the composite is pending, and on any value inside the
    /// caller's own uncommitted membership transaction (spec/06 §4.3). Swift
    /// property setters cannot be `throws`, so the recoverable path is
    /// `setCurrent(_:)` / `canSetCurrent(_:)` (spec/06-composite-vm.md §4.3; ADR-0053, ADR-0009).
    /// The trapping setter is retained (not deprecated) for ergonomic binding
    /// of an already-validated member — assigning a known child or `nil` is
    /// the common case and never traps.
    /// A native node: a read inside a frame is tracked (R15.1). Inside an
    /// evaluation frame an assignment traps (R5.7, R16.7).
    public var current: Child? {
        get { _tracked("current", membershipGate.withLock { _current }) }
        set { _setCurrent(newValue) }
    }

    /// Pre-flight predicate for `setCurrent(_:)` / the `current` setter: returns
    /// `true` iff the assignment would not be refused now. `nil` is refused
    /// only inside the caller's own uncommitted membership transaction; a
    /// child must also be an admitted member that is not Disposed while no
    /// disposal of the composite is pending (spec/06 §3, §4.3, ADR-0173,
    /// ADR-0189). After Disposed an assignment of a member or `nil` is an
    /// inert no-op, not a refusal, so the predicate returns `true` for it.
    /// While the composite is Destructing, a child assignment changes
    /// nothing, so the predicate returns `false` for it (ADR-0188).
    public func canSetCurrent(_ value: Child?) -> Bool {
        switch _commitSelection(.selection(value, mode: .validate)) {
        case .refused, .ignored: return false
        case .inert, .committed, .unchanged: return true
        }
    }

    /// Throwing, catchable alternative to the `current` property setter
    /// (spec/06-composite-vm.md §4.3; ADR-0053). Throws `CompositeMembershipError` where the
    /// property setter traps: on a non-member, unadmitted or Disposed child,
    /// on a child
    /// while disposal of the composite is pending, and inside the caller's
    /// own uncommitted membership transaction (spec/06 §4.3). Another thread's
    /// membership transaction never makes it fail or wait (ADR-0173).
    public func setCurrent(_ value: Child?) throws {
        try ReactiveLibrary.refuse("setCurrent(_:)")
        let refusal = ReactiveLibrary.run(.mutation) { _requestSelection(.selection(value)) }
        if let refusal {
            throw CompositeMembershipError(
                memberName: value?.name ?? "<nil>", compositeName: name, reason: refusal
            )
        }
    }

    /// Pre-flight predicate for `selectComponent(_:)`: returns `true` iff
    /// `selectComponent(vm)` would select `vm` now: `vm` is an admitted member
    /// and Constructed, no disposal of the composite is pending, the
    /// composite is not Destructing, and the caller is not inside its own
    /// uncommitted membership transaction (spec/06 §3.1, ADR-0173,
    /// ADR-0188).
    ///
    /// This is distinct from `canSetCurrent(_:)`, which has no Constructed
    /// gate (spec/06 §3.1). Swift throws catchably (ADR-0053) where C#
    /// surfaces `InvalidOperationException`.
    public func canSelectComponent(_ vm: Child) -> Bool {
        guard vm.status == .constructed else { return false }
        switch _commitSelection(.selection(vm, requireConstructed: true, mode: .validate)) {
        case .committed, .unchanged: return true
        case .refused, .inert, .ignored: return false
        }
    }

    /// Selects `vm` as the current child, throwing `CompositeMembershipError`
    /// if `canSelectComponent(vm)` returns `false` (spec/06 §3.1 / COMP-008).
    /// The one exception: while the composite is Destructing, a selection
    /// that only spec/06 §4.3 rule 8 refuses changes nothing and throws
    /// nothing (ADR-0188).
    ///
    /// Swift convergence of the C#/TypeScript `selectComponent` throwing path
    /// (ADR-0053): catchable throw rather than a trap, unlike the `current`
    /// property setter which cannot be `throws` in Swift.
    public func selectComponent(_ vm: Child) throws {
        try ReactiveLibrary.refuse("selectComponent(_:)")
        let refusal = ReactiveLibrary.run(.mutation) { () -> CompositeSelectionRefusal? in
            guard vm.status == .constructed else { return .notConstructed }
            // The commit checks Constructed again under its locks, so a destruct
            // on another thread after this check cannot pass it (#1220).
            return _requestSelection(.selection(vm, requireConstructed: true))
        }
        if let refusal {
            throw CompositeMembershipError(
                memberName: vm.name, compositeName: name, reason: refusal)
        }
    }

    /// Deselects `vm`, clearing the current slot, throwing
    /// `CompositeMembershipError` if `vm` is not the current selection
    /// (spec/06 §3.1 / COMP-011) or the caller is inside its own uncommitted
    /// membership transaction (spec/06 §4.3).
    ///
    /// Swift convergence of the C#/TypeScript `deselectComponent` throwing path
    /// (ADR-0053): catchable throw rather than a trap.
    public func deselectComponent(_ vm: Child) throws {
        try ReactiveLibrary.refuse("deselectComponent(_:)")
        let refusal = ReactiveLibrary.run(.mutation) {
            _requestSelection(.selection(nil, expectedCurrent: vm))
        }
        if let refusal {
            throw CompositeMembershipError(
                memberName: vm.name, compositeName: name, reason: refusal)
        }
    }

    public func add(_ child: Child) {
        if case .failure(let error) = addResult(child) {
            assertionFailure("CompositeVM.add failed — \(error)")
        }
    }

    /// Inside an evaluation frame it traps (R5.7, R16.7), as every
    /// membership mutation that cannot throw does; `move` throws. A mutation
    /// is one write of the native nodes it commits (R15.2).
    @discardableResult
    public func addResult(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        ReactiveLibrary.trap("addResult(_:)")
        // R4.2 c: after the membership transaction, an attached child of an
        // activated composite is activated.
        return ReactiveLibrary.run(membershipMutation) {
            _activateAttached([child], after: addAttached(child))
        }
    }

    private func addAttached(_ child: Child) -> Result<Void, ContainerOwnershipError> {
        membership.attachChild(
            child,
            parent: self,
            container: self,
            starts: lateStarts,
            autoConstructOnAdd: _autoConstructOnAdd,
            hooks: membershipHooks,
            indexCheck: { nil },
            placeLocked: {
                children.append(child)
                membership.indexAdd(child)
                child._linkParent(self)
                return children.count - 1
            },
            undoLocked: { removeAttachedLocked($0) },
            stageLocked: { _ = self.pendingAdmissions.insert(ObjectIdentifier($0)) },
            unstageLocked: { _ = self.pendingAdmissions.remove(ObjectIdentifier($0)) },
            admitLocked: { self.admitMemberLocked($0) },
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
            parent: self,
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
                child._linkParent(self)
                return index
            },
            undoLocked: { removeAttachedLocked($0) },
            stageLocked: { _ = self.pendingAdmissions.insert(ObjectIdentifier($0)) },
            unstageLocked: { _ = self.pendingAdmissions.remove(ObjectIdentifier($0)) },
            admitLocked: { self.admitMemberLocked($0) },
            publish: { placed in
                emit(.added(child, at: placed))
            }
        )
    }

    public func remove(_ child: Child) -> Bool {
        ReactiveLibrary.trap("remove(_:)")
        return (try? _removeReporting(child)) ?? false
    }

    /// `remove(_:)` that throws the `ContainerOwnershipError` of a refusal.
    final func _removeReporting(_ child: Child) throws -> Bool {
        try ReactiveLibrary.run(membershipMutation) { try removeMember(child) }
    }

    private func removeMember(_ child: Child) throws -> Bool {
        _ = try beginMembershipTransaction()
        defer { endMembershipTransaction() }
        let removed = _detachClearingCurrent { () -> ((Child, Int), Child?)? in
            guard let index = children.firstIndex(where: { $0 === child }),
                !_lostKeyLocked(child)
            else { return nil }
            let item = children.remove(at: index)
            membership.indexRemove(item)
            item._unlinkParent(ifOwnedBy: self)
            _memberLeftLocked(item)
            return ((item, index), item)
        }
        guard let ((item, index), clear) = removed else { return false }
        _publishSelection(clear, to: nil)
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
        let removal = _detachClearingCurrent { () -> (Child, Child?)? in
            let removed = children.remove(at: index)
            membership.indexRemove(removed)
            removed._unlinkParent(ifOwnedBy: self)
            _memberLeftLocked(removed)
            return (removed, removed)
        }
        guard let (item, clear) = removal else { return .success(()) }
        _publishSelection(clear, to: nil)
        // Emit AFTER the child has been removed and parent cleared.
        emit(.removed(item, at: index))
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
            parent: self,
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
                // `old` keeps this composite as its parent until the commit, which
                // frees it and clears `current` in one locked section. Until then no
                // other container can adopt it while it is still current here
                // (COMP-006), and a rollback can always put it back (#1219).
                let old = children[index]
                replaced = old
                children[index] = child
                membership.indexRemove(old)
                membership.indexAdd(child)
                child._linkParent(self)
                return index
            },
            undoLocked: { member in
                if let attached = children.firstIndex(where: { $0 === member }), let old = replaced
                {
                    membership.indexRemove(children[attached])
                    children[attached] = old
                    membership.indexAdd(old)
                }
            },
            stageLocked: { _ = self.pendingAdmissions.insert(ObjectIdentifier($0)) },
            unstageLocked: { _ = self.pendingAdmissions.remove(ObjectIdentifier($0)) },
            admitLocked: { self.admitMemberLocked($0) },
            publish: { placed in
                if let old = replaced {
                    // Free `old` and clear `current` in one section, as removeAt does.
                    let detached = _detachClearingCurrent { () -> (Void, Child?)? in
                        old._unlinkParent(ifOwnedBy: self)
                        _memberLeftLocked(old)
                        return ((), old)
                    }
                    if let (_, clear) = detached { _publishSelection(clear, to: nil) }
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
        let cleared = _detachClearingCurrent { () -> (Bool, Child?)? in
            let previous = _current
            let removedAny = !children.isEmpty
            for child in children {
                child._unlinkParent(ifOwnedBy: self)
                _memberLeftLocked(child)
            }
            children.removeAll()
            membership.indexClear()
            return (removedAny, previous)
        }
        guard let (removedAny, clear) = cleared else { return }
        _publishSelection(clear, to: nil)
        if removedAny { emit(.reset()) }
    }

    public func move(from fromIndex: Int, to toIndex: Int) throws {
        try ReactiveLibrary.refuse("move(from:to:)")
        try ReactiveLibrary.run(membershipMutation) { try moveMember(from: fromIndex, to: toIndex) }
    }

    private func moveMember(from fromIndex: Int, to toIndex: Int) throws {
        // Opens the membership transaction before the first change and ends it
        // after the publication (ADR-0264). A composite whose disposal is requested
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
    /// `ContainerSupport.deliverCollectionChanged`). A disposed composite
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

    // ── Lifecycle overrides ─────────────────────────────────────────────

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
        if !populated {
            if let factory = childrenFactory {
                populationJoined = []
                defer {
                    joined = populationJoined ?? []
                    populationJoined = nil
                }
                try attachPopulation(factory()).get()
            }
            populated = true
        }
        // A child's throwing `construct()` (ADR-0053) propagates up through this
        // hook to the composite's originating `construct()` call. Snapshot first
        // so the lifecycle iteration is stable; membership mutations attempted
        // from population hooks are rejected until the transaction completes.
        // A background child defers the composite's Constructed status (and the
        // selector) until every child has reached Constructed (spec/02 §6).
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
        ) { [self] in
            // The selector reads the live membership, so it can pick a late
            // child. The assignment makes a pick that is not an admitted
            // member a silent no-op (spec/06 §3.2, ADR-0218 rule 2).
            if let selector = currentSelector, let initial = selector(self.snapshot()) {
                _assignInitialCurrent(initial)
            }
        }
    }

    /// Whether `child` is in `children` now; the construct walk counts
    /// members only (spec/06 §5.1, ADR-0186).
    private func isMember(_ child: ComponentVMBase) -> Bool {
        membershipGate.withLock { membership.memberLocked(identicalTo: child) != nil }
    }

    /// Attaches a factory population. A CompositeVMOf refusal before the first
    /// child hook disposes the candidates nobody owns (spec/06 §6, ADR-0224,
    /// ADR-0286); a failure after a hook starts rolls back and disposes nothing.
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
            parent: self,
            hooks: membershipHooks,
            startCount: { children.count },
            placeLocked: { placed in
                for child in placed {
                    children.append(child)
                    membership.indexAdd(child)
                    child._linkParent(self)
                    // Staged: not a member for selection until admitted
                    // (spec/06 §4.3 rule 2).
                    _ = pendingAdmissions.insert(ObjectIdentifier(child))
                }
            },
            undoLocked: { removeAttachedLocked($0) },
            unstageLocked: { _ = self.pendingAdmissions.remove(ObjectIdentifier($0)) },
            admitLocked: { self.admitMemberLocked($0) },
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
        if attachment.refused && _disposesRefusedPopulation {
            disposeUnownedCandidates(parent: self, candidates.map { $0 as ComponentVMBase })
        }
        // R4.2 c: a population that committed is activated with the composite.
        return _activateAttached(candidates, after: attachment.result)
    }

    open override func _onDestruct() throws {
        // The destruct clear (spec/06 §5, ADR-0173 rule 8): synchronous, with
        // no membership transaction and no wait, under the publication lease.
        // It is never refused or skipped, so COMP-005 holds also inside the
        // composite's own transaction, while another thread holds one and
        // while disposal is deferred.
        _clearCurrentForDestruct()
        // `destructOrder` orders the walk and its waits (ADR-0161).
        let snapshot = destructOrder.arrange(snapshot())
        try _transitionContainerChildren(snapshot, construct: false) {
            try super._onDestruct()
        }
    }

    /// Completes `collectionChanged` once the container is disposed, as the
    /// other flavors do, so derived views and sinks observe termination.
    open override func _onDispose() {
        membershipGate.withLock { disposeCompleted = true }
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
                // A thread that holds a current-publication lease defers
                // before any wait for a foreign transaction (spec/06 §4.3
                // rule 5): it would otherwise wait inside its own callback.
                if currentPublicationThreads.contains(caller) {
                    disposeDeferred = true
                    return true
                }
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
                if activeCurrentPublications > 0 {
                    disposeDeferred = true
                    return true
                }
                // Admit the disposal. A deferral stays set until here, so no
                // transaction and no non-null selection slips in between.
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

    // ── Builder entrypoint ──────────────────────────────────────────────

    public static func builder() -> CompositeVMBuilder<Child> {
        CompositeVMBuilder<Child>()
    }

    public static func create(_ options: CompositeVMOptions<Child>) throws -> CompositeVM<Child> {
        var b = CompositeVM<Child>.builder()
            .hint(options.hint)
            .autoConstructOnAdd(options.autoConstructOnAdd)
            .asyncSelection(options.asyncSelection)
            .destructOrder(options.destructOrder)
        if let name = options.name { b = b.name(name) }
        if let hub = options.hub { b = b._optionHub(hub) }
        if let dispatcher = options.dispatcher { b = b._optionDispatcher(dispatcher) }
        if let children = options.children { b = b.children(children) }
        if let current = options.current { b = b.current(current) }
        if let onCurrentChanged = options.onCurrentChanged {
            b = b.onCurrentChanged(onCurrentChanged)
        }
        if let onConstruct = options.onConstruct { b = b.onConstruct(onConstruct) }
        if let onDestruct = options.onDestruct { b = b.onDestruct(onDestruct) }
        return try b.build()
    }

    // ── Internal ────────────────────────────────────────────────────────

    /// The composite's container state for the membership unit: the disposal
    /// checks, the Current publication gate of a deferred disposal (spec/06 §4.3
    /// rule 5), and the collection-change delivery.
    private var membershipHooks: MembershipHooks {
        MembershipHooks(
            disposalPending: { self.disposeRequested || self.disposeDeferred },
            deferredDisposalRuns: { self.disposeDeferred && self.activeCurrentPublications == 0 },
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

    /// The construct walk's assignment of the selector's pick (spec/06 §3.2,
    /// COMP-025, ADR-0165, ADR-0173). Hooks run during the walk, and a
    /// deferred walk resumes on the settling thread, so the pick is checked
    /// against committed membership: a pick that has left or is not admitted
    /// yet is a silent no-op (#705), and so is the assignment while disposal
    /// is pending or inside the caller's own uncommitted membership
    /// transaction. It opens no transaction, never waits for another
    /// thread's transaction, and is synchronous also with `asyncSelection`
    /// (#1150).
    private func _assignInitialCurrent(_ initial: Child) {
        _ = _applySelection(.selection(initial))
    }

    /// The destruct clear (spec/06 §5, ADR-0173 rule 8). It is not a
    /// selection call: no refusal applies, and it never waits or is skipped
    /// (#1201).
    private func _clearCurrentForDestruct() {
        // Nothing to clear: skip the shared coordination lane, as before.
        guard membershipGate.withLock({ _current != nil }) else { return }
        _ = _applySelection(.clear())
    }

    /// The clear that a detach commits: only while `detached` is still
    /// current, so a selection made after the detach stays (spec/06 §4.3
    /// rule 6).
    private func _clearDetachedCurrent(_ detached: Child) {
        guard membershipGate.withLock({ _current === detached }) else { return }
        _ = _applySelection(.clear(expectedCurrent: detached))
    }

    private func _setCurrent(_ value: Child?) {
        ReactiveLibrary.trap("current assignment")
        // A refusal is a programmer error reachable only via the (non-throwing)
        // `current` property setter; `setCurrent(_:)` throws a catchable
        // `CompositeMembershipError` for the same refusals (VMX-026 /
        // ADR-0053). The trap remains for the property setter, which Swift
        // cannot make `throws` (ADR-0009).
        if let refusal = ReactiveLibrary.run(.mutation, { _requestSelection(.selection(value)) }) {
            preconditionFailure(
                "Cannot set current to '\(value?.name ?? "<nil>")': "
                    + CompositeMembershipError.explanation(for: refusal)
                    + " Use setCurrent(_:)/canSetCurrent(_:) for a catchable check."
            )
        }
    }

    /// A selection call (spec/06 §4.3): the setter, `selectComponent`,
    /// `deselectComponent` and the child `select`/`deselect` paths. A
    /// non-`nil` `expectedCurrent` makes it a deselection of that child.
    /// Returns the refusal; the caller reports it through its own channel.
    ///
    /// With `asyncSelection` the call validates now (rules 2-4), then
    /// schedules the change on the foreground dispatcher and returns; the
    /// delivery validates again and a delivery that is no longer valid is a
    /// silent no-op (COMP-010, spec/06 §4.3 rule 7).
    private func _requestSelection(
        _ request: CompositeSelectionRequest<Child>
    ) -> CompositeSelectionRefusal? {
        guard _asyncSelection else {
            if case .refused(let refusal) = _applySelection(request) {
                return refusal
            }
            return nil
        }
        switch _commitSelection(request.validationForm) {
        case .refused(let refusal): return refusal
        case .inert, .ignored: return nil
        case .committed, .unchanged: break
        }
        dispatcher.scheduleForeground { [weak self] in
            _ = self?._applySelection(request)
        }
        return nil
    }

    /// Commits a selection path (`_commitSelection`) and, when it changed
    /// `Current`, publishes it under the current-publication lease.
    /// A selection change is one write of `current` and both `isCurrent`
    /// nodes, which `_commitSelectionLocked` commits (R15.2).
    @discardableResult
    private func _applySelection(
        _ request: CompositeSelectionRequest<Child>
    ) -> CompositeSelectionOutcome<Child> {
        ReactiveLibrary.run(.mutation) {
            let outcome = _commitSelection(request)
            _publishSelection(outcome, to: request.value)
            return outcome
        }
    }

    /// Validates and commits `Current` and both current flags under the
    /// shared coordination lane, then `membershipGate` (spec/06 §4.3 rule 1).
    /// It opens, joins and waits for no membership transaction, and waits only
    /// for those two locks, which no consumer code holds. A commit takes a
    /// current-publication lease that `_finishCurrentChange` ends.
    private func _commitSelection(
        _ request: CompositeSelectionRequest<Child>
    ) -> CompositeSelectionOutcome<Child> {
        let caller = ThreadWaitGraph.currentThread
        // Read before the lane: the base lifecycle lock is never taken under
        // this composite's gate.
        let disposed = _isDisposalRequested()
        return compositeCurrentChangeCoordinator.withLock {
            return membershipGate.withLock {
                _commitSelectionLocked(request, caller: caller, disposed: disposed)
            }
        }
    }

    /// The body of `_commitSelection`: validates `request` in the order below
    /// and commits it. Call with the coordination lane and `membershipGate`
    /// held. `caller` is the calling thread, and `disposed` is read from the
    /// base lifecycle state before the locks.
    ///
    /// The spec/06 §4.3 rules that apply to each origin:
    ///
    /// - Selection call (`.selectionCall`): rules 2, 3, 4 and 8. Rule 4 covers
    ///   the setter, `select_component`, `deselect_component`, the child
    ///   `select` and `deselect` paths, the asynchronous delivery and the
    ///   construct walk's assignment, which spec/06 §4.3 counts as selection
    ///   paths. `requireConstructed` (`selectComponent` and the child `select`
    ///   path) adds the Constructed check of §3.1, made again under the locks
    ///   so a concurrent destruct cannot pass a check made before them (#1220).
    ///   `expectedCurrent` makes a deselection (§3.1) apply only while that
    ///   child is current. After Disposed the call is inert (chapter 01 §4).
    ///   Rule 7 makes the asynchronous delivery validate again.
    /// - Clear (`.clear`): `expectedCurrent` is the detach clear (rule 6) or
    ///   the child-dispose clear (rule 9). Rules 2, 3 and 8 refuse only a
    ///   non-`nil` value, and rule 4 covers only selection calls, so only the
    ///   `expectedCurrent` check can stop a clear. The dispose clear's own skip
    ///   while disposal is pending or after Disposed is the guard in
    ///   `childDisposed`, not here. The destruct clear passes no
    ///   `expectedCurrent`, so nothing refuses it (spec/06 §5, ADR-0173 rule 8),
    ///   as in C# and Python. A clear always sets `Current` to `nil`.
    /// - Both origins: rule 1 (the coordination lane, then `membershipGate`,
    ///   with no membership transaction) and rule 5 (the commit takes a
    ///   current-publication lease that `_finishCurrentChange` ends).
    ///
    /// A Disposed child is not a member for selection (rule 2, ADR-0189).
    /// Rule 3 applies before rule 2 for a non-`nil` value (ADR-0217): while
    /// disposal is requested or deferred, a non-member or a Disposed child
    /// gets `.disposing`. After Disposed, a non-member gets `.disposing` too,
    /// and a member selection stays `.inert`. While the composite is
    /// Destructing, a non-`nil` value that the other rules admit is `.ignored`
    /// (rule 8, ADR-0188). The composite's status is read under the gate, as
    /// `registerLateStartLocked` and the construct seal do. The status is
    /// Destructing before the destruct clear runs, so no selection commits
    /// after that clear.
    private func _commitSelectionLocked(
        _ request: CompositeSelectionRequest<Child>,
        caller: UInt64,
        disposed: Bool
    ) -> CompositeSelectionOutcome<Child> {
        let value = request.value
        let expectedCurrent = request.expectedCurrent
        let selectionCall = request.isSelectionCall
        let requireConstructed = request.requiresConstructed
        let validateOnly = request.validatesOnly
        if selectionCall, let value, _lostKeyLocked(value) { return .ignored }
        if selectionCall && ownsUncommittedTransactionLocked(caller) {
            return .refused(.transactionInProgress)
        }
        // Rule 3 before rule 2 (ADR-0217): while disposal of the composite is
        // requested or deferred, and after Disposed, a non-member gets the
        // disposal refusal, as in the other flavors.
        if let value, !isAdmittedMemberLocked(value) {
            let disposal = disposeRequested || disposeDeferred || disposed || disposeCompleted
            return .refused(disposal ? .disposing : .nonMember)
        }
        // The child's lifecycle lock nests under the gate, as in
        // `_commitIsCurrent`.
        if requireConstructed, let value, value.status != .constructed {
            return .refused(.notConstructed)
        }
        if let expectedCurrent, _current !== expectedCurrent { return .refused(.notCurrent) }
        if selectionCall && (disposed || disposeCompleted) { return .inert }
        if value != nil && (disposeRequested || disposeDeferred) {
            return .refused(.disposing)
        }
        // The child's lifecycle lock nests under the gate, as above.
        if let value, value.status == .disposed { return .refused(.nonMember) }
        if value != nil && status == .destructing { return .ignored }
        if validateOnly || _current === value { return .unchanged }
        let previous = _current
        _current = value
        _currentCommittedLocked(value)
        // R15.2: `current` and both `isCurrent` nodes commit here, together;
        // `_finishCurrentChange` only delivers.
        _commitNative(["current"])
        let previousChanged = previous?._commitIsCurrent(false) ?? false
        let valueChanged = value?._commitIsCurrent(true) ?? false
        activeCurrentPublications += 1
        currentPublicationThreads.append(caller)
        return .committed(previous, previousChanged, valueChanged)
    }

    /// Detaches children in `detach` under the coordination lane and
    /// `membershipGate` and, when `detach` returns the child that is current,
    /// commits the detach clear in the same section. No other composite can
    /// adopt and select that child between the detach and the clear, so the
    /// clear never resets the flag of a child that is current elsewhere
    /// (COMP-006, spec/06 §4.3 rule 6). The caller publishes the returned
    /// outcome with `_publishSelection` after the section.
    private func _detachClearingCurrent<T>(
        _ detach: () -> (T, Child?)?
    ) -> (T, CompositeSelectionOutcome<Child>)? {
        let caller = ThreadWaitGraph.currentThread
        let disposed = _isDisposalRequested()
        return compositeCurrentChangeCoordinator.withLock {
            return membershipGate.withLock {
                guard let (result, detachedCurrent) = detach() else { return nil }
                guard let detachedCurrent, _current === detachedCurrent else {
                    return (result, .unchanged)
                }
                return (
                    result,
                    _commitSelectionLocked(
                        .clear(expectedCurrent: detachedCurrent),
                        caller: caller,
                        disposed: disposed
                    )
                )
            }
        }
    }

    /// Publishes a committed `outcome` (`value` is the new `Current`).
    private func _publishSelection(_ outcome: CompositeSelectionOutcome<Child>, to value: Child?) {
        if case .committed(let previous, let previousFlagChanged, let valueFlagChanged) = outcome {
            _finishCurrentChange(
                from: previous,
                to: value,
                previousFlagChanged: previousFlagChanged,
                valueFlagChanged: valueFlagChanged
            )
        }
    }

    /// A member that its add, insert, replacement or population has admitted
    /// (spec/06 §4.3 rule 2). Call under `membershipGate`.
    private func isAdmittedMemberLocked(_ value: Child) -> Bool {
        membership.memberLocked(identicalTo: value) != nil
            && !pendingAdmissions.contains(ObjectIdentifier(value))
    }

    /// Admits an attached child (spec/06 §4.3 rule 2). Call under
    /// `membershipGate`.
    private func admitMemberLocked(_ child: Child) {
        pendingAdmissions.remove(ObjectIdentifier(child))
        _memberAdmittedLocked(child)
    }

    // The member hooks of `KeyedCompositeVM`. Each one runs under
    // `membershipGate`, in the section that commits the change and before
    // anything publishes it. It must not call back.

    /// An add, insert, replacement or population admitted `child`.
    func _memberAdmittedLocked(_ child: Child) {}

    /// `child` left for good. The rollback of a failed change is no leave.
    func _memberLeftLocked(_ child: Child) {}

    /// `current` is now `value`.
    func _currentCommittedLocked(_ value: Child?) {}

    /// Whether the running call of a `KeyedCompositeVM` must not select or
    /// remove `child`, because the child lost its key after the call found it.
    /// The section that commits the change asks first.
    func _lostKeyLocked(_ child: Child) -> Bool { false }

    /// The undo of an add or an insert: removes `child` from the children, if it
    /// is still attached. Call under `membershipGate`.
    private func removeAttachedLocked(_ child: Child) {
        if let attached = children.firstIndex(where: { $0 === child }) {
            membership.indexRemove(children.remove(at: attached))
        }
    }

    /// True while `caller` owns this composite's membership transaction and
    /// its rollback could still undo a staged change: a child attached but not
    /// admitted, a staged population, or a child detached for a transfer
    /// whose commit has not run (spec/06 §4.3 rule 4). Call under
    /// `membershipGate`.
    private func ownsUncommittedTransactionLocked(_ caller: UInt64) -> Bool {
        membership.isActive
            && membership.owner == caller
            && (!pendingAdmissions.isEmpty || pendingTransferDetaches > 0)
    }

    private func _finishCurrentChange(
        from previous: Child?,
        to value: Child?,
        previousFlagChanged: Bool,
        valueFlagChanged: Bool
    ) {
        defer { _endCurrentPublication() }

        // COMP-006: the flag is committed atomically with the current slot, but
        // its admitted notification remains foreground-dispatched.
        if let prev = previous, previousFlagChanged {
            dispatcher.scheduleForeground { [weak prev] in
                guard let prev else { return }
                prev._publishIsCurrent()
            }
        }
        if valueFlagChanged { value?._publishIsCurrent() }

        _notifyPropertyChanged("current")
        onCurrentChanged?(value)
    }

    /// Ends a current-publication lease. A deferred disposal starts when the
    /// last lease ends and no membership transaction is open (spec/06 §4.3
    /// rule 5); `dispose()` clears the deferral when it admits it.
    private func _endCurrentPublication() {
        let caller = ThreadWaitGraph.currentThread
        var shouldDispose = false
        membershipGate.withLock {
            precondition(activeCurrentPublications > 0)
            activeCurrentPublications -= 1
            if let lease = currentPublicationThreads.lastIndex(of: caller) {
                currentPublicationThreads.remove(at: lease)
            }
            shouldDispose =
                activeCurrentPublications == 0
                && !membership.isActive
                && disposeDeferred
        }
        if shouldDispose { dispose() }
    }
}

/// Why `CompositeVM` refused a selection (spec/06 §3, §4.3, ADR-0173).
enum CompositeSelectionRefusal {
    /// Not an admitted member (rule 2).
    case nonMember
    /// `selectComponent` or the child `select` path on a child that is not
    /// Constructed (spec/06 §3.1).
    case notConstructed
    /// A deselection of a child that is not current (spec/06 §3.1).
    case notCurrent
    /// A non-`nil` selection while disposal is pending (rule 3).
    case disposing
    /// Inside the caller's own uncommitted membership transaction (rule 4).
    case transactionInProgress
    /// `FilteredCompositeVM.setCurrentResult(_:)` on an item that is not
    /// visible in the projection (ADR-0217).
    case notVisible
}

/// The result of one validation or commit of a selection path.
enum CompositeSelectionOutcome<Child> {
    /// `Current` changed; the payload is the previous child and whether each
    /// current flag changed. The caller publishes under the lease it holds.
    case committed(Child?, Bool, Bool)
    /// Valid, and nothing to change (or validation only).
    case unchanged
    /// The composite is disposed: the call has no effect (chapter 01 §4).
    case inert
    /// A non-`nil` selection while the composite is Destructing: the call
    /// changes nothing and raises nothing (spec/06 §4.3 rule 8, ADR-0188).
    case ignored
    case refused(CompositeSelectionRefusal)
}

/// One request to change `Current` (spec/06 §4.3), passed to the selection
/// functions of `CompositeVM`. The origin carries the validate-or-commit mode
/// and `requireConstructed` only for a selection call, so a clear cannot
/// validate only or require a Constructed child. Build a clear with `clear`,
/// which always commits `nil`, and a selection path with `selection`.
private struct CompositeSelectionRequest<Child> {
    /// For a selection call: `validate` checks the rules and changes nothing,
    /// and `commit` checks them and commits `Current`.
    enum Mode {
        case validate
        case commit
    }

    /// Where the change starts.
    enum Origin {
        /// A selection call, or a selection path that rule 4 covers: the
        /// setter, `select_component`, `deselect_component`, the child
        /// `select` and `deselect` paths, the asynchronous delivery and the
        /// construct walk's assignment.
        case selectionCall(requireConstructed: Bool, mode: Mode)
        /// The destruct clear, a detach clear or a child-dispose clear.
        case clear
    }

    let origin: Origin
    /// The new `Current`. Always `nil` for a clear.
    let value: Child?
    /// The change applies only while this child is current.
    let expectedCurrent: Child?

    private init(origin: Origin, value: Child?, expectedCurrent: Child?) {
        self.origin = origin
        self.value = value
        self.expectedCurrent = expectedCurrent
    }

    /// A selection path of spec/06 §4.3. `expectedCurrent` makes it a
    /// deselection of that child (§3.1).
    static func selection(
        _ value: Child?,
        requireConstructed: Bool = false,
        expectedCurrent: Child? = nil,
        mode: Mode = .commit
    ) -> CompositeSelectionRequest {
        CompositeSelectionRequest(
            origin: .selectionCall(requireConstructed: requireConstructed, mode: mode),
            value: value,
            expectedCurrent: expectedCurrent
        )
    }

    /// A clear of `Current`, which commits `nil`.
    static func clear(expectedCurrent: Child? = nil) -> CompositeSelectionRequest {
        CompositeSelectionRequest(origin: .clear, value: nil, expectedCurrent: expectedCurrent)
    }

    var isSelectionCall: Bool {
        switch origin {
        case .selectionCall: return true
        case .clear: return false
        }
    }

    var requiresConstructed: Bool {
        if case .selectionCall(let requireConstructed, _) = origin { return requireConstructed }
        return false
    }

    var validatesOnly: Bool {
        if case .selectionCall(_, let mode) = origin { return mode == .validate }
        return false
    }

    /// The validate-only form of a selection call, used for the synchronous
    /// pre-check of an asynchronous selection (rules 2 to 4 at call time).
    var validationForm: CompositeSelectionRequest {
        guard case .selectionCall(let requireConstructed, _) = origin else {
            preconditionFailure("Only a selection call is validated before it is scheduled.")
        }
        return CompositeSelectionRequest(
            origin: .selectionCall(requireConstructed: requireConstructed, mode: .validate),
            value: value,
            expectedCurrent: expectedCurrent
        )
    }
}

/// Thrown by `CompositeVM.setCurrent(_:)` when the argument is not a member of
/// the composite's children (spec/06 §3.1 — `Current` must be a member; cf.
/// `COMP-009`). This is the Swift convergence (ADR-0053) of the
/// non-child `Current` assignment that C# surfaces as `InvalidOperationException`
/// and Python/TypeScript as a thrown error. The non-throwing `current` property
/// setter traps instead, because Swift setters cannot be `throws`.
///
/// It is also the catchable channel for the other selection refusals of
/// spec/06 §4.3 (ADR-0173): a child while disposal of the composite is
/// pending, and any selection call inside the caller's own uncommitted
/// membership transaction. `description` names the reason.
public struct CompositeMembershipError: Error, CustomStringConvertible {
    public let memberName: String
    public let compositeName: String
    let reason: CompositeSelectionRefusal

    public init(memberName: String, compositeName: String) {
        self.init(memberName: memberName, compositeName: compositeName, reason: .nonMember)
    }

    init(memberName: String, compositeName: String, reason: CompositeSelectionRefusal) {
        self.memberName = memberName
        self.compositeName = compositeName
        self.reason = reason
    }

    public var description: String {
        "Cannot set current to '\(memberName)' in composite '\(compositeName)': "
            + Self.explanation(for: reason)
    }

    static func explanation(for reason: CompositeSelectionRefusal) -> String {
        switch reason {
        case .nonMember: return "not an admitted child of the composite."
        case .notConstructed: return "the child is not Constructed."
        case .notCurrent: return "not the current child of the composite."
        case .disposing: return "disposal of the composite is in progress."
        case .transactionInProgress:
            return "a membership transaction is in progress on this thread."
        case .notVisible: return "not a visible item of the filtered projection."
        }
    }
}

extension CompositeMembershipError: LocalizedError {
    public var errorDescription: String? { description }
}
