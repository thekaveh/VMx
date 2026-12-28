//
// ComponentVMBase — open base class for every VMx viewmodel.
//
// Manages:
// - The five-state lifecycle (`construct`, `destruct`, `reconstruct`,
//   `dispose`) with transition validation matching the
//   `lifecycle-transitions.json` fixture.
// - Hub publishing (`ConstructionStatusChangedMessage`,
//   `PropertyChangedMessage`).
// - The five built-in commands (`select`, `deselect`, `selectNext`,
//   `selectPrevious`, `reconstruct`).
// - Parent/child selection delegation hooks.
//
// See spec/05-component-vm.md and spec/02-lifecycle.md.
//
import Combine
import Foundation

open class ComponentVMBase {
    // ── Identity ────────────────────────────────────────────────────────

    public let name: String
    public let hint: String

    /// Subclasses override to declare their kind. Defaults to `.component`.
    open var type: ViewModelType { .component }

    // ── Services ────────────────────────────────────────────────────────

    /// Injected hub. `public` (read-only) so subclasses — including consumer
    /// subclasses in another module — can publish messages on it. Swift has no
    /// `protected`; `internal` would not cross the module boundary, so the
    /// cross-module-subclassing surface (hub / dispatcher / raise) is `public`.
    public let hub: MessageHubProtocol
    /// Injected dispatcher (read-only `public` for the same cross-module reason).
    public let dispatcher: Dispatcher

    private let onConstructCb: (() throws -> Void)?
    private let onDestructCb: (() throws -> Void)?
    private let background: Bool

    // ── State ───────────────────────────────────────────────────────────

    private var _status: ConstructionStatus = .destructed
    private var inFlight = false
    private var transitionGeneration: UInt64 = 0
    private var disposalRequested = false
    private var _isCurrent = false

    /// Protects lifecycle state, transition admission, publication ordering,
    /// property-publication leases, selection state, and owned resources. User
    /// callbacks are never invoked while this lock is held. Status mutations
    /// enqueue immutable records under the lock; an ordered handoff lane then
    /// publishes each committed record in full.
    private let lifecycleLock = NSRecursiveLock()

    /// Guards every `walkTarget` (ADR-0255). A leaf lock: no lifecycle lock is
    /// taken while it is held.
    private static let walkTargetLock = NSLock()
    /// The view-model that this VM's child-transition walk is starting or
    /// joining, by identity (ADR-0255). Read and written under `walkTargetLock`.
    private var walkTarget: ComponentVMBase?

    /// Guards the parent link: `_parent`, `_ownershipParent` and
    /// `_forwardingOwner` (#1546), and the member owner link `_memberOwner`
    /// (ADR-0403). A container writes the link under its own
    /// locks, and this VM reads it under its lifecycle lock or under no lock,
    /// so only this lock orders the accesses. It is a leaf lock: no callback
    /// runs, no strong reference is released, and no other lock is taken
    /// while it is held, except one step inward to the wrapped identity's
    /// link lock in `_ownershipParentDidChange(to:)`. That step always goes
    /// from a forwarding decorator to its innermost wrapped VM, which takes no
    /// further link lock, so the order is acyclic. A wait for it is never
    /// recorded in the wait-for graph (spec/03 §4.1), because it can close no
    /// cycle.
    private let parentLinkLock = NSLock()
    private weak var parentStorage: ParentVM?
    private weak var ownershipParentStorage: OwnershipParentVM?
    private weak var forwardingOwnerStorage: ComponentVMBase?
    /// The view-model that registered this one with `ownMember(_:)` or
    /// `member(_:)`, until that view-model takes its members for disposal,
    /// or this one reaches Disposed (spec/02 §7.1, R11.5).
    private weak var memberOwnerStorage: ComponentVMBase?
    /// The identities of the two links above. A check compares these, so it
    /// loads, and later releases, no strong reference under the lock.
    private var ownershipParentID: ObjectIdentifier?
    private var forwardingOwnerID: ObjectIdentifier?

    /// Parent backpointer — set by `CompositeVM` / `GroupVM` / the aggregates
    /// through `_linkParent(_:)` when this VM is added as a child, and cleared
    /// through `_unlinkParent()`. Each read returns a strong reference that
    /// the caller releases after the lock.
    var _parent: ParentVM? { parentLinkLock.withLock { parentStorage } }
    var _ownershipParent: OwnershipParentVM? {
        parentLinkLock.withLock { ownershipParentStorage }
    }
    var _forwardingOwner: ComponentVMBase? {
        parentLinkLock.withLock { forwardingOwnerStorage }
    }
    var _memberOwner: ComponentVMBase? { parentLinkLock.withLock { memberOwnerStorage } }
    func _setMemberOwner(_ owner: ComponentVMBase?) {
        parentLinkLock.withLock { memberOwnerStorage = owner }
    }

    /// Makes `owner` the member owner when this view-model has none, and
    /// returns the owner that it already had. The check and the write are one
    /// step, so two owners on two threads never both register one member
    /// (ADR-0403). The caller releases the returned reference after the lock.
    func _claimMemberOwner(_ owner: ComponentVMBase) -> ComponentVMBase? {
        parentLinkLock.withLock {
            let current = memberOwnerStorage
            if current == nil { memberOwnerStorage = owner }
            return current
        }
    }

    /// Makes `parent` both the selection parent and the ownership parent, as
    /// one step under the link lock.
    func _linkParent(_ parent: ParentVM & OwnershipParentVM) {
        // The selection commands re-raise after the link lock is released (ADR-0242).
        let changed = parentLinkLock.withLock { () -> Bool in
            let changed = parentStorage !== parent
            parentStorage = parent
            ownershipParentStorage = parent
            ownershipParentID = ObjectIdentifier(parent)
            _ownershipParentDidChange(to: parent)
            return changed
        }
        if changed { _raiseSelectionInputsChanged() }
    }

    /// Clears both parent links, as one step under the link lock.
    func _unlinkParent() {
        let changed = parentLinkLock.withLock { _clearParentLinkLocked() }
        if changed { _raiseSelectionInputsChanged() }
    }

    /// Clears both parent links when `owner` is the ownership parent, with
    /// the check and the clear as one step under the link lock.
    func _unlinkParent(ifOwnedBy owner: OwnershipParentVM) {
        let id = ObjectIdentifier(owner)
        let changed = parentLinkLock.withLock { () -> Bool in
            guard ownershipParentID == id else { return false }
            return _clearParentLinkLocked()
        }
        if changed { _raiseSelectionInputsChanged() }
    }

    /// Clears both links and reports whether a selection parent was present.
    private func _clearParentLinkLocked() -> Bool {
        let hadParent = parentStorage != nil
        parentStorage = nil
        ownershipParentStorage = nil
        ownershipParentID = nil
        _ownershipParentDidChange(to: nil)
        return hadParent
    }

    /// Sets `_forwardingOwner` when `owner` is non-nil; clears it when it is
    /// nil and `decorator` is the current owner. Takes only this VM's link
    /// lock.
    func _updateForwardingOwner(_ owner: ComponentVMBase?, decorator: ComponentVMBase) {
        let decoratorID = ObjectIdentifier(decorator)
        parentLinkLock.withLock {
            if let owner {
                forwardingOwnerStorage = owner
                forwardingOwnerID = ObjectIdentifier(owner)
            } else if forwardingOwnerID == decoratorID {
                forwardingOwnerStorage = nil
                forwardingOwnerID = nil
            }
        }
    }

    var _ownershipIdentity: ComponentVMBase { self }

    /// The view-model that this forwarding decorator wraps, which can be a
    /// decorator too; `nil` for any other view-model.
    var _wrappedLayer: ComponentVMBase? { nil }

    var _transferOwnershipParent: OwnershipParentVM? {
        if let direct = _ownershipParent { return direct }
        if let forwardingOwner = _forwardingOwner, forwardingOwner !== self {
            return forwardingOwner._ownershipParent
        }
        return nil
    }

    /// Runs under `parentLinkLock` after each ownership-parent change, with
    /// the new value. An override must not read this VM's link, and may take
    /// only the wrapped identity's link lock.
    func _ownershipParentDidChange(to newParent: OwnershipParentVM?) {}
    internal let ownershipGate = NSRecursiveLock()
    // The calling thread's recursive holds of `ownershipGate`; guarded by it.
    internal final var ownershipGateHolds = 0
    internal final var ownershipInProgress = false

    // ── Reactive primitives ─────────────────────────────────────────────

    private let propertyChangedSubject = VMxConcurrentSubject<String, Never>()
    private let statusTriggerSubject = PassthroughSubject<Void, Never>()
    /// Carries the error of a failed background construct or destruct hook,
    /// after the foreground rollback (ADR-0409).
    private let backgroundErrorsSubject = PassthroughSubject<Error, Never>()
    /// Fires when IsCurrent or the Parent link changes (ADR-0242). It is a
    /// `VMxConcurrentSubject` because a composite thread sends it (ADR-0174).
    private let selectionTriggerSubject = VMxConcurrentSubject<Void, Never>()
    private var triggersDisposed = false
    private var activePropertyNotifications = 0
    private var propertyNotificationTeardownPending = false
    private var ownedCleanups: [() throws -> Void] = []
    /// Member VMs registered through `ownMember` or `member`, in registration
    /// order: the one member list (R11.1).
    private var ownedMembers: [ComponentVMBase] = []
    /// The ownership identities of the entries of `ownedMembers` that
    /// `member(_:)` registered: the members that follow this view-model's
    /// construct, destruct and activation and that the walks visit (R11.1).
    private var lifecycleMemberIDs = Set<ObjectIdentifier>()
    /// The generation of the construct whose member walk is over (R11.4,
    /// R13.1 step 4). A member registered while that construct is still
    /// Constructing is constructed at once.
    private var memberWalkGeneration: UInt64 = 0
    /// Set under `lifecycleLock` when the base disposal starts, at the entry of
    /// `_disposeAtHookBoundary(children:)`, before the cascade over children and
    /// members. Every `dispose()` path reaches it. From then on a re-entrant or
    /// concurrent `dispose()` returns at once, and `ownMember` disposes a new
    /// member at once (spec/02 §7.1).
    private var baseDisposeStarted = false
    /// Guards `_reactiveFlags`, `_reactiveStorage` and the nodes stored in
    /// this view-model's reactive wrappers (#2125). A leaf lock: no user code
    /// runs, no graph call is made and no other lock is taken while it is
    /// held.
    final let _reactiveLock = NSLock()
    /// Bound, activated, disposal started (R3, R4.3, R13.3 step 1).
    final var _reactiveFlags = ReactiveVMFlags()
    /// The registered reactive state, created when there are bound wrappers
    /// or forwarding decorators to keep (ReactiveViewModel.swift).
    final var _reactiveStorage: ReactiveVMState?

    private final class LifecyclePublication {
        let status: ConstructionStatus
        let generation: UInt64?
        let isDisposal: Bool
        let ownerThread: UInt64
        var mayBeAdopted: Bool
        let afterDelivery: () -> Void
        let ready = DispatchSemaphore(value: 0)
        /// Set under `lifecycleLock` when a wait edge names this publication.
        var waitRegistered = false
        var applied = false
        var succeeded = false

        init(
            status: ConstructionStatus,
            generation: UInt64?,
            isDisposal: Bool,
            ownerThread: UInt64,
            mayBeAdopted: Bool,
            afterDelivery: @escaping () -> Void = {}
        ) {
            self.status = status
            self.generation = generation
            self.isDisposal = isDisposal
            self.ownerThread = ownerThread
            self.mayBeAdopted = mayBeAdopted
            self.afterDelivery = afterDelivery
        }
    }

    private final class LifecycleHookLease {
        let threadID: UInt64
        let completed = DispatchSemaphore(value: 0)
        /// Set under `lifecycleLock` when a wait edge names this lease.
        var waitRegistered = false

        init(threadID: UInt64) {
            self.threadID = threadID
        }
    }

    /// A transition that publishes its settled status: its generation and the
    /// thread that committed the status and ends the transition.
    private struct LifecycleSettlement {
        let generation: UInt64
        let ownerThread: UInt64
        /// Left when the transition ends. The first call that waits makes it.
        var ended: DispatchGroup?
    }

    /// Present while the transition in flight publishes its settled status.
    /// Another thread's lifecycle call waits for its end (`_admit`).
    private var settlement: LifecycleSettlement?
    private var lifecyclePublications: [LifecyclePublication] = []
    private var lifecyclePublicationHead = 0
    private var lifecycleDrainerThread: UInt64 = 0
    private var activeHookLease: LifecycleHookLease?
    private var disposalCleanupPendingForHook = false
    private var disposalFinished = false
    /// Set when an inline dispose cascade starts, ahead of this VM's
    /// terminal transition, and never cleared. From then on no lifecycle hook
    /// is admitted (LIFE-015), a lifecycle call fails with the `.disposed`
    /// error, and no status other than `.disposed` commits (spec/02 §7.2,
    /// LIFE-021).
    private var hookAdmissionClosed = false
    /// The child and member cascade of a disposal that found a foreign hook
    /// admitted; `_finishDisposalNow` runs it after the lease (LIFE-015).
    private var deferredDisposalCascade: (() -> [ComponentVMBase])?
    #if DEBUG
        /// Test-only seam (#1167); see `afterHookReleaseForTesting`.
        private var _afterHookReleaseForTesting: (() -> Void)?
        /// Test-only seam (#1370); see `childStartProbeForTesting`.
        private var _childStartProbeForTesting: ((ComponentVMBase) -> Void)?
    #endif

