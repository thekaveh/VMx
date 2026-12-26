//
// Reactions — the reactions of a view-model (phase 6, internal): the base of
// R12 with its registration scope, its start as a drain entry, its runs, its
// stop and its removal, and the bodies of `effect`, `reaction` and
// `whileConstructed`.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R9.2
// (the drop and skip rules of a run), R12.1 to R12.11, R13.2 step 2 (a paused
// reaction is marked dirty and does not run), R13.3 step 1 and R17.1. Swift
// reaction closures cannot throw (§4.5), so R12.8, R12.12, R16.5 and R16.6
// have no Swift case; a select whose frame a write or a cycle failed (R16.7,
// R16.8) delivers nothing and keeps its reads, as R16.5 says.
//
// The lifecycle sequences, the registration and the graph release are in
// ReactiveSequences.swift.
//
// Threads: a reaction starts and runs on the thread that holds the drain
// (R18.5). A stop or a removal first waits for the drain, so no run is in
// progress, and then runs the cleanup outside it. After a refused wait
// (R18.2) a stop can meet a run of another thread: the state of a reaction
// and of its body is under the graph lock, so each cleanup runs once.
//
import Foundation

/// What one kind of reaction does at its start, its runs and its stop
/// (R12.3, R12.4, R12.6). A reaction drops its body, and with it the user's
/// closures, at the graph release (R17.1).
protocol ReactiveReactionBody: AnyObject {
    /// The start of `reaction` (`first`) or one of its runs. A run that
    /// records reads does so in the frame of `reaction`.
    func run(_ reaction: ReactiveReaction, first: Bool)
    /// The stop: takes the cleanup or the resource's release, which the
    /// caller runs once, after the graph lock. Runs under the graph lock; a
    /// value that it drops goes to `released`.
    func takeCleanup(_ released: inout [Any]) -> (() -> Void)?
}

/// The cleanup that a body keeps between its runs.
struct ReactiveCleanupSlot {
    private var cleanup: (() -> Void)?

    mutating func take() -> (() -> Void)? {
        defer { cleanup = nil }
        return cleanup
    }

    /// Keeps `cleanup`, which a run of `reaction` returned. Returns it when
    /// the run stopped or removed its own reaction, or another thread did:
    /// the caller then runs it at once, so every cleanup runs exactly once
    /// (R12.3, R12.6).
    mutating func keep(
        _ cleanup: (() -> Void)?, of reaction: ReactiveReaction
    ) -> (() -> Void)? {
        guard reaction.life.isStarted else { return cleanup }
        self.cleanup = cleanup
        return nil
    }
}

/// A reaction of a view-model (R12): the frame of an effect, a reaction or a
/// `whileConstructed` setup, with the state of R12.1, R12.9 and R12.10.
final class ReactiveReaction: ReactiveFrame {
    /// The registration scope (R12.10).
    enum Scope {
        /// Lives until the disposal of its view-model or its handle.
        case instance
        /// Registered while its view-model was Constructing, outside a run:
        /// removed when the view-model next publishes Destructed.
        case construct
        /// Registered during a run of another reaction of its view-model:
        /// removed when that reaction runs again, stops or is removed.
        case run
    }

    /// The view-model whose lifecycle the reaction follows: the ownership
    /// identity of the view-model that registered it (R3.8).
    private(set) weak var host: ComponentVMBase?
    /// An alive reaction runs in every status until the disposal starts
    /// (R12.5); every other reaction is constructed-kind (R12.1).
    let isAlive: Bool
    /// The state of the reaction, under the graph lock.
    fileprivate(set) var life: Life

    struct Life {
        fileprivate var body: (any ReactiveReactionBody)?
        fileprivate(set) var isStarted = false
        fileprivate var isRemoved = false
        /// Set by a settle that changed a node the reaction read; cleared
        /// before each run (R9.2).
        fileprivate var isDirty = false
        fileprivate var scope = Scope.instance
        /// The reaction whose run registered this one (scope `.run`).
        fileprivate weak var parent: ReactiveReaction?
        /// The reactions that this reaction's runs registered (R12.10).
        fileprivate var children: [ReactiveReaction] = []
    }

