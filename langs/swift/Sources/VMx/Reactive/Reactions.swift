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
// Threads: a reaction's state is read and written by the thread that runs
// its view-model's lifecycle and the drain. Phase 1 supports one writing
// thread at a time; #2164 adds the threading rules of R18.
//
import Foundation

/// What one kind of reaction does at its start, its runs and its stop
/// (R12.3, R12.4, R12.6). A reaction drops its body, and with it the user's
/// closures, at the graph release (R17.1).
protocol ReactiveReactionBody: AnyObject {
    /// The start of `reaction` (`first`) or one of its runs. A run that
    /// records reads does so in the frame of `reaction`.
    func run(_ reaction: ReactiveReaction, first: Bool)
    /// The stop: the cleanup or the resource's release, which must not run
    /// again.
    func stop()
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
    private var body: (any ReactiveReactionBody)?
    private(set) var isStarted = false
    private(set) var isRemoved = false
    /// Set by a settle that changed a node the reaction read; cleared before
    /// each run (R9.2).
    private var isDirty = false
    private(set) var scope = Scope.instance
    /// The reaction whose run registered this one (scope `.run`).
    private weak var parent: ReactiveReaction?
    /// The reactions that this reaction's runs registered (R12.10).
    private var children: [ReactiveReaction] = []

    /// A reaction of `host`, named `kind` in the overflow report (R9.6).
    init(host: ComponentVMBase, kind: String, alive: Bool, body: any ReactiveReactionBody) {
        self.host = host
        self.isAlive = alive
        self.body = body
        super.init(owner: host, kind: kind)
    }

    override var isReaction: Bool { true }

    /// A stopped reaction forgets its dependencies, also those of a run that
    /// stopped it (R12.4).
    override var keepsReads: Bool { isStarted && super.keepsReads }

    /// The reaction whose start or run is in progress on this thread, or
    /// `nil`.
    static var running: ReactiveReaction? { ReactiveThread.current.reactionRuns.last }

    /// R12.10: registered during a run of `run`, the reaction belongs to it.
    func belong(to run: ReactiveReaction) {
        scope = .run
        parent = run
        run.children.append(self)
    }

    /// R12.10: registered while its view-model was Constructing.
    func belongToConstruct() {
        scope = .construct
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
        isDirty = true
        if paused { return nil }
        return entry(.run) { [self] in process() }
    }

    /// One run (R9.2): dropped when the reaction is no longer active or is
    /// paused, and skipped when it is no longer dirty. The run clears the
    /// flag first and removes the reactions that the previous run registered
    /// (R12.10); afterwards the reaction stays dirty only when a node it read
    /// changed after it read it.
    private func process() {
        guard isDirty, pausedIfActive == false else { return }
        isDirty = false
        removeChildren()
        perform(first: false)
    }

    /// Starts the reaction as one drain entry (R12.9): the writes of its
    /// first run settle at once, and the run they queue comes after the
    /// start, never inside it. Nothing starts once the view-model's disposal
    /// started (R13.3 step 1).
    func start() {
        guard !isStarted, !isRemoved, let host, !host._reactionGate.closed else { return }
        ReactiveDrain.runAsEntry(of: host) { [self] in
            isStarted = true
            isDirty = false
            perform(first: true)
        }
    }

    /// Runs the body as the start or a run, as the innermost run of this
    /// thread (R12.10), then applies the skip rule of R9.2.
    private func perform(first: Bool) {
        let thread = ReactiveThread.current
        thread.reactionRuns.append(self)
        body?.run(self, first: first)
        thread.reactionRuns.removeLast()
        if isDirty && !changedSinceRead { isDirty = false }
    }

    // ── Stop and removal (R12.3, R12.4, R12.6, R12.10) ─────────────────

    /// Stops the reaction: the reactions that its runs registered are
    /// removed, its cleanup or resource release runs once, untracked, and it
    /// forgets its dependencies. A stopped reaction can start again.
    func stop() {
        guard isStarted else { return }
        removeChildren()
        stopOwn()
    }

    /// The stop of this reaction alone.
    private func stopOwn() {
        guard isStarted else { return }
        isStarted = false
        isDirty = false
        if let body { ReactiveTracking.untracked { body.stop() } }
        forgetSources()
    }