    // ── Deferred child transitions (spec/02 §6, LIFE-014) ───────────────

    /// Callbacks resumed once the in-flight transition settles (or the VM is
    /// disposed). A parent waiting on this VM registers here.
    private var settleWaiters: [(id: UInt64, callback: () -> Void)] = []
    private var nextSettleWaiterID: UInt64 = 0
    /// Set by `_transitionChildren` while a hook defers its terminal status.
    private var pendingLifecycleDeferral: LifecycleDeferral?
    /// The walker waiting on a pending child; cancelled on dispose.
    private var activeChildWalker: ChildTransitionWalker?
    /// The construct walk whose late children are sealed at commit time
    /// (spec/06 §5.1), and its transition generation.
    private var sealWalker: (walker: ChildTransitionWalker, generation: UInt64)?
    /// The state is flipped to `.constructed` by a container's seal while
    /// the commit that publishes it is still in flight.
    private var commitPending = false

    // ── Built-in commands ───────────────────────────────────────────────

    // Each built-in command is built by its getter on the first read, under `lifecycleLock` (#1609). A command that was
    // never read has no storage value.
    internal var builtSelectCommand: RelayCommand?
    internal var builtDeselectCommand: RelayCommand?
    internal var builtSelectNextCommand: RelayCommand?
    internal var builtSelectPreviousCommand: RelayCommand?
    internal var builtReconstructCommand: RelayCommand?

    public var selectCommand: RelayCommand {
        builtCommand(
            \.builtSelectCommand,
            task: { [weak self] in self?.select() },
            predicate: { [weak self] in self?.canSelect() ?? false },
            selectionDriven: true
        )
    }

    public var deselectCommand: RelayCommand {
        builtCommand(
            \.builtDeselectCommand,
            task: { [weak self] in self?.deselect() },
            predicate: { [weak self] in self?.canDeselect() ?? false },
            selectionDriven: true
        )
    }

    /// `selectNext` / `selectPrevious` keep permanently-false predicates: canonical parity with the other flavors, which
    /// expose them without parent enumeration in the baseline surface.
    public var selectNextCommand: RelayCommand {
        builtCommand(
            \.builtSelectNextCommand, task: nil, predicate: { false }, selectionDriven: false)
    }

    public var selectPreviousCommand: RelayCommand {
        builtCommand(
            \.builtSelectPreviousCommand, task: nil, predicate: { false }, selectionDriven: false)
    }

    public var reconstructCommand: RelayCommand {
        builtCommand(
            \.builtReconstructCommand,
            // `execute()` returns normally even when `reconstruct()` throws (ADR-0263 §2.1). The predicate
            // still gates the call. A failure from a hook or a child walk rolls the VM back (spec/02 §2.5), and
            // the command reports it once on its `errors` channel (spec/05 §5). A success reports nothing.
            task: { [weak self] in
                guard let self else { return }
                do {
                    try self.reconstruct()
                } catch {
                    self._reportReconstructFailure(error)
                }
            },
            predicate: { [weak self] in self?.canReconstruct() ?? false },
            selectionDriven: false
        )
    }

    /// Reports one failed reconstruct on the built `ReconstructCommand`'s `errors` channel (ADR-0263 §2.1, §2.2).
    /// The slot is read under `lifecycleLock`, as `builtCommand` writes it. When the command was never built, no
    /// subscriber can hold it, so the failure has no reporting route in Swift (ADR-0109) and is dropped, as it was
    /// before this change.
    private func _reportReconstructFailure(_ error: Error) {
        lifecycleLock.lock()
        let command = builtReconstructCommand
        lifecycleLock.unlock()
        command?.reportFailure(error)
    }

    // ── Construction ────────────────────────────────────────────────────

    public init(
        name: String,
        hint: String = "",
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        onConstruct: (() throws -> Void)? = nil,
        onDestruct: (() throws -> Void)? = nil,
        background: Bool = false
    ) {
        self.name = name
        self.hint = hint
        self.hub = hub
        self.dispatcher = dispatcher
        self.onConstructCb = onConstruct
        self.onDestructCb = onDestruct
        self.background = background

        // The built-in commands are built by their getters on the first read (#1609).
    }

    /// Returns the built-in command in `slot`, and builds it on the first read (#1609). The build and the store run under
    /// `lifecycleLock`, so concurrent first reads return one instance. A command built while the triggers are live is
    /// wired to the status trigger, and to the selection trigger when it is selection-driven, as spec/05 §5 requires. A
    /// command built after the triggers completed is disposed once the lock is released, so a first read after disposal
    /// returns a disposed command. No user-supplied code runs under the lock.
    private func builtCommand(
        _ slot: ReferenceWritableKeyPath<ComponentVMBase, RelayCommand?>,
        task: (() -> Void)?,
        predicate: @escaping () -> Bool,
        selectionDriven: Bool
    ) -> RelayCommand {
        lifecycleLock.lock()
        if let existing = self[keyPath: slot] {
            lifecycleLock.unlock()
            return existing
        }
        var triggers: [AnyPublisher<Void, Never>] = []
        if !triggersDisposed {
            triggers.append(statusTriggerSubject.eraseToAnyPublisher())
            if selectionDriven {
                triggers.append(selectionTriggerSubject.eraseToAnyPublisher())
            }
        }
        // A built-in command is a library command: its predicate runs untracked (R10.10).
        let command = RelayCommand(
            task: task, predicate: predicate, triggers: triggers, concurrentDelivery: false,
            untrackedPredicate: true)
        let builtAfterDisposal = triggersDisposed
        self[keyPath: slot] = command
        lifecycleLock.unlock()
        if builtAfterDisposal { command.dispose() }
        return command
    }

    // ── Status ──────────────────────────────────────────────────────────

    /// A native node: a read inside a frame is tracked (R15.1).
    public var status: ConstructionStatus { _tracked("status", _statusSnapshot()) }

    /// A native node: a read inside a frame is tracked (R15.1).
    public var isConstructed: Bool { _tracked("isConstructed", _statusSnapshot() == .constructed) }

    // ── isCurrent ───────────────────────────────────────────────────────

    /// A native node: a read inside a frame is tracked (R15.1).
    public var isCurrent: Bool {
        _tracked("isCurrent", lifecycleLock.withLock { _isCurrent })
    }

    /// Commits the flag and reserves its paired notification without invoking
    /// consumer code. Composite selection uses this phase for atomic state.
    /// Once disposal is requested, a commit to `false` still clears the flag
    /// and reports no change to publish, and a commit to `true` changes
    /// nothing (spec/02 §3 invariant 3, ADR-0189). A change commits the
    /// native `isCurrent` node here, as part of the selection's one write
    /// (R15.2).
    func _commitIsCurrent(_ value: Bool) -> Bool {
        lifecycleLock.lock()
        if disposalRequested || _status == .disposed {
            if !value && _isCurrent {
                _isCurrent = false
                _commitNative(["isCurrent"])
            }
            lifecycleLock.unlock()
            return false
        }
        guard _isCurrent != value else {
            lifecycleLock.unlock()
            return false
        }
        _isCurrent = value
        _commitNative(["isCurrent"])
        activePropertyNotifications += 1
        lifecycleLock.unlock()
        return true
    }

    /// Delivers one notification reserved by `_commitIsCurrent`, then re-raises
    /// the selection commands (ADR-0242).
    func _publishIsCurrent() {
        let send = ReactiveSend(name: "isCurrent", tracking: Reactive.nativeTracking)
        // R9.8: a send of this view-model.
        _librarySend { self._publishAdmittedPropertyChanged(send) }
        _raiseSelectionInputsChanged()
    }

    /// Queues the re-raise of `canExecuteChanged` of select and deselect
    /// (ADR-0242). The emission runs when the outermost selection-input scope on
    /// this thread closes, after every container lock is released, or at once
    /// when no scope is open.
    private func _raiseSelectionInputsChanged() {
        SelectionInputScope.queue { [weak self] in
            self?._emitSelectionInputs()
        }
    }

    /// Emits the select and deselect notification (ADR-0242). It sends nothing
    /// once the VM is disposing or disposed.
    private func _emitSelectionInputs() {
        lifecycleLock.lock()
        let live = !disposalRequested && !triggersDisposed && _status != .disposed
        lifecycleLock.unlock()
        if live { selectionTriggerSubject.send(()) }
    }

    // ── propertyChanged publisher ───────────────────────────────────────

    public var propertyChanged: AnyPublisher<String, Never> {
        propertyChangedSubject
            .handleEvents(receiveSubscription: { [weak self] _ in
                // R4.2 b: a subscription activates this view-model. A forwarding
                // decorator returns the wrapped view-model's publisher, so a
                // subscription through it activates the wrapped identity.
                if let self { ReactiveActivation.activate(self) }
            })
            .eraseToAnyPublisher()
    }

    // ── backgroundErrors publisher ──────────────────────────────────────

    /// Emits the error of a failed background construct or destruct hook
    /// (`background: true`), once per failure (ADR-0409, spec/11 §2).
    ///
    /// `construct()` and `destruct()` return before a background hook runs,
    /// so no caller can catch its error. The VM rolls back to its prior
    /// settled state on the foreground (spec/02 §2.5), then sends the error
    /// here. The publisher is hot: a subscriber receives only the failures
    /// that happen after it subscribes. A container does not forward a
    /// child's error; subscribe to the child. The publisher finishes when
    /// the VM is disposed, so a failure whose rollback runs after `dispose()`
    /// is not sent.
    ///
    /// The same holds for an `_onDestruct()` that runs only once view-models
    /// it waits on settled in the background: `destruct()` does not throw its
    /// error, which is sent here after the rollback.
    public var backgroundErrors: AnyPublisher<Error, Never> {
        backgroundErrorsSubject.eraseToAnyPublisher()
    }

    /// Publishes only on the in-process property-changed surface. Subclasses
    /// normally call `_notifyPropertyChanged` for assigned mutable state.
    /// `public` so consumer subclasses in another module can fire it (Swift has
    /// no `protected`; this is the cross-module analogue of C#'s
    /// `protected RaisePropertyChanged`).
    public func _raisePropertyChanged(_ propertyName: String) {
        // R9.8, R19.3: the queued announcements are delivered before the send
        // is admitted, so a disposal during them drops it.
        let send = _prepareSend(of: propertyName, byHelper: false)
        guard send.followsAnnouncements else { return _raiseAdmitted(send) }
        ReactiveDrain.sendInOrder(of: self) { self._raiseAdmitted(send) }
    }

    /// Admits the local-only raise `send` and makes it.
    private func _raiseAdmitted(_ send: ReactiveSend) {
        guard _beginPropertyPublication() else { return }
        defer { _endPropertyPublication() }
        // R15.3: the name's announcement node commits before the emission.
        _libraryPublication(announcing: send) { propertyChangedSubject.send(send.name) }
    }

    /// Publishes one hub message followed by one VM-local property change for
    /// state that a subclass has already equality-gated and assigned.
    public func _notifyPropertyChanged(_ propertyName: String) {
        // R9.8, R19.3: unless the graph makes this call, the queued
        // announcements are delivered before the call is admitted, so a
        // disposal during them drops it (spec/05 §2.3).
        let send = _prepareSend(of: propertyName, byHelper: true)
        guard send.followsAnnouncements else { return _notifyAdmitted(send) }
        ReactiveDrain.sendInOrder(of: self) { self._notifyAdmitted(send) }
    }

    /// Admits the helper's send `send` and makes it.
    private func _notifyAdmitted(_ send: ReactiveSend) {
        lifecycleLock.lock()
        guard !disposalRequested,
            _status != .disposed,
            !triggersDisposed
        else {
            lifecycleLock.unlock()
            return
        }
        activePropertyNotifications += 1
        lifecycleLock.unlock()

        _publishAdmittedPropertyChanged(send)
    }

    /// The helper's publication, and `isCurrent`'s. The name's announcement
    /// node commits before anything is delivered, also for the graph's own
    /// announcement (R15.3, §6 question 1).
    private func _publishAdmittedPropertyChanged(_ send: ReactiveSend) {
        defer {
            _endPropertyPublication()
        }

        _libraryPublication(announcing: send) {
            hub.send(
                PropertyChangedMessage(
                    sender: self, senderName: name, propertyName: send.name
                ))
            // Complete the admitted pair even when a hub observer disposes this VM.
            propertyChangedSubject.send(send.name)
        }
    }

