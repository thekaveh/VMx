//
// ReactiveViewModel — registered reactive state on the view-model (phase 2,
// internal): the per-view-model flags and state, the binding of the
// `Observed` and `Computed` wrappers, the owner protocol of
// `ComponentVMBase`, the start of the disposal, the forwarding decorators
// that follow an identity, and the helpers `signal`, `memo`, `invalidate`,
// `change` and `member` (phase 5: R11; the member lifecycle is in
// ComponentVMBase.swift).
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R3.1 to
// R3.11 (registration), R4.3 (no activation once the disposal started), R5.6,
// R6.2, R13.3 step 1 and R19.11 (the switch follows the hub).
//
// Lock order: each view-model's `_reactiveLock` is a leaf. It guards that
// view-model's `_reactiveFlags`, its `_reactiveStorage` and the nodes stored
// in its wrappers. No user code runs, no graph call is made, no other lock is
// taken and no reference that the state drops is released while it is held.
//
import Foundation

/// The reactive flags of one view-model, guarded by its `_reactiveLock`.
struct ReactiveVMFlags {
    /// Set when the view-model bound its wrappers (R3.1, R3.2).
    var isBound = false
    /// Set by the first activation, never reset (R4.3).
    var isActivated = false
    /// Set at the start of `dispose()` (R13.3 step 1). From here the
    /// view-model is not activated, and a node first created or bound is
    /// released (R3.4, R4.3).
    var disposalStarted = false
}

/// The registered reactive state of one view-model, created when there is
/// something to keep: bound wrappers or forwarding decorators. Every field is
/// read and written under the view-model's `_reactiveLock`.
final class ReactiveVMState {
    /// The bound computeds, in index order and by name (R3.2, R3.5, R4.1 step
    /// 3, R6.1).
    var computeds: [ReactiveComputedEntry] = []
    /// The forwarding decorators that follow this identity, held weakly
    /// (R3.8).
    var decorators: [ReactiveWeak<ComponentVMBase>] = []
    /// Set when a decorator joined this identity after its activation; the
    /// next activation trigger of the identity activates it (R3.8, R4.3).
    var hasUnactivatedDecorators = false
    /// The owner of the wrappers bound after the disposal started (R3.4).
    /// Nodes hold their owner weakly, so the state keeps it.
    var releasedOwner: ReactiveReleasedOwner?
    /// The native nodes of this view-model (R15.1, NativeNodes.swift).
    var native = ReactiveNativeTable()
    /// The node of each bound `Observed` and `Computed` wrapper, by name, for
    /// `Reactive.read(_:_:get:)` (R15.3).
    var registered: [String: ReactiveNode] = [:]
    /// The announcement nodes of this view-model, by name (R15.3,
    /// ReactiveRead.swift).
    var announcements = ReactiveNativeTable()
    /// Set when the VM-local surface completed: the announcement nodes are
    /// released, and no new one is made (R15.3, R17.1).
    var announcementsReleased = false
    /// The reactions and the other state of the graph release, made with the
    /// switch on at the first reaction, signal or memo (ReactiveSequences.swift).
    var reactionState: ReactiveReactionState?
}

/// The reactions of one view-model and what its graph release frees beyond
/// its registered nodes (R12, R17.1). Every field is read and written under
/// the view-model's `_reactiveLock`.
final class ReactiveReactionState {
    /// The reactions, in index order (R3.5). A forwarding decorator's
    /// reactions are on its identity (R3.8).
    var reactions: [ReactiveReaction] = []
    /// The reaction scope is open (R12.1). The first reaction takes it from
    /// the lifecycle, and the sequences keep it while there are reactions.
    var scopeOpen = false
    /// From the destruct pause to the stop of the constructed-kind reactions
    /// (R13.2 step 2).
    var paused = false
    /// The frames of the helper commands, held weakly (CommandTracking.swift);
    /// the graph release forgets them (R10.9, R17.1).
    var commandFrames: [ReactiveWeak<ReactiveFrame>] = []
    /// The nodes of the signals and memos, held weakly (R3.6).
    var privateNodes: [ReactiveWeak<ReactiveNode>] = []
}