    /// Removes the reaction for good, as its handle does (R12.10): it stops,
    /// releases its edges and its closures, and leaves its view-model.
    /// Idempotent.
    func remove() {
        guard !isRemoved else { return }
        removeChildren()
        leave()
    }

    /// The removal of this reaction alone; its children are removed.
    private func leave() {
        parent?.children.removeAll { $0 === self }
        release()
        host?._forgetReaction(self)
    }

    /// Removes the reactions that this reaction's runs registered, and
    /// theirs, the last and the deepest first (R12.7, R12.10). The tree is
    /// walked with an explicit stack.
    private func removeChildren() {
        var stack = children.map { (reaction: $0, expanded: false) }
        children = []
        while let top = stack.popLast() {
            if top.expanded {
                top.reaction.leave()
                continue
            }
            stack.append((top.reaction, true))
            stack += top.reaction.children.map { (reaction: $0, expanded: false) }
            top.reaction.children = []
        }
    }

    /// The graph release (R17.1): the reaction stops, records no edge again
    /// and drops its body with the user's closures. It does not run, start
    /// or register again.
    override func release() {
        stopOwn()
        isRemoved = true
        children = []
        parent = nil
        body = nil
        super.release()
    }
}

/// `effect(fn)` (R12.3): its start runs `fn` in the reaction's frame and keeps
/// the cleanup that `fn` returns; a run runs the cleanup, then `fn` again; its
/// stop runs the cleanup. An effect run is the one frame that may write.
final class ReactiveEffectBody: ReactiveReactionBody {
    private let effect: () -> (() -> Void)?
    private var cleanup: (() -> Void)?

    init(_ effect: @escaping () -> (() -> Void)?) {
        self.effect = effect
    }

    func run(_ reaction: ReactiveReaction, first: Bool) {
        if !first { stop() }
        let (result, _) = ReactiveTracking.run(.frame(reaction), evaluation: false, effect)
        // R12.3: a run that stopped or removed its own reaction (it disposed
        // its view-model, or called its handle) has the cleanup it returned
        // run at once, so every cleanup runs exactly once.
        guard reaction.isStarted else {
            if let result { ReactiveTracking.untracked(result) }
            return
        }
        cleanup = result
    }

    func stop() {
        let cleanup = cleanup
        self.cleanup = nil
        cleanup?()
    }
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
    /// The value of the last evaluation; `nil` while stopped or before a
    /// select that succeeded.
    private var reference: Value?
    /// The last delivered value, kept across a stop for `previous` (R12.4).
    private var delivered: Value?
    /// An immediate start whose select failed: the first successful run
    /// makes the start's delivery (R12.4).
    private var startPending = false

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
            if first { startPending = immediate }
            return
        }
        guard let reference, !first else {
            self.reference = value
            if first ? immediate : startPending { deliverStart(value) }
            startPending = false
            return
        }
        // The equality is user code with its own context (R6.10).
        if equality.compare(reference, value) { return }
        // The reference is updated before the handler runs (R16.5).
        self.reference = value
        delivered = value
        call(value, reference)
    }

    /// Changes while stopped are not delivered: a restart takes a new
    /// reference (R12.4).
    func stop() {
        reference = nil
        startPending = false
    }

    /// The value that `select` returns, or `nil` when a write or a cycle
    /// failed its frame (R16.7, R16.8).
    private func evaluate(_ reaction: ReactiveReaction) -> Value? {
        let (value, failure) = ReactiveTracking.run(.frame(reaction), evaluation: true, select)
        ReactiveLibrary.commitDeferredNatives()
        return failure == nil ? value : nil
    }

    /// The start's delivery: `previous` is the last value delivered before,
    /// or `value` when nothing was (R12.4).
    private func deliverStart(_ value: Value) {
        let previous = delivered ?? value
        delivered = value
        call(value, previous)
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
    private var release: (() -> Void)?

    init(_ setup: @escaping () -> (() -> Void)?) {
        self.setup = setup
    }

    func run(_ reaction: ReactiveReaction, first: Bool) {
        // A setup records no dependency, so it never runs again before its
        // stop.
        guard first else { return }
        let release = ReactiveTracking.untracked(setup)
        // R12.6: a setup that stopped or removed its own reaction has its
        // resource released at once.
        guard reaction.isStarted else {
            release?()
            return
        }
        self.release = release
    }

    func stop() {
        let release = release
        self.release = nil
        release?()
    }
}