    private func _beginPropertyPublication(allowDisposed: Bool = false) -> Bool {
        return lifecycleLock.withLock {
            guard allowDisposed || (!disposalRequested && _status != .disposed),
                !triggersDisposed
            else {
                return false
            }
            activePropertyNotifications += 1
            return true
        }
    }

    private func _endPropertyPublication() {
        lifecycleLock.lock()
        activePropertyNotifications -= 1
        let shouldComplete = activePropertyNotifications == 0 && propertyNotificationTeardownPending
        if shouldComplete { propertyNotificationTeardownPending = false }
        lifecycleLock.unlock()
        if shouldComplete {
            propertyChangedSubject.send(completion: .finished)
            _releaseAnnouncementNodes()
        }
    }

    // ── Lifecycle predicates ────────────────────────────────────────────

    public func canConstruct() -> Bool {
        return lifecycleLock.withLock {
            return !disposalRequested && !commitPending
                && (_status == .destructed || _status == .constructed)
        }
    }

    public func canDestruct() -> Bool {
        return lifecycleLock.withLock {
            return !disposalRequested && !commitPending
                && (_status == .constructed || _status == .destructed)
        }
    }

    public func canReconstruct() -> Bool {
        return lifecycleLock.withLock {
            return !disposalRequested && !commitPending && _status == .constructed
        }
    }

    // ── Lifecycle operations ────────────────────────────────────────────

    /// The statuses of one lifecycle direction (spec/02 §2.4, §2.5). The rollback
    /// status is the status the transition admitted from, so it is not carried here.
    private struct _Transition {
        let operation: String
        let transient: ConstructionStatus
        let settled: ConstructionStatus

        static let construct = _Transition(
            operation: "construct", transient: .constructing, settled: .constructed
        )
        static let destruct = _Transition(
            operation: "destruct", transient: .destructing, settled: .destructed
        )
    }

    /// An admitted lifecycle transition: the status it started from, its
    /// generation and the publication of its transient status.
    private struct _Admission {
        let current: ConstructionStatus
        let generation: UInt64
        let plan: LifecyclePublicationPlan
        /// There are reactions to stop (R13.2 step 3).
        var stopsReactions = false
    }

    /// Admits a lifecycle call and publishes its transient status, after a
    /// transition that only publishes has ended. A transition keeps the
    /// in-flight guard while it publishes its settled status. Another thread's
    /// call waits until that transition ends, and the state it then finds
    /// decides it (spec/02 §2.4). The thread that delivers the publication
    /// never waits, nor does a call whose wait would close a wait-for cycle:
    /// the guard decides those at once. No call waits for a transition while
    /// it holds the drain of the graph for its own publication.
    private func _admit(
        _ operation: String,
        transient: ConstructionStatus,
        idempotent: ConstructionStatus?
    ) throws -> _Admission? {
        let caller = ThreadWaitGraph.currentThread
        // The transition whose end this call must not wait for.
        var refused: UInt64?
        while true {
            if let ended = lifecycleLock.withLock({ _beginSettlementWaitLocked(caller, &refused) })
            {
                ended.wait()
                ThreadWaitGraph.shared.endWait(caller: caller)
                continue
            }
            // `nil` when a transition began to publish its settled status since
            // the check above: this call then waits for its end too.
            let decided = try _inReactiveDrain { () throws -> _Admission?? in
                let decided = try lifecycleLock.withLock { () throws -> _Admission?? in
                    if let ending = _settlementToAwaitLocked(caller), ending.generation != refused {
                        return .none
                    }
                    return .some(
                        try _admitLocked(
                            operation, transient: transient, idempotent: idempotent))
                }
                guard case .some(.some(var admission)) = decided else { return decided }
                // R13.2 step 2: before Destructing is published, the reactions
                // pause and the reaction scope closes.
                admission.stopsReactions = transient == .destructing && _pauseReactions()
                _publishLifecycle(admission.plan)
                return admission
            }
            if let decided { return decided }
        }
    }

    /// Runs `body`, which commits a status and publishes it, on the thread
    /// that holds the drain of the graph (R15.2, R18.8), after the queued
    /// announcements of this view-model: no user code of the graph runs
    /// between the commit and the publication. They stay queued after a
    /// refused wait, and the publication then goes behind them. The flush
    /// settles nothing, so an open change scope is not settled here (R17.4).
    /// With the switch off it runs `body` directly. Call it holding no lock.
    private func _inReactiveDrain<T>(_ body: () throws -> T) rethrows -> T {
        guard Reactive.nativeTracking else { return try body() }
        return try ReactiveGate.hold { entry in
            if entry == .held { ReactiveDrain.flushProducer(self) }
            return try body()
        }
    }

    /// The transition that publishes its settled status now, when a call of
    /// `caller` waits for its end. Call under `lifecycleLock`.
    private func _settlementToAwaitLocked(_ caller: UInt64) -> LifecycleSettlement? {
        lifecycleDrainerThread == caller || hookAdmissionClosed || disposalRequested
            ? nil : settlement
    }

    /// Records that `caller` waits for the end of a transition that publishes
    /// its settled status, and returns the group that ends the wait. Returns
    /// `nil` when `caller` does not wait; `refused` is then that transition,
    /// when the wait would close a wait-for cycle. Call under `lifecycleLock`.
    private func _beginSettlementWaitLocked(
        _ caller: UInt64, _ refused: inout UInt64?
    ) -> DispatchGroup? {
        guard let current = _settlementToAwaitLocked(caller), current.generation != refused
        else { return nil }
        let ended = current.ended ?? DispatchGroup()
        guard
            ThreadWaitGraph.shared.beginWait(
                caller: caller, owner: current.ownerThread, resource: ObjectIdentifier(ended))
        else {
            refused = current.generation
            return nil
        }
        if current.ended == nil {
            ended.enter()
            settlement?.ended = ended
        }
        return ended
    }

    /// Admits one lifecycle transition under the lifecycle lock (spec/02 §2.4,
    /// §7.2). Returns `nil` for an idempotent no-op, when the VM already has the
    /// status the transition settles at. Construct and destruct pass that status;
    /// reconstruct passes `nil`.
    private func _admitLocked(
        _ operation: String,
        transient: ConstructionStatus,
        idempotent: ConstructionStatus?
    ) throws -> _Admission? {
        // During the inline dispose cascade the call fails as it fails from
        // `.disposed`, before the idempotent, legality and in-flight checks
        // (spec/02 §7.2, LIFE-021).
        if hookAdmissionClosed {
            throw StatusTransitionError(currentStatus: .disposed, attemptedOperation: operation)
        }
        let current = _status
        // Also a no-op while that status is delivered (spec/02 §4). A sealed
        // `.constructed` whose publication has not started is still in flight.
        if current == idempotent, !disposalRequested, !commitPending { return nil }
        guard !disposalRequested, !inFlight,
            _isLegalTransition(from: current, operation: operation)
        else {
            throw StatusTransitionError(currentStatus: current, attemptedOperation: operation)
        }
        inFlight = true
        transitionGeneration &+= 1
        let generation = transitionGeneration
        let plan = _enqueueStatusLocked(transient, generation: generation)
        return _Admission(current: current, generation: generation, plan: plan)
    }

    /// Inside an evaluation frame it throws `ReactiveError.write` and changes
    /// nothing (R5.7, R16.7); the same holds for `destruct()` and
    /// `reconstruct()`. A lifecycle call runs untracked.
    public func construct() throws {
        try ReactiveLibrary.refuse("construct()")
        try ReactiveLibrary.run(.call) {
            try _runTransition(.construct, hook: { try $0._onConstruct() })
        }
    }

    public func destruct() throws {
        try ReactiveLibrary.refuse("destruct()")
        try ReactiveLibrary.run(.call) {
            try _runTransition(.destruct, hook: { try $0._onDestruct() })
        }
    }

    /// The one body of construct and destruct, run for one direction value.
    private func _runTransition(
        _ transition: _Transition,
        hook: @escaping (ComponentVMBase) throws -> Void
    ) throws {
        guard
            let admission = try _admit(
                transition.operation,
                transient: transition.transient,
                idempotent: transition.settled
            )
        else {
            // A construct of a constructed view-model still reaches activation,
            // which activates a forwarding decorator made since (R3.8, R4.3).
            if transition.settled == .constructed { ReactiveActivation.activate(self) }
            return
        }
        let generation = admission.generation
        let current = admission.current
        // R4.2 a, R13.1 step 2: the first construct activates this view-model
        // after Constructing is published and before `_onConstruct`, on the
        // inline and the background path. Activation is idempotent.
        if transition.settled == .constructed { ReactiveActivation.activate(self) }
        // R13.2 step 3: the constructed-kind reactions stop, outside the hook
        // lease and on this thread, also for a background hook. A cleanup that
        // disposed this view-model ends the destruct here.
        if admission.stopsReactions {
            _stopConstructedReactions()
            guard _isTransition(generation) else { return }
        }

        if background {
            dispatcher.scheduleBackground { [weak self] in
                self?._runBackgroundHook(
                    generation: generation,
                    status: transition.transient,
                    success: transition.settled,
                    rollback: current,
                    hook
                )
            }
        } else {
            guard
                let lease = _claimHook(
                    generation,
                    status: transition.transient
                )
            else { return }
            let members: LifecycleDeferral?
            do {
                members = try _runHook(transition.settled, hook)
            } catch {
                _abandonChildTransition()
                _finishHook(lease)
                _completeTransition(current, generation: generation)
                throw error
            }
            _finishHook(lease)
            #if DEBUG
                _runAfterHookReleaseForTesting()
            #endif
            if transition.settled == .constructed {
                try _constructMembersAfterHook(generation: generation) {
                    [weak self] succeeded, _ in
                    self?._completeTransition(
                        succeeded ? .constructed : current, generation: generation)
                }
            } else if let members {
                let deferral = _destructHookAfterMembers(
                    members, generation: generation, background: false)
                deferral.onOutcome { [weak self] succeeded, failure in
                    self?._completeTransition(
                        succeeded ? .destructed : current, generation: generation)
                    // `destruct()` does not throw the error of this
                    // `_onDestruct()`, so it has no caller (ADR-0200 §2.1,
                    // ADR-0409).
                    if let failure { self?.backgroundErrorsSubject.send(failure) }
                }
            } else {
                _completeTransitionAfterChildren(
                    success: transition.settled,
                    rollback: current,
                    generation: generation
                )
            }
        }
    }

    public func reconstruct() throws {
        try ReactiveLibrary.refuse("reconstruct()")
        try ReactiveLibrary.run(.call) { try _reconstruct() }
    }

    private func _reconstruct() throws {
        guard
            let admission = try _admit(
                "reconstruct",
                transient: .destructing,
                idempotent: nil
            )
        else { return }
        let generation = admission.generation
        // R13.2 step 3, as in `_runTransition`.
        if admission.stopsReactions {
            _stopConstructedReactions()
            guard _isTransition(generation) else { return }
        }

        guard
            let destructLease = _claimHook(
                generation,
                status: .destructing
            )
        else { return }
        let members: LifecycleDeferral?
        do {
            members = try _runHook(.destructed) { try $0._onDestruct() }
        } catch {
            _abandonChildTransition()
            _finishHook(destructLease)
            _completeTransition(.constructed, generation: generation)
            throw error
        }
        _finishHook(destructLease)
        if let deferral = _hookDeferral(members: members, generation: generation, background: false)
        {
            // A background child or member is still destructing: run the
            // construct phase only once every one has reached Destructed
            // (spec/02 §6, R13.2 step 4).
            deferral.onOutcome { [weak self] succeeded, failure in
                guard let self else { return }
                guard succeeded else {
                    self._completeTransition(.constructed, generation: generation)
                    // An `_onDestruct()` that ran after the member walk has
                    // no caller either (ADR-0263 §2.2).
                    if let failure { self._reportReconstructFailure(failure) }
                    return
                }
                // The construct phase rolls back before it throws. No caller is
                // left to rethrow to, so the failure goes to the command's
                // channel (ADR-0263 §2.2).
                do {
                    try self._reconstructConstructPhase(generation: generation)
                } catch {
                    self._reportReconstructFailure(error)
                }
            }
            return
        }
        try _reconstructConstructPhase(generation: generation)
    }

    /// The Destructed → Constructing → Constructed half of `reconstruct()`.
    private func _reconstructConstructPhase(generation: UInt64) throws {
        guard _commitStatus(.destructed, generation: generation) else { return }
        // R12.10: Destructed removes the reactions of the construct it ends.
        _removeConstructScopedReactions()
        guard _commitStatus(.constructing, generation: generation) else { return }

        guard
            let constructLease = _claimHook(
                generation,
                status: .constructing
            )
        else { return }
        do {
            try _onConstruct()
        } catch {
            _abandonChildTransition()
            _finishHook(constructLease)
            _completeTransition(.destructed, generation: generation)
            throw error
        }
        _finishHook(constructLease)
        try _constructMembersAfterHook(generation: generation) { [weak self] succeeded, _ in
            self?._completeTransition(
                succeeded ? .constructed : .destructed, generation: generation)
        }
    }