/// A bound computed: its name, its node and its invalidation node (R3.2,
/// R3.10).
struct ReactiveComputedEntry {
    let name: String
    let node: ReactiveDerivedNode
    let invalidation: ReactiveVersion
}

/// The owner of a node first created or bound after its view-model's disposal
/// started (R3.4). It counts as disposed, so a read returns the initial value
/// (a computed or a memo: its function's result, not memoized), a write is
/// ignored and nothing is announced. It keeps the view-model's label.
final class ReactiveReleasedOwner: ReactiveOwner {
    let reactiveLabel: String

    init(label: String) {
        self.reactiveLabel = label
    }

    var hasPublishedDisposed: Bool { true }

    var developmentDiagnostics: Bool { false }

    var overflowHandler: ((MessageHubOverflowError) -> Void)? { nil }

    func announce(_ name: String) {}
}

extension ComponentVMBase: ReactiveOwner {
    /// True once the ownership identity published Disposed (R5.6, R6.2). A
    /// forwarding decorator follows the view-model it wraps (R3.8).
    var hasPublishedDisposed: Bool { _ownershipIdentity._hasPublishedDisposed() }

    /// `Class(name)`: this view-model's class and name (R9.6).
    var reactiveLabel: String { "\(Swift.type(of: self))(\(name))" }

    /// The switch of the hub (R19.11; the owner decision of 2026-12-13 to
    /// follow the hub): the `developmentDiagnostics` of a `MessageHub`; any
    /// other hub takes the `DEBUG` default. `Reactive.developmentDiagnostics`
    /// overrides it (R19.13).
    var developmentDiagnostics: Bool {
        (hub as? MessageHub)?.developmentDiagnostics ?? Reactive.defaultDevelopmentDiagnostics
    }

    /// The handler of a `MessageHub(diagnosticHandler:)`; `nil` for any other
    /// hub (§4.5).
    var overflowHandler: ((MessageHubOverflowError) -> Void)? {
        (hub as? MessageHub)?.reactiveDiagnosticHandler
    }

    /// One announcement through the helper: one hub message, then one
    /// VM-local name (R8.3). A forwarding decorator's helper reports through
    /// the wrapped view-model (ADR-0221). The helper makes no producer flush
    /// for it (R9.8), and reports no hand-written call (R19.3): it is the
    /// graph's own announcement.
    func announce(_ name: String) {
        let switches = ReactiveSwitchStorage.shared.value
        guard switches.nativeTracking || switches.developmentDiagnostics(for: self) else {
            _notifyPropertyChanged(name)
            return
        }
        let thread = ReactiveThread.current
        let saved = thread.graphEmission
        thread.graphEmission = (ObjectIdentifier(_ownershipIdentity), name)
        defer { thread.graphEmission = saved }
        _notifyPropertyChanged(name)
    }
}

extension ComponentVMBase {
    // ── Flags and state ─────────────────────────────────────────────────

    /// True once the first activation ran (R4).
    var _reactiveActivated: Bool {
        _reactiveLock.withLock { _reactiveFlags.isActivated }
    }

    /// True once the disposal of the ownership identity started (R13.3 step
    /// 1). A forwarding decorator follows the view-model it wraps (R3.8).
    var _reactiveDisposalStarted: Bool {
        let identity = _ownershipIdentity
        return identity._reactiveLock.withLock { identity._reactiveFlags.disposalStarted }
    }

    /// Starts the disposal (R13.3 step 1). From here this view-model is not
    /// activated, no reaction of it runs, starts or registers, and a signal,
    /// memo or wrapper first created or bound is released (R3.4, R4.3,
    /// R12.2). Each `dispose()` of the library calls it before it disposes
    /// anything, also when a membership transaction defers the rest of a
    /// container's disposal. Inside an evaluation frame it traps first, so
    /// `dispose()` changes nothing there (R5.7, R16.7). Returns whether there
    /// are reactions to tear down (R13.3 step 2).
    @discardableResult
    func _startReactiveDisposal() -> Bool {
        ReactiveLibrary.trap("dispose()")
        return _reactiveLock.withLock {
            _reactiveFlags.disposalStarted = true
            return _reactiveStorage?.reactionState?.reactions.isEmpty == false
        }
    }

