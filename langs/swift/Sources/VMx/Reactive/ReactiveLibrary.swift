//
// ReactiveLibrary — the library side of registered reactive state (phase 3a,
// internal): the internal switch of native tracking, the refusal of library
// operations inside evaluation frames, and the scopes of library operations
// and publications.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3: R5.7
// (library operations run untracked and are refused inside evaluation
// frames), R5.8 (deliveries run untracked), R15.2 (one write per library
// mutation; a publication holds the drain), R16.7 and R17.4. The view-model
// classes (phase 3a) and the other library classes (phase 3b) open these
// scopes at their operations and send paths; the native nodes are in
// NativeNodes.swift and ReactiveObjectNodes.swift.
//
// The switch (proposal §7.1) is off by default. Then every scope runs its
// body directly, no getter records a read and no operation is refused, so the
// library behaves as before. A build with the compilation condition
// `VMX_NATIVE_TRACKING_DEFAULT_ON` starts with it on; #2168 turns it on.
//
import Foundation
import os

/// The process-wide switches that the library's hot paths read. They are one
/// value behind one lock, so a helper call reads them all at once.
struct ReactiveSwitchState: Sendable {
    /// `Reactive.nativeTracking`.
    var nativeTracking: Bool
    /// `Reactive.developmentDiagnostics`, the override of R19.13.
    var developmentOverride: Bool?
    /// Set when the first class that declares a wrapper is bound. Until then
    /// no name is known to be registered, and a helper call checks none
    /// (R19.3).
    var hasRegisteredNames = false

    /// The development switch of `owner` (R19.11, R19.13): the override when
    /// it is set, else the owner's switch, else the `DEBUG` default.
    func developmentDiagnostics(for owner: (any ReactiveOwner)?) -> Bool {
        developmentOverride ?? owner?.developmentDiagnostics
            ?? Reactive.defaultDevelopmentDiagnostics
    }
}

/// The storage of `ReactiveSwitchState`. Every native getter and library
/// operation reads it, also with native tracking off, so a read takes only an
/// unfair lock. `OSAllocatedUnfairLock` exists on every platform floor of the
/// package.
final class ReactiveSwitchStorage: Sendable {
    static let shared = ReactiveSwitchStorage()

    #if VMX_NATIVE_TRACKING_DEFAULT_ON
        private static let initial = true
    #else
        private static let initial = false
    #endif

    private let state = OSAllocatedUnfairLock(
        initialState: ReactiveSwitchState(nativeTracking: ReactiveSwitchStorage.initial))

    var value: ReactiveSwitchState { state.withLock { $0 } }

    /// `Reactive.nativeTracking`, which the native getters read.
    var nativeTracking: Bool { state.withLock { $0.nativeTracking } }

    func update(_ change: @Sendable (inout ReactiveSwitchState) -> Void) {
        state.withLock(change)
    }
}

extension Reactive {
    /// The internal switch of native tracking (proposal §7.1): when it is on,
    /// the view-model classes track their native nodes (R15.1), commit them
    /// before they publish (R15.2), refuse their operations inside evaluation
    /// frames and run them untracked (R5.7, R5.8), and flush their producers
    /// (R9.5, R9.8). A test that sets it restores it afterwards.
    static var nativeTracking: Bool {
        get { ReactiveSwitchStorage.shared.nativeTracking }
        set { ReactiveSwitchStorage.shared.update { $0.nativeTracking = newValue } }
    }

    /// The refusal of a library operation (R5.7, R16.7): `.write` inside an
    /// evaluation frame, which it fails, and `nil` outside every one. A
    /// throwing operation throws it, and one that cannot throw calls
    /// `preconditionFailure` with it (§4.5), before the operation changes
    /// anything.
    static func writeRefusal(_ operation: String) -> ReactiveError? {
        ReactiveTracking.refusal(operation)
    }
}