    /// Runs a background lifecycle hook and marshals its terminal status
    /// (deferred until pending children and members settle) back to the
    /// foreground. A hook error, or a member's synchronous construct or
    /// destruct error, goes to `backgroundErrors` after the rollback
    /// (ADR-0409).
    private func _runBackgroundHook(
        generation: UInt64,
        status: ConstructionStatus,
        success: ConstructionStatus,
        rollback: ConstructionStatus,
        _ hook: (ComponentVMBase) throws -> Void
    ) {
        guard let lease = _claimHook(generation, status: status) else { return }
        var failure: Error?
        var members: LifecycleDeferral?
        do {
            members = try _runHook(success, hook)
        } catch {
            _abandonChildTransition()
            failure = error
        }
        _finishHook(lease)
        let finish: (ConstructionStatus, Error?) -> Void = { [weak self] terminal, failure in
            self?.dispatcher.scheduleForeground { [weak self] in
                self?._completeTransition(terminal, generation: generation)
                if let failure = failure {
                    self?.backgroundErrorsSubject.send(failure)
                }
            }
        }
        if let failure {
            finish(rollback, failure)
        } else if success == .constructed {
            // A member's synchronous failure reaches `finish` through the
            // completion; its rethrow has no caller here.
            try? _constructMembersAfterHook(generation: generation) { succeeded, failure in
                finish(succeeded ? success : rollback, failure)
            }
        } else if let deferral = _hookDeferral(
            members: members, generation: generation, background: true)
        {
            deferral.onOutcome { succeeded, failure in
                finish(succeeded ? success : rollback, failure)
            }
        } else {
            finish(success, nil)
        }
    }

    /// Commits `success` now, or — when the hook deferred through
    /// `_transitionChildren` — once every pending child settles (`rollback` if
    /// one did not reach its target). The in-flight guard is held meanwhile.
    private func _completeTransitionAfterChildren(
        success: ConstructionStatus,
        rollback: ConstructionStatus,
        generation: UInt64
    ) {
        guard let deferral = _takeLifecycleDeferral() else {
            _completeTransition(success, generation: generation)
            return
        }
        deferral.onSettle { [weak self] succeeded in
            self?._completeTransition(
                succeeded ? success : rollback,
                generation: generation
            )
        }
    }

    // ── Member walks (R13.1 step 4, R13.2 step 4) ───────────────────────

    /// The hook region of a transition, run under its lease. A destruct
    /// first destructs the lifecycle members in reverse registration order
    /// with the rules of the child-transition helper (R13.2 step 4, spec/02
    /// §6.1); then `hook` runs. When that walk waits on a background member,
    /// `hook` has not run, and the walk's deferral is returned; once the
    /// lease is released, `_destructHookAfterMembers` runs the rest after it
    /// settles. A walk that a disposal
    /// stopped runs no hook after it (LIFE-015). A construct runs `hook`
    /// only; its member walk follows the lease (`_constructMembersAfterHook`).
    private func _runHook(
        _ settled: ConstructionStatus,
        _ hook: (ComponentVMBase) throws -> Void
    ) throws -> LifecycleDeferral? {
        if settled == .destructed {
            let members = _lifecycleMembers()
            if !members.isEmpty {
                try _transitionContainerChildren(members.reversed(), construct: false)
                if let deferral = _takeLifecycleDeferral() { return deferral }
                if _isDisposalRequested() { return nil }
            }
        }
        try hook(self)
        return nil
    }

    /// The deferral of a hook region that `_runHook` ran, read after its
    /// lease is released: the deferral of the children that the hook waits
    /// on, or, when the member walk waits, the rest of the destruct after it
    /// (`_destructHookAfterMembers`).
    private func _hookDeferral(
        members: LifecycleDeferral?,
        generation: UInt64,
        background: Bool
    ) -> LifecycleDeferral? {
        guard let members else { return _takeLifecycleDeferral() }
        return _destructHookAfterMembers(members, generation: generation, background: background)
    }

    /// The rest of a destruct whose member walk waits on a background member
    /// (R13.2 steps 4 and 5). Once the walk settles, `_onDestruct()` runs
    /// under a new lease, so `_transitionChildren` works there: through
    /// `dispatcher.scheduleBackground` for a `background` hook, else on the
    /// foreground thread that resumed the walk. Call it after the first lease
    /// is released. The returned deferral settles once `_onDestruct()` and the
    /// children it waits on settled. A member that did not reach Destructed
    /// fails it, and so does a throwing `_onDestruct()`, whose error it
    /// carries. A disposal leaves it unsettled, as it leaves a cancelled walk.
    private func _destructHookAfterMembers(
        _ members: LifecycleDeferral,
        generation: UInt64,
        background: Bool
    ) -> LifecycleDeferral {
        let done = LifecycleDeferral(resume: { [weak self] work in
            self?.dispatcher.scheduleForeground(work)
        })
        members.onSettle { [weak self] succeeded in
            guard succeeded else { return done.settle(false) }
            guard let self else { return }
            if background {
                self.dispatcher.scheduleBackground { [weak self] in
                    self?._runDeferredDestructHook(generation: generation, settling: done)
                }
            } else {
                self._runDeferredDestructHook(generation: generation, settling: done)
            }
        }
        return done
    }

    /// `_onDestruct()` under a new lease, after the member walk settled
    /// (`_destructHookAfterMembers`).
    private func _runDeferredDestructHook(generation: UInt64, settling done: LifecycleDeferral) {
        // A disposal admits no further hook: `done` stays unsettled.
        guard let lease = _claimHook(generation, status: .destructing) else { return }
        do {
            try _onDestruct()
        } catch {
            _abandonChildTransition()
            _finishHook(lease)
            done.settle(false, failure: error)
            return
        }
        _finishHook(lease)
        guard let children = _takeLifecycleDeferral() else { return done.settle(true) }
        children.onSettle { done.settle($0) }
    }

    /// R13.1 step 4 after the construct hook's lease is released: once the
    /// children that `_onConstruct()` waits on settled, the member walk runs
    /// (`_constructMembers`), then `complete` commits. `complete` receives
    /// `false` when a child or a member did not reach Constructed. The error
    /// of a member whose construct throws before any wait goes to `complete`
    /// too, and is then thrown here, after `complete` rolled back (spec/02
    /// §2.5). After a wait, a failing member rolls the owner back with no
    /// error, as a failing child does: the walk reports none.
    private func _constructMembersAfterHook(
        generation: UInt64,
        complete: @escaping (_ succeeded: Bool, _ failure: Error?) -> Void
    ) throws {
        let settled: (Bool) -> Void = { complete($0, nil) }
        guard let children = _takeLifecycleDeferral() else {
            do {
                try _constructMembers(generation: generation, settled: settled)
            } catch {
                complete(false, error)
                throw error
            }
            return
        }
        children.onSettle { [weak self] succeeded in
            guard let self else { return }
            guard succeeded else { return settled(false) }
            do {
                try self._constructMembers(generation: generation, settled: settled)
            } catch {
                settled(false)
            }
        }
    }

    /// The construct member walk (R13.1 step 4): constructs the lifecycle
    /// members in registration order with the rules of the child-transition
    /// helper (spec/02 §6.1): it skips a Constructed or Disposed member, joins
    /// one in transition, and waits on a background member. Each pass walks
    /// the members not visited yet, so a member registered during the walk is
    /// visited, and a member disposed meanwhile has left the list (R11.4,
    /// R11.5). `visited` keeps each visited member alive until the walk ends,
    /// so a new member cannot reuse its identifier. In the lock section that
    /// finds none left, the walk is marked over for `generation`, and
    /// `settled(true)` follows. A pass that waits continues on the foreground
    /// once the member settles; a member that fails after that calls
    /// `settled(false)`, and one that fails before any wait throws. A failure
    /// abandons the transition's walks first. Members that reached
    /// Constructed stay Constructed.
    private func _constructMembers(
        generation: UInt64,
        visited: [ObjectIdentifier: ComponentVMBase] = [:],
        settled: @escaping (Bool) -> Void
    ) throws {
        var visited = visited
        while true {
            let pending = lifecycleLock.withLock { () -> [ComponentVMBase] in
                let pending = _lifecycleMembersLocked().filter {
                    visited[ObjectIdentifier($0)] == nil
                }
                if pending.isEmpty, transitionGeneration == generation {
                    memberWalkGeneration = generation
                }
                return pending
            }
            if pending.isEmpty { return settled(true) }
            for member in pending { visited[ObjectIdentifier(member)] = member }
            do {
                try _transitionContainerChildren(pending, construct: true)
            } catch {
                _abandonChildTransition()
                throw error
            }
            guard let deferral = _takeLifecycleDeferral() else { continue }
            deferral.onSettle { [weak self, visited] succeeded in
                guard let self else { return }
                guard succeeded else {
                    self._abandonChildTransition()
                    return settled(false)
                }
                do {
                    try self._constructMembers(
                        generation: generation, visited: visited, settled: settled)
                } catch {
                    settled(false)
                }
            }
            return
        }
    }

    /// Publishes the terminal status, then releases the in-flight guard, then
    /// resumes any parent waiting on this transition — so a resumed parent
    /// observes the fully published status and may start the next transition.
    /// Last, this thread wakes the lifecycle calls that wait for the end
    /// (`_admit`).
    private func _completeTransition(
        _ status: ConstructionStatus,
        generation: UInt64
    ) {
        // R13.1 step 5: a construct that completes opens the reaction scope
        // and starts its reactions before Constructed is published, and
        // before the container seal, which flips the status, so a first run
        // sees Constructing (R12.1).
        if status == .constructed, Reactive.nativeTracking, _isConstructing(generation) {
            _startConstructedReactions()
        }
        // The status the transition leaves: a construct, or a destruct.
        let from = lifecycleLock.withLock { transitionGeneration == generation ? _status : nil }
        // R13.1 step 5: a construct that rolls back stops the reactions that
        // it started, last in first out.
        if status == .destructed, from == .constructing { _stopConstructedReactions() }
        let committed: Bool
        switch _sealAndCommit(status, generation: generation) {
        case .committed(let succeeded):
            committed = succeeded
        case .pending(let deferral):
            deferral.onSettle { [weak self] succeeded in
                self?._completeTransition(
                    succeeded ? .constructed : .destructed, generation: generation)
            }
            return
        case .failed:
            _completeTransition(.destructed, generation: generation)
            return
        case .abandoned:
            // A stopped or abandoned walk commits nothing (ADR-0186): the
            // disposal or the raising hook settles the transition.
            return
        }
        lifecycleLock.lock()
        var waiters: [(id: UInt64, callback: () -> Void)] = []
        var ended: DispatchGroup?
        if let settlement, settlement.generation == generation {
            ended = settlement.ended
            self.settlement = nil
        }
        if transitionGeneration == generation {
            inFlight = false
            commitPending = false
            waiters = settleWaiters
            settleWaiters.removeAll()
        }
        lifecycleLock.unlock()
        if committed {
            // R13.2: after a destruct rolled back to Constructed, the stopped
            // reactions, and those registered during it, start again.
            if status == .constructed, from == .destructing { _startConstructedReactions() }
            // R12.10, R13.2 step 6: Destructed removes the reactions of the
            // construct it ends, also when a construct rolls back.
            if status == .destructed { _removeConstructScopedReactions() }
        }
        for waiter in waiters { waiter.callback() }
        if let ended {
            // The edges end before the calls wake (spec/03 §4.1 rule 4).
            ThreadWaitGraph.shared.release(resource: ObjectIdentifier(ended))
            ended.leave()
        }
    }

    /// What the commit step of a transition did.
    private enum _Completion {
        /// `status` was committed and published; `false` when a disposal or a
        /// later transition dropped it.
        case committed(Bool)
        /// The seal of a container joined a late child that has not settled.
        case pending(LifecycleDeferral)
        case failed
        case abandoned
    }

    /// Commits `status` and publishes it. A container first commits or keeps
    /// walking (spec/06 §5.1): the seal joins each late child an add attached
    /// since the walk's last pull, then flips the state under the membership
    /// gate; only then is it published. The flip and its publication are one
    /// step in the drain of the graph (`_inReactiveDrain`), after what the
    /// starts of the reactions queued.
    private func _sealAndCommit(
        _ status: ConstructionStatus, generation: UInt64
    ) -> _Completion {
        _inReactiveDrain {
            if status == .constructed, let walker = _sealWalker(generation) {
                switch walker.seal() {
                case .sealed: _clearSealWalker(walker)
                case .pending(let deferral): return .pending(deferral)
                case .failed:
                    _clearSealWalker(walker)
                    return .failed
                case .abandoned: return .abandoned
                }
            }
            lifecycleLock.withLock {
                guard transitionGeneration == generation else { return }
                activeChildWalker = nil
                sealWalker = nil
            }
            return .committed(_commitStatus(status, generation: generation, settles: true))
        }
    }