    /// The state, created now when there is none. Call under `_reactiveLock`.
    func _reactiveStateLocked() -> ReactiveVMState {
        if let state = _reactiveStorage { return state }
        let state = ReactiveVMState()
        _reactiveStorage = state
        return state
    }

    /// The reaction state, created now when there is none. Call under
    /// `_reactiveLock`.
    func _reactionStateLocked() -> ReactiveReactionState {
        let state = _reactiveStateLocked()
        if let reactions = state.reactionState { return reactions }
        let reactions = ReactiveReactionState()
        state.reactionState = reactions
        return reactions
    }

    // ── Binding (R3.1, R3.2, R3.5, §4.5) ────────────────────────────────

    /// Binds every `Observed` and `Computed` wrapper of this view-model once:
    /// at its first helper call, activation or wrapper access. The wrappers
    /// bind superclass first and in declaration order, and their nodes take
    /// their indices then (R3.5). Binding announces nothing, evaluates
    /// nothing and activates nothing. A wrapper bound after the disposal
    /// started gets released nodes (R3.4). `ReactiveWrappers.declared(by:)`
    /// says why a view-model is bound before it is shared with other threads.
    func _bindReactiveWrappers() {
        if _reactiveLock.withLock({ _reactiveFlags.isBound }) { return }
        let released = _reactiveDisposalStarted ? ReactiveReleasedOwner(label: reactiveLabel) : nil
        let owner: any ReactiveOwner = released ?? self
        // The nodes are made outside the lock. When another thread binds
        // first, these are dropped after the lock.
        let bindings = ReactiveWrappers.declared(by: self).map {
            (name: $0.name, binding: $0.wrapper.binding(on: self, owner: owner, name: $0.name))
        }
        _reactiveLock.withLock {
            guard !_reactiveFlags.isBound else { return }
            _reactiveFlags.isBound = true
            guard !bindings.isEmpty else { return }
            let state = _reactiveStateLocked()
            state.releasedOwner = released
            for (name, binding) in bindings {
                binding.install()
                state.registered[name] = binding.node
                if let computed = binding.computed { state.computeds.append(computed) }
            }
        }
    }

    /// The bound computeds, in index order (R3.5).
    var _reactiveComputeds: [ReactiveComputedEntry] {
        _reactiveLock.withLock { _reactiveStorage?.computeds ?? [] }
    }

    // ── Forwarding decorators (R3.8) ────────────────────────────────────

    /// Adds this forwarding decorator to the weak list of its ownership
    /// identity, so that the identity's activation reaches it (R4.1 step 2).
    /// When the identity is activated already, its next activation trigger
    /// activates the decorator. The decorators call it at the end of their
    /// initializer. The released entries are dropped here.
    func _followReactiveIdentity() {
        let identity = _ownershipIdentity
        guard identity !== self else { return }
        // The live decorators are returned, so their strong references are
        // released after the lock.
        _ = identity._reactiveLock.withLock { () -> [ComponentVMBase] in
            let state = identity._reactiveStateLocked()
            let live = state.decorators.compactMap(\.object)
            state.decorators = (live + [self]).map { ReactiveWeak(object: $0) }
            if identity._reactiveFlags.isActivated { state.hasUnactivatedDecorators = true }
            return live
        }
    }

    /// The live forwarding decorators that follow this view-model, in the
    /// order they were made (R3.8). With `pendingOnly`, only when one joined
    /// after the activation, and then the mark is cleared. The released
    /// entries are dropped.
    func _reactiveDecorators(pendingOnly: Bool = false) -> [ComponentVMBase] {
        _reactiveLock.withLock { () -> [ComponentVMBase] in
            guard let state = _reactiveStorage else { return [] }
            if pendingOnly {
                guard state.hasUnactivatedDecorators else { return [] }
                state.hasUnactivatedDecorators = false
            }
            let live = state.decorators.compactMap(\.object)
            if live.count < state.decorators.count {
                state.decorators = live.map { ReactiveWeak(object: $0) }
            }
            // The strong references are released after the lock.
            return live
        }
    }