    /// A reaction of `host`, named `kind` in the overflow report (R9.6).
    init(host: ComponentVMBase, kind: String, alive: Bool, body: any ReactiveReactionBody) {
        self.host = host
        self.isAlive = alive
        self.life = Life(body: body)
        super.init(owner: host, kind: kind)
    }

    override var isReaction: Bool { true }

    var isStarted: Bool { withLife { $0.isStarted } }
    var isRemoved: Bool { withLife { $0.isRemoved } }
    var scope: Scope { withLife { $0.scope } }

    /// Runs `body` on the state under the graph lock. It must not drop a
    /// reference.
    private func withLife<T>(_ body: (inout Life) -> T) -> T {
        ReactiveGraph.shared.withLock { _ in body(&life) }
    }

    /// A stopped reaction forgets its dependencies, also those of a run that
    /// stopped it (R12.4).
    override var keepsReads: Bool { life.isStarted && super.keepsReads }

    /// The reaction whose start or run is in progress on this thread, or
    /// `nil`.
    static var running: ReactiveReaction? { ReactiveThread.current.reactionRuns.last }

    /// R12.10: registered during a run of `run`, the reaction belongs to it.
    func belong(to run: ReactiveReaction) {
        withLife { life in
            life.scope = .run
            life.parent = run
            run.life.children.append(self)
        }
    }

    /// R12.10: registered while its view-model was Constructing.
    func belongToConstruct() {
        withLife { $0.scope = .construct }
    }

    // ── Runs (R9.2) ─────────────────────────────────────────────────────

    /// Whether the reaction is paused now (R13.2 step 2), or `nil` when it is
    /// not active: not started, removed, or its view-model's disposal started
    /// (R13.3 step 1).
    private var pausedIfActive: Bool? {
        guard isStarted, !isRemoved, let host else { return nil }
        let gate = host._reactionGate
        if gate.closed { return nil }
        return gate.paused && !isAlive
    }

    /// A settle changed a node that the reaction read: it is marked dirty and
    /// one run is queued (R6.6 c). A paused reaction queues no run (R13.2
    /// step 2), and an inactive one is not marked.
    override func affected() -> ReactiveEntry? {
        guard let paused = pausedIfActive else { return nil }
        withLife { $0.isDirty = true }
        if paused { return nil }
        return entry(.run) { [self] in process() }
    }

    /// One run (R9.2): dropped when the reaction is no longer active or is
    /// paused, and skipped when it is no longer dirty. The run clears the
    /// flag first and removes the reactions that the previous run registered
    /// (R12.10); afterwards the reaction stays dirty only when a node it read
    /// changed after it read it.
    private func process() {
        guard pausedIfActive == false, withLife({ $0.takeDirty() }) else { return }
        removeChildren()
        perform(first: false)
    }

    /// Starts the reaction as one drain entry (R12.9): the writes of its
    /// first run settle at once, and the run they queue comes after the
    /// start, never inside it. The thread that holds the drain starts it, also
    /// later, after a refused wait (R18.5). Nothing starts once the
    /// view-model's disposal started (R13.3 step 1), nor outside the
    /// reaction's window (R12.1).
    func start() {
        ReactiveGate.perform { [self] in
            guard let host, withLife({ $0.begin() }) else { return }
            // Marked before the check: a stop on another thread closes the
            // window and then looks for the mark, so one of the two sees the
            // other.
            guard host._reactionGate.opens(self) else {
                withLife { $0.isStarted = false }
                return
            }
            ReactiveDrain.runAsEntry(of: host) { self.perform(first: true) }
        }
    }

    /// Runs the body as the start or a run, as the innermost run of this
    /// thread (R12.10), then applies the skip rule of R9.2.
    private func perform(first: Bool) {
        let thread = ReactiveThread.current
        thread.reactionRuns.append(self)
        withLife { $0.body }?.run(self, first: first)
        thread.reactionRuns.removeLast()
        withLife { if $0.isDirty && !changedSinceRead { $0.isDirty = false } }
    }

    // ── Stop and removal (R12.3, R12.4, R12.6, R12.10) ─────────────────