/// The scopes of the library's operations and publications. With the switch
/// off, each runs its body directly.
enum ReactiveLibrary {
    enum Kind {
        /// A lifecycle call: untracked (R5.7). The status publication of each
        /// transition inside it settles that transition's commits, so each
        /// transition is one write (R15.2).
        case call
        /// A library mutation: untracked, and one write of the native nodes
        /// it commits, settled when the outermost mutation returns (R15.2). A
        /// write that user code makes inside it settles at once, together
        /// with the native commits made before it.
        case mutation
        /// A mutation inside an open collection batch: its native commits are
        /// marked, so a read is fresh, and they settle when the outermost
        /// batch closes, after the batch's own message (R15.2), or with a
        /// write that settles before that.
        case batchedMutation
        /// A library publication: a mutation that also holds the drain until
        /// the outermost publication returns, so the entries that its
        /// observers queue are delivered after the library's own messages
        /// (R15.2). Its deliveries run untracked (R5.8).
        ///
        /// A mutation and a publication hold the drain as a write does, so
        /// they wait while another thread has it (R18.8).
        case publication
    }

    /// One open scope, from `begin` to `end`.
    private struct Scope {
        /// `nil` when the switch was off at `begin`.
        let thread: ReactiveThread?
        let kind: Kind
        /// How a mutation or a publication entered the drain (R18.8); `nil`
        /// for a call, which does not enter it.
        var entry: ReactiveGate.Entry?
        /// The tracker that `end` restores.
        let tracker: ReactiveTracker?
    }

    /// Runs `body` in a scope of `kind`. Call it holding no library lock:
    /// the scope may settle and drain when it closes.
    static func run<T>(_ kind: Kind, _ body: () throws -> T) rethrows -> T {
        try run(kind, tracking: Reactive.nativeTracking, body)
    }

    /// Runs `body` in a scope of `kind` when `tracking`, else directly: for
    /// a caller that decided by another switch (the command raises of
    /// CommandTracking.swift).
    static func run<T>(_ kind: Kind, tracking: Bool, _ body: () throws -> T) rethrows -> T {
        let scope = begin(kind, tracking: tracking)
        defer { end(scope) }
        return try body()
    }

    /// A library operation that cannot throw, `operation`: inside an
    /// evaluation frame it traps before it runs (R5.7, R16.7, §4.5);
    /// otherwise `body` runs in a scope of `kind`. It reads the switch once.
    /// Without `waits` it runs as after a refused wait (R18.2) when another
    /// thread holds the drain.
    static func trapping<T>(
        _ operation: String, _ kind: Kind, waits: @autoclosure () -> Bool = true,
        _ body: () throws -> T
    ) rethrows -> T {
        guard Reactive.nativeTracking else { return try body() }
        if let refusal = Reactive.writeRefusal(operation) {
            preconditionFailure(refusal.description)
        }
        let scope = begin(kind, tracking: true, waits: waits())
        defer { end(scope) }
        return try body()
    }

    /// A library operation that can throw, `operation`: inside an evaluation
    /// frame it throws the refusal before it runs (R5.7, R16.7); otherwise
    /// `body` runs in a scope of `kind`. It reads the switch once.
    static func refusing<T>(_ operation: String, _ kind: Kind, _ body: () throws -> T) throws -> T {
        guard Reactive.nativeTracking else { return try body() }
        if let refusal = Reactive.writeRefusal(operation) { throw refusal }
        let scope = begin(kind, tracking: true)
        defer { end(scope) }
        return try body()
    }

    private static func begin(_ kind: Kind, tracking: Bool, waits: Bool = true) -> Scope {
        guard tracking else { return Scope(thread: nil, kind: kind, tracker: nil) }
        let thread = ReactiveThread.current
        var scope = Scope(thread: thread, kind: kind, tracker: thread.tracker)
        thread.tracker = nil
        guard kind != .call else { return scope }
        scope.entry = ReactiveGate.enter(waits: waits)
        thread.libraryDepth += 1
        if scope.entry == .held, kind == .publication {
            ReactiveGraph.shared.withLock { $0.holdDrain() }
        }
        return scope
    }