    // ── Private values and scopes (R3.11, R6.1, R7) ─────────────────────

    /// A private signal (R3.11): a read of `value` is tracked, an assignment
    /// is one write, and `peek()` records nothing. It is never announced. A
    /// signal created after the disposal started is released (R3.4). Inside
    /// an evaluation frame the call traps (R16.7, §4.5).
    func signal<Value: Equatable>(_ initial: Value) -> Signal<Value> {
        makeSignal(initial, equality: .equatable)
    }

    /// A private signal with a custom equality (R3.11, R6.10).
    func signal<Value>(
        _ initial: Value, equals: @escaping (Value, Value) -> Bool
    ) -> Signal<Value> {
        makeSignal(initial, equality: ReactiveEquality(equals))
    }

    /// A private memo (R3.11): evaluated lazily, when a read finds it dirty,
    /// and never announced. `evaluate` receives the previous value, `nil`
    /// before the first evaluation. A memo created after the disposal started
    /// is released: a read calls `evaluate` and memoizes nothing (R3.4).
    /// Inside an evaluation frame the call traps (R16.7, §4.5).
    func memo<Value: Equatable>(_ evaluate: @escaping (Value?) -> Value) -> Memo<Value> {
        makeMemo(evaluate, equality: .equatable)
    }

    /// A private memo with a custom equality (R3.11, R6.10).
    func memo<Value>(
        _ evaluate: @escaping (Value?) -> Value, equals: @escaping (Value, Value) -> Bool
    ) -> Memo<Value> {
        makeMemo(evaluate, equality: ReactiveEquality(equals))
    }

    /// One write that evaluates the computeds `names` of this view-model
    /// again (R6.1). Each one that changed is announced, and every frame that
    /// read one of them, also as a plain call before activation, runs again
    /// (R3.10).
    ///
    /// Throws `ReactiveError.write` inside an evaluation frame (R16.7), and
    /// `ReactiveError.usage` for a name that is not a registered computed of
    /// this view-model (R3.3); either way it applies nothing.
    func invalidate(_ names: String...) throws {
        try ReactiveTracking.assertWritable("invalidate()")
        _bindReactiveWrappers()
        let computeds = _reactiveComputeds
        let nodes = try names.map { name in
            guard let entry = computeds.first(where: { $0.name == name }) else {
                throw ReactiveError.usage(
                    "\(reactiveLabel): '\(name)' is not a registered computed")
            }
            return entry.invalidation
        }
        try Reactive.bump(nodes)
    }

    /// Runs `body` as one change (R7): its writes settle and drain once, when
    /// the outermost scope exits. A throwing body keeps its writes, and its
    /// error is rethrown after the drain; an overflow is reported and does not
    /// replace it (R7.3, §4.5). Inside an evaluation frame it throws
    /// `ReactiveError.write` and runs nothing (R7.4).
    @discardableResult
    func change<T>(_ body: () throws -> T) throws -> T {
        try ReactiveTracking.refuseInProbe("change()")
        _bindReactiveWrappers()
        return try Reactive.change(body)
    }

    // ── Members and injection (R11, §4.5) ───────────────────────────────

