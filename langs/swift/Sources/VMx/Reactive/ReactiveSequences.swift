//
// ReactiveSequences — the reactions of a view-model in its lifecycle (phase
// 6, internal): the members `effect`, `reaction` and `whileConstructed` with
// their registration scopes (R12.2, R12.10), the steps that the construct,
// destruct and dispose sequences of ComponentVMBase.swift call (R13.1 step
// 5, R13.2 steps 2, 3 and 6, R13.3 steps 1 and 2), and the graph release
// (R17.1). The reaction kinds are in Reactions.swift.
//
// The reaction layer runs with the internal switch of native tracking on
// (proposal §7.1), as native nodes do: with it off a registration installs
// nothing and returns an inert handle, and the sequences touch nothing, so a
// view-model behaves as before. #2168 turns the switch on.
//
// Lock order: the reaction list and the scope flags live in the
// view-model's `ReactiveVMState`, under its leaf `_reactiveLock`. No user
// code runs while it is held: the starts, stops and releases run after it.
// Each start, stop and removal enters the drain by itself (Reactions.swift).
//
import Combine
import Foundation

extension ComponentVMBase {
    // ── Reactions (R12, §4.5) ───────────────────────────────────────────

    /// An effect (R12.3): `run` runs in a frame at the effect's start, and
    /// again when a value that it read changes. It may write. A
    /// constructed-kind reaction (R12.1): it starts in the construct sequence
    /// before Constructed is published, or at once while the reaction scope
    /// is open, and it stops at the start of a destruct or at the disposal.
    /// Closures that a reaction keeps capture `[unowned self]` (§4.5).
    ///
    /// A forwarding decorator registers on the view-model it wraps (R3.8). A
    /// registration after the disposal started installs nothing (R12.2).
    /// Inside an evaluation frame the call traps (R16.7, §4.5).
    @discardableResult
    func effect(_ run: @escaping () -> Void) -> ReactionHandle {
        _registerReaction("effect()", kind: "effect", alive: false) {
            ReactiveEffectBody {
                run()
                return nil
            }
        }
    }

    /// An effect whose run returns a cleanup (R12.3): a run runs the cleanup
    /// that the previous run returned, then `run` again, and the stop runs
    /// the last one. Otherwise as `effect(_:)` above. The overload is
    /// disfavored, so a closure of several statements that returns nothing
    /// is the effect above. A closure whose one expression is the cleanup
    /// names its type, `{ () -> (() -> Void)? in { … } }`; without it the
    /// compiler reports the cleanup as an unused function.
    @_disfavoredOverload
    @discardableResult
    func effect(_ run: @escaping () -> (() -> Void)?) -> ReactionHandle {
        _registerReaction("effect()", kind: "effect", alive: false) { ReactiveEffectBody(run) }
    }

    /// A reaction (R12.4): `select` runs in an evaluation frame, and
    /// `handler(value, previous)` runs untracked when the selected value
    /// changes by `==`. With `immediate`, each start also calls the handler,
    /// with the last value delivered before the previous stop, or the value
    /// itself, as `previous`. An `alive` reaction runs from the view-model's
    /// activation until its disposal starts, in every status, and has no
    /// immediate run (R12.5). Otherwise as `effect(_:)`.
    @discardableResult
    func reaction<Value: Equatable>(
        _ select: @escaping () -> Value, _ handler: @escaping (Value, Value) -> Void,
        immediate: Bool = false, alive: Bool = false
    ) -> ReactionHandle {
        _registerReaction(select, handler, equality: .equatable, immediate: immediate, alive: alive)
    }

    /// A reaction whose values compare with `equals`, a custom equality with
    /// its own context (R6.10). Otherwise as the reaction above.
    @discardableResult
    func reaction<Value>(
        _ select: @escaping () -> Value, _ handler: @escaping (Value, Value) -> Void,
        equals: @escaping (Value, Value) -> Bool, immediate: Bool = false, alive: Bool = false
    ) -> ReactionHandle {
        _registerReaction(
            select, handler, equality: ReactiveEquality(equals), immediate: immediate,
            alive: alive)
    }

    /// A setup (R12.6): `setup` runs untracked at each start, and the
    /// cancellable that it returns is cancelled at the stop. It records no
    /// dependency, so it never runs again before its stop. Otherwise as
    /// `effect(_:)`.
    @discardableResult
    func whileConstructed(_ setup: @escaping () -> (any Cancellable)?) -> ReactionHandle {
        whileConstructed { () -> (() -> Void)? in
            guard let resource = setup() else { return nil }
            return resource.cancel
        }
    }