    /// Stops the reaction: the reactions that its runs registered are
    /// removed, its cleanup or resource release runs once, untracked, and it
    /// forgets its dependencies. A stopped reaction can start again.
    func stop() {
        // A run of another thread ends first (R18.5).
        let stopped = ReactiveGate.hold { _ in
            ReactiveGraph.shared.releasing { _, released in end(&released) }
        }
        guard let stopped else { return }
        Self.removeTree(stopped.children)
        if let cleanup = stopped.cleanup { ReactiveTracking.untracked(cleanup) }
    }

    /// Ends a started reaction and takes what its stop removes and runs;
    /// `nil` for one that is not started. Runs under the graph lock.
    private func end(
        _ released: inout [Any]
    ) -> (children: [ReactiveReaction], cleanup: (() -> Void)?)? {
        guard life.isStarted else { return nil }
        life.isStarted = false
        life.isDirty = false
        forgetSources(&released)
        return (life.takeChildren(), life.body?.takeCleanup(&released))
    }

    /// Removes the reaction for good, as its handle does (R12.10): it stops,
    /// releases its edges and its closures, and leaves its view-model.
    /// Idempotent.
    func remove() {
        guard !isRemoved else { return }
        stop()
        removeChildren()
        leave()
    }

    /// The removal of this reaction alone; its children are removed.
    private func leave() {
        ReactiveGraph.shared.releasing { _, released in
            guard let parent = life.parent else { return }
            parent.life.children.removeAll { $0 === self }
            released.append(parent)
        }
        release()
        host?._forgetReaction(self)
    }

    /// Removes the reactions that this reaction's runs registered (R12.10).
    private func removeChildren() {
        Self.removeTree(withLife { $0.takeChildren() })
    }

    /// Removes `reactions` and those that their runs registered, the last and
    /// the deepest first (R12.7, R12.10). The tree is walked with an explicit
    /// stack.
    private static func removeTree(_ reactions: [ReactiveReaction]) {
        var stack = reactions.map { (reaction: $0, expanded: false) }
        while let top = stack.popLast() {
            if top.expanded {
                top.reaction.leave()
                continue
            }
            stack.append((top.reaction, true))
            let children = top.reaction.withLife { $0.takeChildren() }
            stack += children.map { (reaction: $0, expanded: false) }
        }
    }

    /// The graph release (R17.1): the reaction stops, records no edge again
    /// and drops its body with the user's closures. It does not run, start
    /// or register again.
    override func release() {
        stop()
        ReactiveGraph.shared.releasing { _, released in
            life.isRemoved = true
            released += [life.takeChildren(), life.body as Any]
            life.parent = nil
            life.body = nil
        }
        super.release()
    }
}

extension ReactiveReaction.Life {
    /// Clears the dirty flag and returns it.
    fileprivate mutating func takeDirty() -> Bool {
        defer { isDirty = false }
        return isDirty
    }

    /// Marks the start, or returns `false` for a reaction that is started or
    /// removed.
    fileprivate mutating func begin() -> Bool {
        guard !isStarted, !isRemoved else { return false }
        isStarted = true
        isDirty = false
        return true
    }

    fileprivate mutating func takeChildren() -> [ReactiveReaction] {
        defer { children = [] }
        return children
    }
}

/// `effect(fn)` (R12.3): its start runs `fn` in the reaction's frame and keeps
/// the cleanup that `fn` returns; a run runs the cleanup, then `fn` again; its
/// stop runs the cleanup. An effect run is the one frame that may write.
final class ReactiveEffectBody: ReactiveReactionBody {
    private let effect: () -> (() -> Void)?
    private var cleanup = ReactiveCleanupSlot()

    init(_ effect: @escaping () -> (() -> Void)?) {
        self.effect = effect
    }

    func run(_ reaction: ReactiveReaction, first: Bool) {
        ReactiveGraph.shared.withLock { _ in cleanup.take() }?()
        let (result, _) = ReactiveTracking.run(.frame(reaction), evaluation: false, effect)
        ReactiveGraph.shared.withLock { _ in cleanup.keep(result, of: reaction) }?()
    }

    func takeCleanup(_ released: inout [Any]) -> (() -> Void)? { cleanup.take() }
}