    /// Registers `vm` as a member of this view-model, its owner, and returns
    /// it (R11.1). A member follows its owner's construct (after
    /// `_onConstruct`, in registration order), destruct (before
    /// `_onDestruct`, in reverse order), dispose and activation, and the tree
    /// walks visit it (R11.6, R13). It gets no parent link and no selection.
    /// A forwarding decorator registers on the view-model it wraps (R3.8).
    /// Registering it again returns it unchanged, and a view-model that
    /// `ownMember` registered keeps its place in the member list.
    ///
    /// What the call does with `vm` follows the owner's status (R11.4): a
    /// Constructed owner constructs it at once, and that error propagates
    /// with `vm` still registered; a Constructing owner constructs it in its
    /// member walk, or at once when the walk is over; a Destructing or
    /// Destructed owner constructs it at its next construct; an owner whose
    /// disposal started disposes it at once. A `vm` whose own disposal started
    /// registers nothing (R11.5). An activated owner activates it (R4.2 c).
    /// Create members after `super.init`, or in a `lazy var` first read in
    /// `init`.
    ///
    /// Throws `ReactiveError.write` inside an evaluation frame (R5.7), and
    /// `ReactiveError.usage`, registering nothing, for the owner itself,
    /// a view-model that has another owner or a container or hierarchical
    /// parent, and an owner of the owner at any depth (R11.3). The call runs
    /// untracked.
    @discardableResult
    func member<VM: ComponentVMBase>(_ vm: VM) throws -> VM {
        try ReactiveTracking.assertWritable("member()")
        try ReactiveTracking.untracked { try _ownershipIdentity._registerMember(vm) }
        return vm
    }

    /// Creates a member with this view-model's own hub and dispatcher, then
    /// registers it as `member(_:)` does (R11.2, ADR-0236 §2.3): explicit
    /// constructor injection by the owner. A forwarding decorator passes the
    /// services of the view-model it wraps. A refused view-model is not
    /// disposed.
    @discardableResult
    func member<VM: ComponentVMBase>(
        _ create: (_ hub: MessageHubProtocol, _ dispatcher: Dispatcher) -> VM
    ) throws -> VM {
        try ReactiveTracking.assertWritable("member()")
        let owner = _ownershipIdentity
        return try ReactiveTracking.untracked {
            let vm = create(owner.hub, owner.dispatcher)
            try owner._registerMember(vm)
            return vm
        }
    }

    /// The owner of a signal or a memo created now: this view-model, or a
    /// released owner once the disposal started (R3.4). A registration
    /// inside an evaluation frame traps (R16.7, §4.5).
    private func registrationOwner(_ what: String) -> any ReactiveOwner {
        do {
            try ReactiveTracking.assertWritable(what)
        } catch {
            preconditionFailure(String(describing: error))
        }
        _bindReactiveWrappers()
        if _reactiveDisposalStarted { return ReactiveReleasedOwner(label: reactiveLabel) }
        return self
    }

    private func makeSignal<Value>(
        _ initial: Value, equality: ReactiveEquality<Value>
    ) -> Signal<Value> {
        let owner = registrationOwner("signal()")
        let node = ReactiveSource(
            .signal, owner: owner, name: "signal", initial: initial, equality: equality)
        let released = owner as? ReactiveReleasedOwner
        if released == nil { keepPrivateNodes([node]) }
        return Signal(node, releasedOwner: released)
    }

    private func makeMemo<Value>(
        _ evaluate: @escaping (Value?) -> Value, equality: ReactiveEquality<Value>
    ) -> Memo<Value> {
        let owner = registrationOwner("memo()")
        let invalidation = ReactiveVersion(owner: owner, name: "memo:invalidate")
        let node = ReactiveDerived(.memo, owner: owner, name: "memo", equality: equality) {
            previous in
            invalidation.read()
            return evaluate(previous)
        }
        let released = owner as? ReactiveReleasedOwner
        if released == nil { keepPrivateNodes([node, invalidation]) }
        return Memo(node, invalidation: invalidation, releasedOwner: released)
    }

    /// Keeps `nodes`, a signal's or a memo's, weakly for the graph release
    /// (R3.6, R17.1). The released entries are dropped here. With the switch
    /// off there is no graph release, so nothing is kept.
    private func keepPrivateNodes(_ nodes: [ReactiveNode]) {
        guard Reactive.nativeTracking else { return }
        // The live nodes are returned, so their strong references are
        // released after the lock.
        _ = _reactiveLock.withLock { () -> [ReactiveNode] in
            let state = _reactionStateLocked()
            let live = state.privateNodes.compactMap(\.object)
            state.privateNodes = (live + nodes).map { ReactiveWeak(object: $0) }
            return live
        }
    }
}