    /// True while the transition `generation` is in flight (R13.2 step 3: a
    /// cleanup may have disposed this view-model).
    private func _isTransition(_ generation: UInt64) -> Bool {
        lifecycleLock.withLock { transitionGeneration == generation }
    }

    /// True while the construct `generation` is in flight and Constructing:
    /// not a destruct that rolls back (R13.1 step 5).
    private func _isConstructing(_ generation: UInt64) -> Bool {
        lifecycleLock.withLock { transitionGeneration == generation && _status == .constructing }
    }

    /// What a reaction registered now finds (R12.2, R12.10): whether the
    /// reaction scope is open, and whether this view-model is Constructing.
    /// The sequences keep the scope once the view-model has reactions; the
    /// first reaction takes it from here. It is open while Constructed with
    /// no transition in flight, and while a construct is past its member walk
    /// (R13.1 step 5): during the starts, the seal and the Constructed
    /// publication. It is closed once a destruct is admitted.
    final func _reactionWindow() -> (scopeOpen: Bool, constructing: Bool) {
        lifecycleLock.withLock {
            let walkOver = inFlight && memberWalkGeneration == transitionGeneration
            let settled = _status == .constructed && !inFlight
            let starting = (_status == .constructing || _status == .constructed) && walkOver
            return (!disposalRequested && (settled || starting), _status == .constructing)
        }
    }

    // ── Child transitions (spec/02 §6) ──────────────────────────────────

    /// Registers `callback` to run once this VM's in-flight `transient`
    /// transition settles or the VM is disposed. Returns `nil` without
    /// registering when no such transition is in flight.
    func _awaitSettle(
        from transient: ConstructionStatus,
        _ callback: @escaping () -> Void
    ) -> UInt64? {
        return lifecycleLock.withLock {
            guard _isInTransitionLocked(transient) else { return nil }
            nextSettleWaiterID &+= 1
            settleWaiters.append((nextSettleWaiterID, callback))
            return nextSettleWaiterID
        }
    }

    /// Whether this VM's `transient` transition is in flight: its status is
    /// `transient`, or a container seal already flipped it to `.constructed`
    /// while the commit is still in flight.
    func _isInTransition(_ transient: ConstructionStatus) -> Bool {
        return lifecycleLock.withLock {
            return _isInTransitionLocked(transient)
        }
    }

    private func _isInTransitionLocked(_ transient: ConstructionStatus) -> Bool {
        inFlight && !disposalRequested
            && (_status == transient || (transient == .constructing && commitPending))
    }

    /// A container's commit step (call under its membership gate): writes
    /// `.constructed` for the in-flight construct and reserves its
    /// publication. The transition's commit publishes `.constructed` once.
    /// Returns `false`, and writes nothing, when the walk was abandoned or
    /// disposal stopped it. The check runs under `lifecycleLock`, the lock of
    /// the status write, and an abandon takes the seal walker under the same
    /// lock (ADR-0186).
    func _flipConstructedForSeal() -> Bool {
        return lifecycleLock.withLock {
            guard inFlight, !disposalRequested, !hookAdmissionClosed,
                _status == .constructing,
                let sealWalker, sealWalker.generation == transitionGeneration
            else { return false }
            // R15.2: state first, before the flip is visible (a mark only);
            // the Constructed publication that follows settles it.
            _commitStatusNodes(from: _status, to: .constructed)
            _status = .constructed
            commitPending = true
            return true
        }
    }

    private func _sealWalker(_ generation: UInt64) -> ChildTransitionWalker? {
        return lifecycleLock.withLock {
            guard let sealWalker, sealWalker.generation == generation,
                transitionGeneration == generation
            else { return nil }
            return sealWalker.walker
        }
    }

    private func _clearSealWalker(_ walker: ChildTransitionWalker) {
        lifecycleLock.lock()
        if sealWalker?.walker === walker { sealWalker = nil }
        lifecycleLock.unlock()
    }

    private func _takeSealWalkerLocked() -> ChildTransitionWalker? {
        let walker = sealWalker?.walker
        sealWalker = nil
        return walker
    }

    func _cancelSettleWait(_ id: UInt64) {
        lifecycleLock.lock()
        settleWaiters.removeAll { $0.id == id }
        lifecycleLock.unlock()
    }

    /// Constructs or destructs `children` one at a time as part of this VM's
    /// own transition, then runs `after` (spec/02 §6.1, ADR-0162).
    ///
    /// Call it only from this VM's `_onConstruct()` or `_onDestruct()`
    /// override, including the two phases of `reconstruct()` and a hook that
    /// runs on the background dispatcher. A leaf VM that keeps child VMs in
    /// fields uses it instead of a hand-written loop:
    ///
    /// ```swift
    /// open override func _onConstruct() throws {
    ///     try _transitionChildren([chart, table], construct: true)
    /// }
    /// open override func _onDestruct() throws {
    ///     try _transitionChildren([table, chart], construct: false)
    /// }
    /// ```
    ///
    /// The walk follows these rules:
    /// - It walks `children` in the given order and starts a child only after
    ///   the previous child settled. For reverse-order destruct, pass the
    ///   reversed list.
    /// - It skips a child that is already at the target status, and a child
    ///   that is `.disposed`. It joins a child that is already `.constructing`
    ///   (construct) or `.destructing` (destruct) and does not start it again.
    /// - A child that stays in its transient status (a background child)
    ///   defers this VM's terminal status. This VM stays `.constructing` or
    ///   `.destructing` until the child settles, and then the walk continues
    ///   on this VM's foreground dispatcher. A walk that never waits runs on
    ///   the calling thread to its end (ADR-0218 rule 3).
    /// - A child whose same transition another thread started after the walk
    ///   read its status is joined, not started again (ADR-0218 rule 6).
    /// - A child that reaches `.disposed` while the walk waits for it ends
    ///   the wait as a success (spec/02 §6, ADR-0189).
    /// - A child that settles at any other status fails the walk. This VM
    ///   rolls back to its prior settled status. A synchronous failure is
    ///   thrown from this call and then from `construct()`, `destruct()` or
    ///   `reconstruct()`. Siblings that already reached the target are not
    ///   undone.
    /// - `after` runs once, after every child settled at the target and before
    ///   this VM publishes its terminal status. A throwing `after` rolls this
    ///   VM back like a failing child.
    ///
    /// Outside this VM's own construct or destruct hook the call throws
    /// ``ChildTransitionError`` and starts no child. The method is `public`
    /// and not `open`: a subclass in another module calls it, and no subclass
    /// replaces it (ADR-0066).
    ///
    /// - Parameters:
    ///   - children: The children to transition, in walk order.
    ///   - construct: `true` to construct the children, `false` to destruct
    ///     them.
    ///   - after: Runs once after every child settled at the target.
    /// - Throws: ``ChildTransitionError`` for a usage error or a child that
    ///   did not reach the target; any error a child's `construct()` or
    ///   `destruct()` or `after` throws.
    public func _transitionChildren(
        _ children: [ComponentVMBase],
        construct: Bool,
        after: (() throws -> Void)? = nil
    ) throws {
        lifecycleLock.lock()
        let inOwnHook = activeHookLease?.threadID == ThreadWaitGraph.currentThread
        lifecycleLock.unlock()
        guard inOwnHook else {
            throw ChildTransitionError(
                childName: name,
                reason:
                    "_transitionChildren was called outside this VM's construct or destruct hook"
            )
        }
        try _transitionContainerChildren(children, construct: construct, after: after)
    }

    /// The container form of `_transitionChildren` (no usage guard).
    /// Transitions `children` sequentially to Constructed (`construct`) or
    /// Destructed, then runs `after`. Call only from `_onConstruct` /
    /// `_onDestruct`. Children that settle synchronously keep the hook fully
    /// synchronous. A child left in its transient status (a background child)
    /// defers this VM's terminal status until it settles; a child that settles
    /// anywhere else rolls this VM back (LIFE-014). A child already in its
    /// transient status is joined, not restarted. A child in `joined` already
    /// started this transition (factory population): it is joined and its
    /// settled status is final, so it is never restarted. After `children`,
    /// the walk pulls each child `lateChild` returns (a child added while the
    /// walk runs) and joins it, until `lateChild` returns `nil`. The walk
    /// never starts a late child: it waits until the add's start attempt is
    /// done, then joins the child (`LateChildStarts`, spec/06 §5.1). A
    /// construct walk with `membership` counts members only (ADR-0186): it
    /// checks membership before it starts or joins a child and again after
    /// the child settles, and a child that left the container does not
    /// change this VM.
    func _transitionContainerChildren(
        _ children: [ComponentVMBase],
        construct: Bool,
        joined: [ComponentVMBase] = [],
        lateChild: LateChildSource? = nil,
        membership: ChildMembership? = nil,
        after: (() throws -> Void)? = nil
    ) throws {
        let beforeStart: (ComponentVMBase) -> Void
        #if DEBUG
            beforeStart = { [weak self] child in self?.childStartProbeForTesting?(child) }
        #else
            beforeStart = { _ in }
        #endif
        let walker = ChildTransitionWalker(
            children: children,
            construct: construct,
            after: after,
            joined: joined,
            lateChild: lateChild,
            superseded: { [weak self] in self?._isDisposalRequested() ?? true },
            membership: construct ? membership : nil,
            beforeStart: beforeStart,
            resume: { [weak self] work in self?.dispatcher.scheduleForeground(work) },
            claim: { [weak self] child in try self?.claimWalkTarget(child) },
            release: { [weak self] in self?.releaseWalkTarget() }
        )
        if construct, lateChild != nil {
            // Late children are sealed at commit time (spec/06 §5.1).
            lifecycleLock.lock()
            let stale = _takeSealWalkerLocked()
            sealWalker = (walker, transitionGeneration)
            lifecycleLock.unlock()
            stale?.cancel()
        }
        guard try walker.start() else { return }
        lifecycleLock.lock()
        if disposalRequested || _status == .disposed {
            // Disposed mid-hook: a disposed VM never settles.
            lifecycleLock.unlock()
            walker.cancel()
            return
        }
        guard pendingLifecycleDeferral == nil else {
            lifecycleLock.unlock()
            walker.cancel()
            throw ChildTransitionError(
                childName: name,
                reason: "a lifecycle hook already deferred completion"
            )
        }
        pendingLifecycleDeferral = walker.deferral
        activeChildWalker = walker
        lifecycleLock.unlock()
    }

    /// Records that this VM's walk starts or joins `child` (ADR-0255). A walk
    /// cannot wait on itself, so the walk targets reached from `child` are
    /// followed first. When that chain leads back to this VM, this throws and
    /// clears this VM's target, and the walk starts or joins no child. Targets
    /// are identities: a forwarding alias claims through the VM it wraps.
    private func claimWalkTarget(_ child: ComponentVMBase) throws {
        let owner = _ownershipIdentity
        let target = child._ownershipIdentity
        if target === owner {
            throw ChildTransitionError(
                childName: name,
                reason: "a walk cannot transition its own view-model '\(name)' (ADR-0255)"
            )
        }
        try ComponentVMBase.walkTargetLock.withLock {
            owner.walkTarget = target
            var current: ComponentVMBase? = target
            while let vm = current {
                if vm === owner {
                    owner.walkTarget = nil
                    throw ChildTransitionError(
                        childName: child.name,
                        reason: "would close a walk cycle through '\(owner.name)' (ADR-0255)"
                    )
                }
                current = vm.walkTarget
            }
        }
    }

    /// Clears this VM's walk target once its walk waits on no child (ADR-0255).
    private func releaseWalkTarget() {
        let owner = _ownershipIdentity
        ComponentVMBase.walkTargetLock.lock()
        owner.walkTarget = nil
        ComponentVMBase.walkTargetLock.unlock()
    }

    /// Stops waiting for a pending child transition without settling this
    /// VM. Containers call this before disposing their children so a child
    /// reaching Disposed cannot roll this VM back ahead of its own disposal.
    func _abandonChildTransition() {
        lifecycleLock.lock()
        let walker = activeChildWalker
        activeChildWalker = nil
        pendingLifecycleDeferral = nil
        let sealing = _takeSealWalkerLocked()
        lifecycleLock.unlock()
        walker?.cancel()
        sealing?.cancel()
    }

    private func _takeLifecycleDeferral() -> LifecycleDeferral? {
        return lifecycleLock.withLock {
            let deferral = pendingLifecycleDeferral
            pendingLifecycleDeferral = nil
            return deferral
        }
    }