/// `reaction(select, handler, equals:, immediate:)` (R12.4, R12.5): `select`
/// runs in the reaction's frame as an evaluation frame, and `handler` runs
/// untracked when the selected value differs from the reference.
final class ReactiveValueBody<Value>: ReactiveReactionBody {
    private let select: () -> Value
    private let handler: (Value, Value) -> Void
    private let equality: ReactiveEquality<Value>
    /// An alive reaction has no immediate run (R12.5).
    private let immediate: Bool
    /// Under the graph lock.
    private var state = State()

    private struct State {
        /// The value of the last evaluation; `nil` while stopped or before a
        /// select that succeeded.
        var reference: Value?
        /// The last delivered value, kept across a stop for `previous`
        /// (R12.4).
        var delivered: Value?
        /// An immediate start whose select failed: the first successful run
        /// makes the start's delivery (R12.4).
        var startPending = false
    }

    init(
        select: @escaping () -> Value, handler: @escaping (Value, Value) -> Void,
        equality: ReactiveEquality<Value>, immediate: Bool
    ) {
        self.select = select
        self.handler = handler
        self.equality = equality
        self.immediate = immediate
    }

    func run(_ reaction: ReactiveReaction, first: Bool) {
        // R16.5: a select whose frame failed delivers nothing and keeps its
        // reads; the next successful run takes the reference.
        guard let value = evaluate(reaction) else {
            if first { update(reaction) { $0.startPending = immediate } }
            return
        }
        let before = ReactiveGraph.shared.withLock { _ in state }
        guard let reference = before.reference, !first else {
            // The start's delivery: `previous` is the last value delivered
            // before, or `value` when nothing was (R12.4).
            let delivers = first ? immediate : before.startPending
            let kept = update(reaction) { state in
                state.reference = value
                if delivers { state.delivered = value }
                state.startPending = false
            }
            if kept && delivers { call(value, before.delivered ?? value) }
            return
        }
        // The equality is user code with its own context (R6.10).
        if equality.compare(reference, value) { return }
        // The reference is updated before the handler runs (R16.5).
        let kept = update(reaction) { state in
            state.reference = value
            state.delivered = value
        }
        if kept { call(value, reference) }
    }

    /// Changes the state, or returns `false` when another thread stopped the
    /// reaction meanwhile. The replaced values are released after the lock.
    @discardableResult
    private func update(
        _ reaction: ReactiveReaction, _ change: (inout State) -> Void
    ) -> Bool {
        ReactiveGraph.shared.releasing { _, released in
            guard reaction.life.isStarted else { return false }
            released.append(state)
            change(&state)
            return true
        }
    }

    /// Changes while stopped are not delivered: a restart takes a new
    /// reference (R12.4).
    func takeCleanup(_ released: inout [Any]) -> (() -> Void)? {
        released.append(state)
        state.reference = nil
        state.startPending = false
        return nil
    }

    /// The value that `select` returns, or `nil` when a write or a cycle
    /// failed its frame (R16.7, R16.8).
    private func evaluate(_ reaction: ReactiveReaction) -> Value? {
        let (value, failure) = ReactiveTracking.run(.frame(reaction), evaluation: true, select)
        ReactiveLibrary.commitDeferredNatives()
        return failure == nil ? value : nil
    }

    private func call(_ value: Value, _ previous: Value) {
        ReactiveTracking.untracked { handler(value, previous) }
    }
}

/// `whileConstructed(setup)` (R12.6): its start runs `setup` untracked and
/// keeps the release of the resource that `setup` returns; its stop runs that
/// release.
final class ReactiveSetupBody: ReactiveReactionBody {
    private let setup: () -> (() -> Void)?
    private var cleanup = ReactiveCleanupSlot()

    init(_ setup: @escaping () -> (() -> Void)?) {
        self.setup = setup
    }

    func run(_ reaction: ReactiveReaction, first: Bool) {
        // A setup records no dependency, so it never runs again before its
        // stop.
        guard first else { return }
        let release = ReactiveTracking.untracked(setup)
        ReactiveGraph.shared.withLock { _ in cleanup.keep(release, of: reaction) }?()
    }

    func takeCleanup(_ released: inout [Any]) -> (() -> Void)? { cleanup.take() }
}