    /// Closes `scope`. The outermost mutation settles its native commits and
    /// the drain runs once no publication holds it, unless a change scope is
    /// open (R7.1, R17.4) or a settle is evaluating. A scope whose wait for the
    /// drain was refused leaves both to the drainer (R18.2).
    private static func end(_ scope: Scope) {
        guard let thread = scope.thread else { return }
        thread.tracker = scope.tracker
        guard let entry = scope.entry else { return }
        thread.libraryDepth -= 1
        if entry == .held { settleAndDrain(scope, thread) }
        ReactiveGate.leave(entry)
    }

    private static func settleAndDrain(_ scope: Scope, _ thread: ReactiveThread) {
        let outermost = thread.libraryDepth == 0
        let (settle, drain) = ReactiveGraph.shared.withLock { state -> (Bool, Bool) in
            if scope.kind == .publication { state.releaseDrain() }
            guard thread.changeDepth == 0, !state.settling else { return (false, false) }
            let settles = outermost && scope.kind != .batchedMutation && state.epoch != nil
            return (settles, state.holds == 0)
        }
        if settle { ReactiveSettle.settle() }
        if drain { ReactiveDrain.drain() }
    }

    /// Commits `nodes`, native or announcement nodes, at their publication
    /// point, before anything is delivered (R15.2). It only marks the
    /// dependents; the library operation around it settles them, so call it
    /// inside one. It takes only the graph lock.
    ///
    /// Inside an evaluation frame a `publication` (an explicit republish or a
    /// helper call) commits nothing (R16.7; Swift has no stream-fed route to
    /// report on, §4.7). Any other library change that runs there, such as a
    /// lazy children factory or the disposal of a command, is marked when the
    /// outermost evaluation returns.
    static func commitNative(_ nodes: [ReactiveVersion], publication: Bool = false) {
        guard !nodes.isEmpty else { return }
        guard ReactiveTracking.isEvaluating else {
            ReactiveSettle.markNative(nodes)
            return
        }
        // A probe undoes the change (R19.1), so it commits nothing.
        let thread = ReactiveThread.current
        if !publication && thread.probe == nil { thread.deferredNative += nodes }
    }

    /// Producer order (R9.8) at a send of a library object that is not a
    /// view-model (`FormVM`, the serviced collections, `ObservableDictionary`):
    /// `send` runs after the queued announcements of `sender`, the message's
    /// sender. Such a sender queues none, so this costs one lookup; R9.8 names
    /// these send paths, so they call it.
    static func send(from sender: AnyObject, _ send: @escaping () -> Void) {
        guard Reactive.nativeTracking else { return send() }
        ReactiveDrain.sendInOrder(of: sender, send)
    }

    /// Marks the native nodes that library changes committed inside the
    /// evaluation frames of this thread, once no evaluation runs (R15.2): a
    /// lazy children factory that a getter runs changes the tree, and the
    /// nodes it commits cannot be marked while a node evaluates. Inside a
    /// settle the marks join it; otherwise they are one write of their own.
    static func commitDeferredNatives() {
        let thread = ReactiveThread.current
        guard !thread.deferredNative.isEmpty,
            !thread.records.contains(where: { $0.kind != .direct })
        else { return }
        let nodes = thread.deferredNative
        thread.deferredNative = []
        // Also with native tracking off: the raise node of a command follows
        // the switch of the tracked predicates.
        run(.mutation, tracking: true) { ReactiveSettle.markNative(nodes) }
    }

    /// Throws the refusal of `operation` inside an evaluation frame, before
    /// the operation changes anything (R5.7, R16.7).
    static func refuse(_ operation: String) throws {
        guard Reactive.nativeTracking, let refusal = Reactive.writeRefusal(operation) else {
            return
        }
        throw refusal
    }

    /// The refusal of an operation that cannot throw: it traps inside an
    /// evaluation frame (R16.7, §4.5).
    static func trap(_ operation: String) {
        guard Reactive.nativeTracking, let refusal = Reactive.writeRefusal(operation) else {
            return
        }
        preconditionFailure(refusal.description)
    }
}