    /// Idempotent terminal transition. From any non-Disposed state,
    /// transitions to `.disposed` and invokes `_onDispose()`. Subclasses
    /// override `_onDispose()` (and may override `dispose()` itself to
    /// cascade to children).
    ///
    /// Before this VM publishes `.disposed`, it stops waiting for a pending
    /// child walk and disposes every member registered through
    /// ``ownMember(_:)``, in registration order (spec/02 §7.1). A container
    /// disposes its own children first. A `dispose()` call that arrives while
    /// the members are being disposed returns at once. While a construct or
    /// destruct hook of this VM runs on another thread, this VM publishes
    /// `.disposed` first. It disposes no child or member until that hook
    /// returns (LIFE-015). Otherwise the children and members are disposed
    /// inline, before `.disposed`. A `construct()`, `destruct()` or
    /// `reconstruct()` call that starts during that inline cascade throws
    /// ``StatusTransitionError`` for `.disposed`, and a transition that
    /// started earlier commits no status other than `.disposed`
    /// (spec/02 §7.2, LIFE-021).
    open func dispose() { _disposeAtHookBoundary(children: nil) }

    /// A container's `dispose()` calls this, holding no lock, instead of
    /// disposing `children` and then calling `super.dispose()` (LIFE-013).
    /// The cascade runs at the same admitted-hook boundary as `dispose()`
    /// (LIFE-015).
    final func _disposeWithChildren(_ children: [ComponentVMBase]) {
        _disposeAtHookBoundary(children: children.isEmpty ? nil : { children })
    }

    /// Like `_disposeWithChildren(_:)`, but `snapshot` is read only when the
    /// cascade starts. A fixed aggregate reads its slots under its own lock
    /// then, so the cascade disposes the slots an admitted hook committed.
    final func _disposeWithChildren(snapshot: @escaping () -> [ComponentVMBase]) {
        _disposeAtHookBoundary(children: snapshot)
    }

    /// The cascade is `children`, then the members registered with
    /// `ownMember` or `member`. With no hook admitted, or one admitted on this thread,
    /// hook admission closes and the cascade runs before this VM publishes
    /// Disposed. With a hook admitted on another thread, this VM publishes
    /// Disposed now. The cascade then runs in `_finishDisposalNow` when that
    /// hook's lease is released, also on a wait cycle.
    private func _disposeAtHookBoundary(children: (() -> [ComponentVMBase])?) {
        // R13.3 step 1: the disposal starts before anything is disposed.
        let reactions = _startReactiveDisposal()
        // R5.7: the disposal runs untracked.
        ReactiveLibrary.run(.call) { _disposeUntracked(children: children, reactions: reactions) }
    }

    private func _disposeUntracked(children: (() -> [ComponentVMBase])?, reactions: Bool) {
        lifecycleLock.lock()
        if baseDisposeStarted || disposalRequested || _status == .disposed {
            lifecycleLock.unlock()
            return
        }
        baseDisposeStarted = true
        if reactions {
            // R13.3 step 2: the reactions that started are torn down, last in
            // first out, while the children and members that they used are
            // still alive. A teardown that disposes this view-model returns at
            // once, and one that starts a lifecycle call fails as during the
            // inline cascade below (spec/02 §7.2). A hook of another thread
            // that returns meanwhile commits no status (R13.4).
            hookAdmissionClosed = true
            lifecycleLock.unlock()
            _tearDownReactions()
            lifecycleLock.lock()
        }
        // A container's children first, then the members (spec/02 §7.1).
        let members = ownedMembers
        ownedMembers.removeAll()
        lifecycleMemberIDs.removeAll()
        for member in members where member._ownershipIdentity._memberOwner === self {
            member._ownershipIdentity._setMemberOwner(nil)
        }
        let cascade: (() -> [ComponentVMBase])? =
            children == nil && members.isEmpty
            ? nil
            : { (children?() ?? []) + members }
        let lease = activeHookLease
        if let cascade,
            lease == nil || lease?.threadID == ThreadWaitGraph.currentThread
        {
            hookAdmissionClosed = true
            lifecycleLock.unlock()
            // A child reaching Disposed must not roll this VM back ahead of
            // its own disposal (LIFE-013).
            _abandonChildTransition()
            // Depth-first, before this VM publishes Disposed. Swift dispose
            // does not throw, so every child and member is attempted.
            for vm in cascade() { vm.dispose() }
            lifecycleLock.lock()
        } else {
            deferredDisposalCascade = cascade
        }

        guard Reactive.nativeTracking else {
            _publishDisposedLocked()()
            return
        }
        // R9.5: the queued announcements are delivered while this view-model
        // can still announce, before its disposal is requested. No status is
        // committed while the lock is released for that (R13.4).
        hookAdmissionClosed = true
        lifecycleLock.unlock()
        var end: (() -> Void)?
        ReactiveDrain.sendInOrder(
            of: self,
            {
                self.lifecycleLock.lock()
                end = self._publishDisposedLocked()
            },
            later: {
                self.lifecycleLock.lock()
                self._publishDisposedLocked(waitsForHook: false)()
            })
        // The rest runs outside the drain: it can wait for a hook.
        end?()
    }

    /// Requests the disposal and publishes Disposed. Returns the rest of the
    /// disposal. Without `waitsForHook`, a hook that runs on another thread
    /// disposes the children and members when it returns, as after a refused
    /// wait for it. Call under `lifecycleLock`, which it releases.
    private func _publishDisposedLocked(waitsForHook: Bool = true) -> () -> Void {
        if disposalRequested || _status == .disposed {
            lifecycleLock.unlock()
            return {}
        }
        disposalRequested = true
        transitionGeneration &+= 1
        inFlight = false
        commitPending = false
        let hookLease = activeHookLease
        // A transition waiting on a child never settles once Disposed.
        let walker = activeChildWalker
        activeChildWalker = nil
        pendingLifecycleDeferral = nil
        let sealing = _takeSealWalkerLocked()
        let waiters = settleWaiters
        settleWaiters.removeAll()
        // With the switch on, a delivery that this call makes leaves the
        // cleanup to the rest of the disposal. Both flags are used only on
        // this thread.
        let caller = ThreadWaitGraph.currentThread
        var keepsCleanup = Reactive.nativeTracking
        var cleansUp = false
        let publication = _enqueueStatusLocked(
            .disposed,
            isDisposal: true,
            afterDelivery: { [weak self] in
                if ThreadWaitGraph.currentThread == caller, keepsCleanup {
                    cleansUp = true
                } else {
                    self?._scheduleDisposalFinish(waitingFor: hookLease, waits: waitsForHook)
                }
            }
        )
        // The parent that holds this VM: its own, or, for a VM wrapped by a
        // parented forwarding decorator, the decorator's (FWD-001).
        let holder: ParentVM? =
            _parent
            ?? (_forwardingOwner !== self ? _forwardingOwner?._parent : nil)
        lifecycleLock.unlock()
        walker?.cancel()
        sealing?.cancel()
        _publishLifecycle(publication)
        keepsCleanup = false
        return { [self] in
            if cleansUp { _scheduleDisposalFinish(waitingFor: hookLease, waits: waitsForHook) }
            // A parent walk waiting on this VM observes Disposed and stops
            // waiting for it (spec/02 §6, ADR-0189).
            for waiter in waiters { waiter.callback() }
            // The dispose clear runs after Disposed, in both disposal orders, and
            // before `dispose()` returns (spec/06 §4.3 rule 9, ADR-0189).
            (holder as? ChildDisposalObserver)?.childDisposed(self)
            // R11.5: a member that reaches Disposed leaves its owner's list,
            // whoever disposed it.
            _memberOwner?._memberDidDispose(self)
            // R17.1: the native nodes are released last, after the dispose clear
            // committed `isCurrent`.
            releaseNativeNodes()
        }
    }

    // ── Selection ───────────────────────────────────────────────────────

    /// spec/09 §1 (FWD-001): when this VM is wrapped by a forwarding
    /// decorator that is itself some container's child, the decorator is the
    /// child the parent holds. The wrapped VM's own selection API then routes
    /// through that decorator, so selection stays transparent to the wrapped
    /// component (the other flavors install a parent adapter on the wrapped
    /// VM). Only an owner that is parented is returned, so an unparented
    /// decorator chain never recurses back here.
    private var _forwardingSelectionOwner: ComponentVMBase? {
        guard _parent == nil,
            let owner = _forwardingOwner,
            owner !== self,
            owner._parent != nil
        else { return nil }
        return owner
    }

    public func canSelect() -> Bool {
        // spec/05 §5 + spec/07: parent non-nil, parent owns a selection slot,
        // not already current, constructed.
        guard !_isDisposalRequested() else { return false }
        if let owner = _forwardingSelectionOwner { return owner.canSelect() }
        guard let parent = _parent else { return false }
        return parent.supportsChildSelection && parent.currentChild !== self
            && _statusSnapshot() == .constructed
    }

    /// Inside an evaluation frame it traps (R5.7, R16.7), as `deselect()`
    /// does.
    public func select() {
        ReactiveLibrary.trap("select()")
        guard !_isDisposalRequested() else { return }
        if let owner = _forwardingSelectionOwner {
            owner.select()
            return
        }
        _parent?.selectChild(self)
    }

    public func canDeselect() -> Bool {
        guard !_isDisposalRequested() else { return false }
        if let owner = _forwardingSelectionOwner { return owner.canDeselect() }
        guard let parent = _parent else { return false }
        return parent.currentChild === self
    }

    public func deselect() {
        ReactiveLibrary.trap("deselect()")
        guard !_isDisposalRequested() else { return }
        if let owner = _forwardingSelectionOwner {
            owner.deselect()
            return
        }
        _parent?.deselectChild(self)
    }

    // ── Overridable lifecycle hooks ─────────────────────────────────────

    /// Default: invoke the closure injected via the builder.
    ///
    /// Declared `throws` (ADR-0053) so container overrides can propagate a
    /// child's throwing `construct()` up to the originating `construct()` call —
    /// parity with the C#/Python/TypeScript cascade. The default body does not
    /// itself throw.
    open func _onConstruct() throws {
        try onConstructCb?()
    }

    /// Default: invoke the closure injected via the builder. Declared `throws`
    /// for symmetry with `_onConstruct()` (ADR-0053); the default body does not
    /// itself throw.
    open func _onDestruct() throws {
        try onDestructCb?()
    }

    /// Subclasses override for resource cleanup on terminal dispose.
    open func _onDispose() {}

    /// Register a throwing cleanup closure for terminal VM disposal.
    open func own(_ cleanup: @escaping () throws -> Void) {
        lifecycleLock.lock()
        let disposeNow = disposalRequested || _status == .disposed
        if !disposeNow {
            ownedCleanups.append(cleanup)
        }
        lifecycleLock.unlock()
        if disposeNow {
            try? cleanup()
        }
    }

    /// Register a Combine cancellable for terminal VM disposal.
    open func own(_ cancellable: any Cancellable) {
        own { cancellable.cancel() }
    }

    /// Why `ownMember(_:)` refuses `member`, or `nil` (spec/02 §7.1).
    func ownMemberRefusal(_ member: ComponentVMBase) -> String? {
        let owner = _ownershipIdentity
        let identity = member._ownershipIdentity
        if identity === owner {
            return "ownMember: a view-model cannot register itself as its own member"
        }
        if _wouldCloseOwnerCycle(identity) {
            return "ownMember: member registration would create an ownership cycle"
        }
        let registeredBy = identity._memberOwner
        if registeredBy === owner { return nil }
        if member._transferOwnershipParent != nil || registeredBy != nil {
            return Self.ownedMemberRefusal(member)
        }
        return nil
    }

    private static func ownedMemberRefusal(_ member: ComponentVMBase) -> String {
        "ownMember: '\(member.name)' already has an owner"
    }