    /// A setup whose resource is a cleanup, which runs at the stop (R12.6). A
    /// setup that returns nothing on some path writes
    /// `return nil as (() -> Void)?` (§4.5).
    @discardableResult
    func whileConstructed(_ setup: @escaping () -> (() -> Void)?) -> ReactionHandle {
        _registerReaction("whileConstructed()", kind: "whileConstructed", alive: false) {
            ReactiveSetupBody(setup)
        }
    }

    private func _registerReaction<Value>(
        _ select: @escaping () -> Value, _ handler: @escaping (Value, Value) -> Void,
        equality: ReactiveEquality<Value>, immediate: Bool, alive: Bool
    ) -> ReactionHandle {
        _registerReaction("reaction()", kind: alive ? "alive-reaction" : "reaction", alive: alive) {
            ReactiveValueBody(
                select: select, handler: handler, equality: equality,
                immediate: immediate && !alive)
        }
    }

    /// Registers a reaction on the ownership identity (R3.8, R12.2, R12.10)
    /// and starts it when its window is open: a constructed-kind reaction
    /// while the reaction scope is open, an alive one once the view-model is
    /// activated. The registration runs untracked. Its scope: during a run of
    /// another reaction of the same view-model, that run; while the
    /// view-model is Constructing, outside a run, that construct (never for an
    /// alive reaction); otherwise the instance. A keyed driver registers here
    /// too (KeyedDriver.swift).
    func _registerReaction(
        _ what: String, kind: String, alive: Bool, _ body: () -> any ReactiveReactionBody
    ) -> ReactionHandle {
        ReactiveReactions.trapInEvaluation(what)
        guard Reactive.nativeTracking else { return ReactionHandle(nil) }
        let host = _ownershipIdentity
        return ReactiveTracking.untracked {
            let window = host._reactionWindow()
            let reaction = ReactiveReaction(host: host, kind: kind, alive: alive, body: body())
            // R12.2, R13.3 step 1: after the disposal started nothing is
            // installed.
            guard let startsNow = host._addReaction(reaction, scopeOpen: window.scopeOpen) else {
                return ReactionHandle(nil)
            }
            if let run = ReactiveReaction.running, run.host === host, !run.isRemoved {
                reaction.belong(to: run)
            } else if !alive && window.constructing {
                reaction.belongToConstruct()
            }
            if startsNow { reaction.start() }
            return ReactionHandle(reaction)
        }
    }

    /// Adds `reaction` to the list in index order (R3.5) and returns whether
    /// it starts now, or `nil` once the disposal started. The first reaction
    /// takes the reaction scope from the lifecycle (`scopeOpen`); from then
    /// on the sequences keep it.
    private func _addReaction(_ reaction: ReactiveReaction, scopeOpen: Bool) -> Bool? {
        _reactiveLock.withLock {
            guard !_reactiveFlags.disposalStarted else { return nil }
            let state = _reactionStateLocked()
            if state.reactions.isEmpty {
                state.scopeOpen = scopeOpen
                state.paused = false
            }
            state.reactions.append(reaction)
            return reaction.isAlive ? _reactiveFlags.isActivated : state.scopeOpen
        }
    }

    /// Takes a removed reaction off the list (R12.10). It is released after
    /// the lock.
    func _forgetReaction(_ reaction: ReactiveReaction) {
        _ = _reactiveLock.withLock { () -> ReactiveReaction? in
            guard let state = _reactiveStorage?.reactionState,
                let position = state.reactions.firstIndex(where: { $0 === reaction })
            else { return nil }
            return state.reactions.remove(at: position)
        }
    }

    /// The reactions of this view-model, in index order (R3.5).
    var _reactions: [ReactiveReaction] {
        _reactiveLock.withLock { _reactiveStorage?.reactionState?.reactions ?? [] }
    }

    /// What the lifecycle lets the reactions do now.
    var _reactionGate: ReactiveReactionGate {
        _reactiveLock.withLock {
            let state = _reactiveStorage?.reactionState
            return ReactiveReactionGate(
                closed: _reactiveFlags.disposalStarted, paused: state?.paused ?? false,
                scopeOpen: state?.scopeOpen ?? false)
        }
    }

    /// Runs `body` on the reaction state when there are reactions, with the
    /// switch on, under `_reactiveLock`; otherwise returns `nil`.
    private func _withReactions<T>(_ body: (ReactiveReactionState) -> T) -> T? {
        guard Reactive.nativeTracking else { return nil }
        return _reactiveLock.withLock {
            guard let state = _reactiveStorage?.reactionState, !state.reactions.isEmpty else {
                return nil
            }
            return body(state)
        }
    }