    /// Registers `member` for depth-first disposal and returns it
    /// (spec/02 §7.1, ADR-0162).
    ///
    /// `dispose()` disposes the registered members in registration order,
    /// before this VM publishes `.disposed`. A container disposes its own
    /// children first. While a construct or destruct hook of this VM runs on
    /// another thread, this VM publishes `.disposed` first. It disposes the
    /// members after that hook returns (LIFE-015). Every member is attempted. Swift
    /// disposal does not throw, so a member's failing cleanup is not reported
    /// (the flavors with a throwing disposal surface report the first failure).
    ///
    /// ```swift
    /// let chart: ChartVM
    ///
    /// init(hub: MessageHubProtocol, dispatcher: Dispatcher) {
    ///     chart = ChartVM(hub: hub, dispatcher: dispatcher)
    ///     super.init(name: "panel", hub: hub, dispatcher: dispatcher)
    ///     ownMember(chart)
    /// }
    /// ```
    ///
    /// A member is not a container child. It gets no parent link and no
    /// selection, and registration does not construct it. Use
    /// ``_transitionChildren(_:construct:after:)`` in the lifecycle hooks to
    /// construct and destruct it. A member registered after this VM's
    /// `dispose()` started is disposed at once. The member records this VM
    /// as its owner until this VM takes its members for disposal, or the
    /// member reaches `.disposed` and leaves the list, and registering it
    /// again from this VM keeps one registration. A
    /// forwarding decorator registers the member on the component it wraps,
    /// as `own` does (ADR-0151).
    ///
    /// Registering this VM itself (or a forwarding decorator of it), an
    /// owner above this VM, a view-model that has a composite, group or
    /// aggregate parent, or a view-model that another view-model registered
    /// is a programming error and traps, because the method does not throw
    /// (ADR-0009, ADR-0403).
    @discardableResult
    public func ownMember<T: ComponentVMBase>(_ member: T) -> T {
        let owner = _ownershipIdentity
        if let refusal = ownMemberRefusal(member) { preconditionFailure(refusal) }
        if owner !== self {
            owner.ownMember(member)
            return member
        }
        lifecycleLock.lock()
        let disposeNow = baseDisposeStarted || disposalRequested || _status == .disposed
        var registeredBy: ComponentVMBase?
        if !disposeNow {
            registeredBy = member._ownershipIdentity._claimMemberOwner(self)
            if registeredBy == nil { ownedMembers.append(member) }
        }
        lifecycleLock.unlock()
        if let registeredBy, registeredBy !== self {
            // Another thread registered the member after the refusal check.
            preconditionFailure(Self.ownedMemberRefusal(member))
        }
        if disposeNow {
            member.dispose()
        }
        return member
    }

    // ── Members registered with an owner (R11) ──────────────────────────

    /// Whether registering `identity` as a member of this view-model would
    /// close an owner cycle (R11.3, spec/02 §7.1): `identity` is this
    /// view-model's ownership identity, or an owner above it. The walk steps
    /// from each view-model to the owner of its container, else to its
    /// hierarchical parent, else to its member owner, by ownership identity,
    /// and it stops at a view-model it visited. So a view-model that holds
    /// this one at any depth closes a cycle (#669's reading of R11.3).
    final func _wouldCloseOwnerCycle(_ identity: ComponentVMBase) -> Bool {
        var visited = Set<ObjectIdentifier>()
        var cursor: ComponentVMBase? = _ownershipIdentity
        while let current = cursor, visited.insert(ObjectIdentifier(current)).inserted {
            if current === identity { return true }
            cursor =
                current._transferOwnershipParent?.ownershipOwner._ownershipIdentity
                ?? (current as? _HierarchicalNode)?._hierarchicalParentNode?._ownershipIdentity
                ?? current._memberOwner?._ownershipIdentity
        }
        return false
    }

    /// The members that `member(_:)` registered, in registration order
    /// (R11.1): a snapshot for the member walks, the activation cascade and
    /// the tree walks. A forwarding decorator answers with the members of the
    /// view-model it wraps (R3.8). A view-model registered only with
    /// `ownMember` is not among them.
    final func _lifecycleMembers() -> [ComponentVMBase] {
        let identity = _ownershipIdentity
        return identity.lifecycleLock.withLock { identity._lifecycleMembersLocked() }
    }

    /// `_lifecycleMembers()`; call under `lifecycleLock`.
    private func _lifecycleMembersLocked() -> [ComponentVMBase] {
        guard !lifecycleMemberIDs.isEmpty else { return [] }
        return ownedMembers.filter {
            lifecycleMemberIDs.contains(ObjectIdentifier($0._ownershipIdentity))
        }
    }

    /// The outcome of a registration's locked section.
    private enum _MemberAdmission {
        case registered(constructNow: Bool)
        case repeated
        case ownedElsewhere
        case disposeNow
    }

    /// Registers `member` as a member of this view-model (R11.1), which is an
    /// ownership identity. `member(_:)` calls it untracked, outside every
    /// evaluation frame. The checks run in the prototype's order
    /// (`registerMember`): the owner itself is refused (R11.3); a repeat
    /// returns (R11.1); an owner whose disposal started disposes the member
    /// at once (R11.4); a member whose disposal started registers nothing
    /// (R11.5). Then, holding the member's ownership gate, which a
    /// container's add holds too, another owner, a container or hierarchical
    /// parent and an owner cycle are refused (R11.3), and the member is
    /// linked and listed. A view-model that `ownMember` registered keeps its
    /// position. After every lock is released, an activated owner activates
    /// the member (R4.2 c), and a Constructed owner, or a Constructing one
    /// whose member walk is over, constructs it (R11.4). That construct's
    /// error propagates, and the member stays registered.
    final func _registerMember(_ member: ComponentVMBase) throws {
        let identity = member._ownershipIdentity
        let key = ObjectIdentifier(identity)
        guard identity !== self else {
            throw ReactiveError.usage("\(reactiveLabel): a view-model cannot be its own member")
        }
        let (repeated, ownerDisposing) = lifecycleLock.withLock {
            (
                lifecycleMemberIDs.contains(key),
                baseDisposeStarted || disposalRequested || _status == .disposed
            )
        }
        if repeated { return }
        if ownerDisposing || _reactiveDisposalStarted {
            member.dispose()
            return
        }
        if member._reactiveDisposalStarted || identity._isDisposalRequested() { return }
        let admission: _MemberAdmission
        do {
            admission = try withOwnershipReservationBatch([identity]) {
                try _admitMember(member, identity: identity)
            }
        } catch let error as ReactiveError {
            throw error
        } catch {
            // The gate's holder waits on this thread (spec/03 §4.1).
            throw _memberRefusal(member, "an ownership operation that waits on this thread has it")
        }
        switch admission {
        case .disposeNow:
            member.dispose()
        case .repeated:
            break
        case .ownedElsewhere:
            throw _memberRefusal(member, "it already has an owner")
        case .registered(let constructNow):
            _activateAttached([member])
            guard constructNow else { return }
            do {
                try member.construct()
            } catch let error as StatusTransitionError {
                // A member already constructing is joined, not started again
                // (spec/02 §6.1, ADR-0218 rule 6).
                guard member._isInTransition(.constructing) || member.status == .constructed else {
                    throw error
                }
            }
        }
    }

    /// The refusals and the locked section of `_registerMember`. Call it
    /// holding `identity`'s ownership gate.
    private func _admitMember(
        _ member: ComponentVMBase,
        identity: ComponentVMBase
    ) throws -> _MemberAdmission {
        if let registeredBy = identity._memberOwner, registeredBy !== self {
            throw _memberRefusal(member, "it already has an owner")
        }
        if member._transferOwnershipParent != nil
            || (identity as? _HierarchicalNode)?._hierarchicalParentNode != nil
        {
            throw _memberRefusal(member, "it has a container parent")
        }
        if _wouldCloseOwnerCycle(identity) {
            throw _memberRefusal(member, "it would close an owner cycle")
        }
        return lifecycleLock.withLock { () -> _MemberAdmission in
            if baseDisposeStarted || disposalRequested || _status == .disposed {
                return .disposeNow
            }
            let registeredBy = identity._claimMemberOwner(self)
            if registeredBy != nil, registeredBy !== self { return .ownedElsewhere }
            guard lifecycleMemberIDs.insert(ObjectIdentifier(identity)).inserted else {
                return .repeated
            }
            if registeredBy == nil { ownedMembers.append(member) }
            let walkOver = _status == .constructing && memberWalkGeneration == transitionGeneration
            return .registered(constructNow: _status == .constructed || walkOver)
        }
    }

    /// The usage error of a refused registration (R11.3, §4.7).
    private func _memberRefusal(_ member: ComponentVMBase, _ reason: String) -> ReactiveError {
        .usage("Cannot register '\(member.name)' as a member of \(reactiveLabel): \(reason)")
    }

    /// R11.5: `member`, an ownership identity whose member owner is this
    /// view-model, reached Disposed. It leaves `ownedMembers` and the
    /// lifecycle members, and its owner link is cleared, under
    /// `lifecycleLock` (R18.9). The removed entry, which may be a forwarding
    /// decorator of `member`, is released after the lock.
    final func _memberDidDispose(_ member: ComponentVMBase) {
        let removed = lifecycleLock.withLock { () -> ComponentVMBase? in
            guard member._memberOwner === self else { return nil }
            member._setMemberOwner(nil)
            lifecycleMemberIDs.remove(ObjectIdentifier(member))
            return ownedMembers.firstIndex { $0._ownershipIdentity === member }
                .map { ownedMembers.remove(at: $0) }
        }
        // The removed entry is released here, after the lock.
        withExtendedLifetime(removed) {}
    }

    private func disposeOwnedResources() {
        lifecycleLock.lock()
        let resources = Array(ownedCleanups.reversed())
        ownedCleanups.removeAll()
        lifecycleLock.unlock()
        for cleanup in resources {
            try? cleanup()
        }
    }

    // ── Internal helpers ────────────────────────────────────────────────

    /// Reads `_status` under `lifecycleLock` so every read has a memory
    /// barrier (Swift has no `volatile`). Reentrant — safe to call while a
    /// lifecycle method already holds the lock.
    private func _statusSnapshot() -> ConstructionStatus {
        return lifecycleLock.withLock {
            return _status
        }
    }

    /// True once this VM published Disposed (R13.3 step 5): from here its
    /// reactive nodes accept no write and evaluate nothing (R5.6, R6.2).
    final func _hasPublishedDisposed() -> Bool {
        return lifecycleLock.withLock {
            return _status == .disposed
        }
    }

    /// True once this VM's terminal disposal is requested.
    func _isDisposalRequested() -> Bool {
        return lifecycleLock.withLock {
            return disposalRequested || _status == .disposed
        }
    }

    /// Runs `commit` and returns `true`, unless this VM's terminal disposal is
    /// requested. The check and `commit` run under `lifecycleLock`, so no
    /// disposal request lands between them. `commit` must only store values.
    func _commitUnlessDisposalRequested(_ commit: () -> Void) -> Bool {
        return lifecycleLock.withLock {
            guard !disposalRequested, _status != .disposed else { return false }
            commit()
            return true
        }
    }

    private typealias LifecyclePublicationPlan = (
        publication: LifecyclePublication,
        shouldDrain: Bool,
        shouldAwaitTurn: Bool,
        shouldDeliverInline: Bool
    )

    private func _claimHook(
        _ generation: UInt64,
        status: ConstructionStatus
    ) -> LifecycleHookLease? {
        return lifecycleLock.withLock {
            guard transitionGeneration == generation,
                _status == status,
                activeHookLease == nil,
                !hookAdmissionClosed
            else { return nil }
            let lease = LifecycleHookLease(threadID: ThreadWaitGraph.currentThread)
            activeHookLease = lease
            return lease
        }
    }

    private func _finishHook(_ lease: LifecycleHookLease) {
        lifecycleLock.lock()
        if activeHookLease === lease {
            activeHookLease = nil
        }
        if lease.waitRegistered {
            ThreadWaitGraph.shared.release(resource: ObjectIdentifier(lease))
        }
        let shouldFinishDisposal = disposalCleanupPendingForHook
        if shouldFinishDisposal {
            disposalCleanupPendingForHook = false
        }
        lifecycleLock.unlock()

        lease.completed.signal()
        if shouldFinishDisposal {
            _finishDisposalNow()
        }
    }

    /// Commits `status` of the transition `generation` and publishes it. With
    /// `settles` the status ends the transition: another thread's lifecycle
    /// call then waits until the caller cleared the in-flight guard (`_admit`).
    @discardableResult
    private func _commitStatus(
        _ status: ConstructionStatus,
        generation: UInt64,
        settles: Bool = false
    ) -> Bool {
        _inReactiveDrain { _commitStatusNow(status, generation: generation, settles: settles) }
    }

    private func _commitStatusNow(
        _ status: ConstructionStatus, generation: UInt64, settles: Bool
    ) -> Bool {
        lifecycleLock.lock()
        // Once the inline dispose cascade has started, the next and last
        // status is `.disposed`: a settled commit, a rollback, a queued
        // background commit and the reconstruct construct phase are dropped
        // and publish nothing (spec/02 §7.2, LIFE-021).
        guard transitionGeneration == generation,
            !disposalRequested,
            !hookAdmissionClosed,
            _status != .disposed
        else {
            lifecycleLock.unlock()
            return false
        }
        // The sealed commit's publication starts: subscribers see a completed
        // transition, as without the seal.
        commitPending = false
        if settles {
            settlement = LifecycleSettlement(
                generation: generation, ownerThread: ThreadWaitGraph.currentThread)
        }
        let publication = _enqueueStatusLocked(
            status,
            generation: generation
        )
        lifecycleLock.unlock()
        _publishLifecycle(publication)
        lifecycleLock.lock()
        let succeeded = publication.publication.succeeded
        lifecycleLock.unlock()
        return succeeded
    }

    #if DEBUG
        /// Test-only seam (#1167): runs on the calling thread after a synchronous
        /// `construct()` or `destruct()` hook released its lease and before the
        /// transition commits, so a test can start a disposal in that window.
        var afterHookReleaseForTesting: (() -> Void)? {
            get {
                return lifecycleLock.withLock {
                    return _afterHookReleaseForTesting
                }
            }
            set {
                lifecycleLock.lock()
                _afterHookReleaseForTesting = newValue
                lifecycleLock.unlock()
            }
        }

        /// Test-only seam (#1370, #1375): runs in this VM's child walk after it
        /// read a child's status and before it starts that child, so a test can
        /// start the same child on another thread in that window.
        var childStartProbeForTesting: ((ComponentVMBase) -> Void)? {
            get {
                return lifecycleLock.withLock {
                    return _childStartProbeForTesting
                }
            }
            set {
                lifecycleLock.lock()
                _childStartProbeForTesting = newValue
                lifecycleLock.unlock()
            }
        }

        private func _runAfterHookReleaseForTesting() {
            lifecycleLock.lock()
            let seam = _afterHookReleaseForTesting
            lifecycleLock.unlock()
            seam?()
        }

        /// Test-only seam (#1056): commits `status` for the transition in flight,
        /// on the calling thread, as a foreground completion does. Two threads
        /// that call it while a third drains this VM queue two foreign waiters,
        /// which the in-flight guard keeps the public API from doing.
        @discardableResult
        func commitInFlightStatusForTesting(_ status: ConstructionStatus) -> Bool {
            lifecycleLock.lock()
            let generation = transitionGeneration
            lifecycleLock.unlock()
            return _commitStatus(status, generation: generation)
        }
    #endif

    /// Mutate status and enqueue its immutable publication record while
    /// `lifecycleLock` is held. Callbacks are drained only after unlocking.
    private func _enqueueStatusLocked(
        _ status: ConstructionStatus,
        generation: UInt64? = nil,
        isDisposal: Bool = false,
        afterDelivery: @escaping () -> Void = {}
    ) -> LifecyclePublicationPlan {
        let caller = ThreadWaitGraph.currentThread
        let mayBeAdopted = lifecycleDrainerThread == caller
        let publication = LifecyclePublication(
            status: status,
            generation: generation,
            isDisposal: isDisposal,
            ownerThread: caller,
            mayBeAdopted: mayBeAdopted,
            afterDelivery: afterDelivery
        )
        if isDisposal && lifecycleDrainerThread == caller {
            _applyLifecyclePublicationLocked(publication)
            return (publication, false, false, true)
        }
        lifecyclePublications.append(publication)
        if lifecycleDrainerThread == 0 {
            lifecycleDrainerThread = caller
            _applyLifecyclePublicationLocked(publication)
            return (publication, true, false, false)
        }
        let shouldAwaitTurn = lifecycleDrainerThread != caller && !mayBeAdopted
        return (publication, false, shouldAwaitTurn, false)
    }

    private func _applyLifecyclePublicationLocked(
        _ publication: LifecyclePublication
    ) {
        guard !publication.applied else { return }
        publication.applied = true
        if publication.isDisposal {
            guard disposalRequested, _status != .disposed else { return }
        } else {
            guard let generation = publication.generation,
                transitionGeneration == generation,
                !disposalRequested,
                !hookAdmissionClosed,
                _status != .disposed
            else { return }
        }
        // R15.2: state first, before the status is assigned (a mark only).
        // The publication that delivers this status is a library publication
        // (`_deliverLifecyclePublication`), and it settles the commit when it
        // returns: one write per status transition.
        _commitStatusNodes(from: _status, to: publication.status)
        _status = publication.status
        publication.succeeded = true
    }

    /// Commits `status`, and `isConstructed` when it changes, for a status
    /// transition (R15.1, R15.2). Call under `lifecycleLock`.
    private func _commitStatusNodes(from old: ConstructionStatus, to new: ConstructionStatus) {
        guard old != new else { return }
        let flipsConstructed = (old == .constructed) != (new == .constructed)
        _commitNative(flipsConstructed ? ["status", "isConstructed"] : ["status"])
    }

    private func _publishLifecycle(_ plan: LifecyclePublicationPlan) {
        if plan.shouldDeliverInline {
            _deliverLifecyclePublication(plan.publication)
        } else if plan.shouldDrain {
            _drainLifecyclePublications()
        } else if plan.shouldAwaitTurn {
            let caller = ThreadWaitGraph.currentThread
            // Recorded under `lifecycleLock`, which orders it against the
            // hand-off that releases it. A turn already handed over needs no edge.
            lifecycleLock.lock()
            if lifecycleDrainerThread != caller {
                guard
                    ThreadWaitGraph.shared.beginWait(
                        caller: caller,
                        owner: lifecycleDrainerThread,
                        resource: ObjectIdentifier(plan.publication)
                    )
                else {
                    plan.publication.mayBeAdopted = true
                    lifecycleLock.unlock()
                    return
                }
                plan.publication.waitRegistered = true
            }
            lifecycleLock.unlock()
            plan.publication.ready.wait()
            // The edge ends before this thread drains or delivers.
            ThreadWaitGraph.shared.endWait(caller: caller)
            lifecycleLock.lock()
            let adopted = plan.publication.mayBeAdopted
            lifecycleLock.unlock()
            // A hand-off that adopted this publication woke this thread
            // without the turn; the drainer delivers it.
            if !adopted { _drainLifecyclePublications() }
        }
    }

    private func _drainLifecyclePublications() {
        let caller = ThreadWaitGraph.currentThread
        while true {
            lifecycleLock.lock()
            guard lifecyclePublicationHead < lifecyclePublications.count else {
                lifecyclePublications.removeAll(keepingCapacity: true)
                lifecyclePublicationHead = 0
                lifecycleDrainerThread = 0
                lifecycleLock.unlock()
                return
            }
            let publication = lifecyclePublications[lifecyclePublicationHead]
            _applyLifecyclePublicationLocked(publication)
            let shouldDeliver = publication.succeeded
            lifecycleLock.unlock()

            if shouldDeliver { _deliverLifecyclePublication(publication) }

            lifecycleLock.lock()
            lifecyclePublicationHead += 1
            if lifecyclePublicationHead >= lifecyclePublications.count {
                lifecyclePublications.removeAll(keepingCapacity: true)
                lifecyclePublicationHead = 0
                lifecycleDrainerThread = 0
                lifecycleLock.unlock()
                return
            }
            let next = lifecyclePublications[lifecyclePublicationHead]
            if next.ownerThread == caller || next.mayBeAdopted {
                lifecycleDrainerThread = caller
                lifecycleLock.unlock()
                continue
            }
            lifecycleDrainerThread = next.ownerThread
            if next.waitRegistered {
                ThreadWaitGraph.shared.release(resource: ObjectIdentifier(next))
            }
            _redirectQueuedWaitsLocked(to: next.ownerThread)
            next.ready.signal()
            lifecycleLock.unlock()
            return
        }
    }

    /// Points the wait edge of each publication queued behind the handed-over
    /// turn at the new drainer (#1056). After that, no edge names a thread
    /// that no longer drains this VM. A waiter whose new edge would close a
    /// cycle is woken without the turn. Its publication becomes adoptable,
    /// and the drainer that reaches it delivers it in FIFO order. A wait
    /// refused at registration works the same way. Called under
    /// `lifecycleLock`.
    private func _redirectQueuedWaitsLocked(to drainer: UInt64) {
        var index = lifecyclePublicationHead + 1
        while index < lifecyclePublications.count {
            let queued = lifecyclePublications[index]
            index += 1
            guard queued.waitRegistered else { continue }
            if ThreadWaitGraph.shared.redirectWait(
                caller: queued.ownerThread,
                resource: ObjectIdentifier(queued),
                to: drainer
            ) {
                continue
            }
            queued.waitRegistered = false
            queued.mayBeAdopted = true
            queued.ready.signal()
        }
    }

    /// The status publication, a library publication (R15.2) and a send of
    /// this view-model: it comes after the queued announcements, which the
    /// thread that holds the drain delivered before it assigned the status
    /// (`_inReactiveDrain`). After a refused wait they are still queued, and
    /// the publication goes behind them (R18.8).
    private func _deliverLifecyclePublication(_ publication: LifecyclePublication) {
        guard Reactive.nativeTracking else { return _deliverStatus(publication) }
        ReactiveDrain.sendInOrder(of: self) { self._deliverStatus(publication) }
    }

    private func _deliverStatus(_ publication: LifecyclePublication) {
        var delivered = false
        _libraryPublication { delivered = _sendStatus(publication) }
        if delivered { publication.afterDelivery() }
    }

    /// Sends the messages of a status publication. Returns `false` when an
    /// observer made another status current.
    private func _sendStatus(_ publication: LifecyclePublication) -> Bool {
        hub.send(
            ConstructionStatusChangedMessage(
                sender: self,
                senderName: name,
                status: publication.status
            ))
        guard _publicationIsCurrent(publication) else { return false }
        _publishStatusProperty("status")
        guard _publicationIsCurrent(publication) else { return false }
        _publishStatusProperty("isConstructed")
        guard _publicationIsCurrent(publication) else { return false }
        statusTriggerSubject.send(())
        return _publicationIsCurrent(publication)
    }

    private func _publicationIsCurrent(
        _ publication: LifecyclePublication
    ) -> Bool {
        return lifecycleLock.withLock {
            if publication.isDisposal {
                return publication.succeeded && disposalRequested && _status == .disposed
            }
            return publication.succeeded && !disposalRequested
                && transitionGeneration == publication.generation && _status == publication.status
        }
    }

    private func _publishStatusProperty(_ propertyName: String) {
        guard _beginPropertyPublication(allowDisposed: true) else { return }
        defer { _endPropertyPublication() }
        propertyChangedSubject.send(propertyName)
    }

    private func _scheduleDisposalFinish(
        waitingFor lease: LifecycleHookLease?, waits: Bool
    ) {
        if let lease {
            if lease.threadID == ThreadWaitGraph.currentThread {
                lifecycleLock.lock()
                if activeHookLease === lease {
                    disposalCleanupPendingForHook = true
                    lifecycleLock.unlock()
                    return
                }
                lifecycleLock.unlock()
            } else {
                let caller = ThreadWaitGraph.currentThread
                // Recorded under `lifecycleLock`, which orders it against
                // `_finishHook` releasing it.
                lifecycleLock.lock()
                if activeHookLease === lease {
                    guard waits,
                        ThreadWaitGraph.shared.beginWait(
                            caller: caller,
                            owner: lease.threadID,
                            resource: ObjectIdentifier(lease)
                        )
                    else {
                        disposalCleanupPendingForHook = true
                        lifecycleLock.unlock()
                        return
                    }
                    lease.waitRegistered = true
                }
                lifecycleLock.unlock()
                lease.completed.wait()
                ThreadWaitGraph.shared.endWait(caller: caller)
            }
        }
        _finishDisposalNow()
    }

    private func _finishDisposalNow() {
        lifecycleLock.lock()
        guard !disposalFinished else {
            lifecycleLock.unlock()
            return
        }
        disposalFinished = true
        let cascade = deferredDisposalCascade
        deferredDisposalCascade = nil
        lifecycleLock.unlock()

        // A cascade deferred behind an admitted foreign hook runs only now.
        for vm in cascade?() ?? [] { vm.dispose() }
        _onDispose()
        // R13.3 step 7: the graph release (R17.1).
        _releaseReactiveGraph()
        disposeOwnedResources()

        lifecycleLock.lock()
        let shouldComplete = !triggersDisposed
        var shouldCompleteProperties = false
        // The commands built so far. A getter that runs after this section sees `triggersDisposed` and builds its command
        // disposed (#1609), so these are the only commands that need disposing here.
        let builtCommands = [
            builtSelectCommand, builtDeselectCommand, builtSelectNextCommand,
            builtSelectPreviousCommand, builtReconstructCommand,
        ].compactMap { $0 }
        if shouldComplete {
            triggersDisposed = true
            if activePropertyNotifications == 0 {
                shouldCompleteProperties = true
            } else {
                propertyNotificationTeardownPending = true
            }
        }
        lifecycleLock.unlock()

        if shouldComplete {
            statusTriggerSubject.send(completion: .finished)
            backgroundErrorsSubject.send(completion: .finished)
            selectionTriggerSubject.send(completion: .finished)
            if shouldCompleteProperties {
                propertyChangedSubject.send(completion: .finished)
                _releaseAnnouncementNodes()
            }
        }

        for command in builtCommands {
            command.dispose()
        }
    }

    // ── Transition table (fixture-driven, LIFE-011) ─────────────────────
    //
    // Delegates to `LifecycleTransitionTable`, which decodes the bundled
    // `lifecycle-transitions.json` fixture — the cross-flavor source of truth.
    // The hand-rolled switch is replaced so Swift cannot drift from the
    // canonical table the way C#/Python/TypeScript cannot.

    private func _isLegalTransition(
        from current: ConstructionStatus,
        operation: String
    ) -> Bool {
        LifecycleTransitionTable.shared.isLegal(from: current, operation: operation)
    }
}