    // ── The sequences (R13) ─────────────────────────────────────────────

    /// R13.1 step 5, and R13.2 after a rollback: the reaction scope opens,
    /// and the constructed-kind reactions that have not started start in
    /// index order, each as a drain entry (R12.9). A reaction that a start
    /// registers starts at its registration. Nothing starts once the
    /// disposal started (`ReactiveReaction.start()`).
    func _startConstructedReactions() {
        let constructed = _withReactions { state -> [ReactiveReaction] in
            state.scopeOpen = true
            state.paused = false
            return state.reactions.filter { !$0.isAlive }
        }
        for reaction in constructed ?? [] { reaction.start() }
    }

    /// R13.2 step 2: before Destructing is published, the constructed-kind
    /// reactions pause and the reaction scope closes. A change while paused
    /// marks a reaction dirty, and it does not run. Returns whether there are
    /// reactions to stop (step 3).
    func _pauseReactions() -> Bool {
        let paused = _withReactions { state -> Bool in
            state.scopeOpen = false
            state.paused = true
            return true
        }
        return paused ?? false
    }

    /// R13.2 step 3, and the rollback of a construct (R13.1 step 5): the
    /// reaction scope closes, and the started constructed-kind reactions
    /// stop, last in first out (R12.7). Their cleanups run while every member
    /// is still Constructed.
    func _stopConstructedReactions() {
        let constructed = _withReactions { state -> [ReactiveReaction] in
            state.scopeOpen = false
            return state.reactions.filter { !$0.isAlive }
        }
        for reaction in (constructed ?? []).reversed() { reaction.stop() }
    }

    /// R12.10, R13.2 step 6: when Destructed is published, the reactions
    /// registered during the construct that ends are removed.
    func _removeConstructScopedReactions() {
        let reactions = _withReactions { $0.reactions } ?? []
        for reaction in reactions.reversed() where reaction.scope == .construct {
            reaction.remove()
        }
    }

    /// R13.3 step 2: the reactions that started, constructed-kind and alive,
    /// are torn down, last in first out, while the children and members that
    /// they used are still alive. Call it after the disposal started, so no
    /// reaction starts again.
    func _tearDownReactions() {
        for reaction in _reactions.reversed() { reaction.stop() }
    }

    // ── The graph release (R17.1) ───────────────────────────────────────

    /// The graph release (R13.3 step 7, R17.1): every edge to and from this
    /// view-model's nodes and frames is removed, the reactions and the
    /// command frames drop their closures, and the announcement table is
    /// emptied. The nodes keep their last values, and later reads record
    /// nothing (R5.6). The decorators that follow this view-model release
    /// theirs (R3.8). The native nodes are released at the end of the
    /// disposal (`releaseNativeNodes()`), after the dispose clear. With the
    /// switch off there is nothing to release.
    func _releaseReactiveGraph() {
        guard Reactive.nativeTracking else { return }
        let taken = _reactiveLock.withLock { () -> ReactiveGraphRelease? in
            guard let state = _reactiveStorage else { return nil }
            let reactions = state.reactionState
            state.reactionState = nil
            return ReactiveGraphRelease(
                reactions: reactions?.reactions ?? [],
                frames: reactions?.commandFrames.compactMap(\.object) ?? [],
                nodes: Array(state.registered.values) + state.computeds.map(\.invalidation)
                    + (reactions?.privateNodes.compactMap(\.object) ?? []),
                decorators: state.decorators.compactMap(\.object))
        }
        guard let taken else { return }
        for reaction in taken.reactions.reversed() { reaction.release() }
        for frame in taken.frames { frame.release() }
        for node in taken.nodes { node.release() }
        _releaseAnnouncementNodes()
        for decorator in taken.decorators { decorator._releaseReactiveGraph() }
    }
}

/// What the lifecycle of a view-model lets its reactions do.
struct ReactiveReactionGate {
    /// The disposal started (R13.3 step 1).
    let closed: Bool
    /// The constructed-kind reactions are paused (R13.2 step 2).
    let paused: Bool
    /// The reaction scope is open (R12.1).
    let scopeOpen: Bool

    /// Whether `reaction` may start now.
    func opens(_ reaction: ReactiveReaction) -> Bool {
        !closed && (reaction.isAlive || scopeOpen)
    }
}

/// What the graph release of one view-model takes from its state.
private struct ReactiveGraphRelease {
    let reactions: [ReactiveReaction]
    let frames: [ReactiveFrame]
    let nodes: [ReactiveNode]
    let decorators: [ComponentVMBase]
}
