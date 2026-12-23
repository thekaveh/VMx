//
// ReactiveDiagnostics — the development diagnostics of registered reactive
// state (phase 8, internal): the report sink with its "once" memory, the
// later task on the diagnostics scheduler, the checks, `Reactive.explain` and
// the structural equality.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3.17: R19.1
// (staleness), R19.3 (hand-written notification), R19.4 (`explain`), R19.6
// (errors in predicates), R19.7 (writes to a view-model that is not
// activated), R19.8 (equal keys), R19.11 to R19.13 (switch, sink, scheduler,
// override). The drain reports its overflow through `deliver` (R9.6, §4.5,
// ReactiveDrain.swift). R19.2, R19.9 and R19.10 have no Swift case: Swift has
// no runtime list of getters, every wrapper binds before activation, and the
// compiler refuses an asynchronous effect.
//
// A diagnostic changes no value and no announcement, as long as a computed's
// function only reads: the staleness check calls it again, so its other
// effects happen again (`ReactiveTracking.probe`). Each hook reads the switch
// of the view-model concerned first (R19.11), so with it off nothing is
// reported, scheduled or allocated. A check that calls a computed's function
// runs in the later task, never inside a read or an activation (R19.12).
//
// Lock order: `ReactiveDiagnostics` has one leaf lock. No user code runs, no
// other lock is taken and no reference that the state drops is released while
// it is held: a report builds its text and calls the sink after it.
//
import Combine
import Foundation

/// One node that the last evaluation of a computed read (R19.4).
struct ExplainEntry {
    /// The view-model that owns the node, or the node itself when it has no
    /// owner: a property of a library object that is not a view-model, or a
    /// command.
    let owner: AnyObject
    let name: String
}

extension Reactive {
    /// Receives each development report (R19.12); `nil` passes it to
    /// `debugPrint`. It runs untracked and outside every lock. A report made
    /// inside an evaluation frame reaches it in the later task, so it may
    /// write registered state. A test that sets it resets it to `nil`
    /// afterwards.
    static var reportSink: ((String) -> Void)? {
        get { ReactiveDiagnostics.shared.sink }
        set { ReactiveDiagnostics.shared.replaceSink(newValue) }
    }

    /// Forgets which reports were made, so each can be made again (R19.12).
    static func resetReports() {
        ReactiveDiagnostics.shared.forgetReports()
    }

    /// Runs the later tasks of the diagnostics as zero-delay actions of
    /// `scheduler` (R19.12): a test passes a `VirtualTimeScheduler` and
    /// advances it by zero.
    static func setDiagnosticsScheduler<S: Scheduler>(_ scheduler: S) {
        ReactiveDiagnostics.shared.replaceScheduler { scheduler.schedule($0) }
    }

    /// Returns the later tasks to `DispatchQueue.main` (R19.12, §4.5).
    static func resetDiagnosticsScheduler() {
        ReactiveDiagnostics.shared.replaceScheduler(ReactiveDiagnostics.mainQueue)
    }

    /// The nodes that the last evaluation of the registered computed `name`
    /// of `vm` read, in read order, without the invalidation nodes (R19.4,
    /// informative). Empty for any other name, and before the activation. It
    /// evaluates nothing, and it works with the diagnostics off.
    static func explain(_ vm: ComponentVMBase, _ name: String) -> [ExplainEntry] {
        guard let entry = vm._reactiveComputeds.first(where: { $0.name == name }) else { return [] }
        return entry.node.sources.filter { $0.kind != .invalidation }.map { source in
            let owner: AnyObject? = source.owner
            return ExplainEntry(owner: owner ?? source, name: source.name)
        }
    }
}

/// The process-wide state of the diagnostics behind one leaf lock, and the
/// hooks that the reactive layer calls.
final class ReactiveDiagnostics: @unchecked Sendable {
    static let shared = ReactiveDiagnostics()

    /// Runs an action later: a scheduler with its type erased.
    typealias Schedule = (@escaping () -> Void) -> Void

    static let mainQueue: @Sendable (@escaping () -> Void) -> Void = {
        DispatchQueue.main.schedule($0)
    }

    /// What one report is about: each is made once per kind, class and name
    /// (R19.12).
    private struct Report: Hashable {
        enum Kind {
            case staleness
            case handWrittenSend
            case predicate
            case inactiveWrite
            case equalKey
        }

        let kind: Kind
        /// The class. Two classes of one name in different scopes are two.
        let type: ObjectIdentifier
        /// The property, or the case of the error; empty for a report about
        /// the class.
        let name: String

        init(_ kind: Kind, _ type: Any.Type, _ name: String = "") {
            self.kind = kind
            self.type = ObjectIdentifier(type)
            self.name = name
        }
    }

    /// What the later task does. It holds nodes and view-models weakly, so a
    /// waiting check extends no lifetime.
    private enum Check {
        /// R19.1: one check of a memoized computed.
        case staleness(ReactiveWeak<ReactiveDerivedNode>)
        /// R19.7: one check of a view-model that was written.
        case inactiveWrite(ReactiveWeak<ComponentVMBase>)
        /// A report made inside an evaluation frame, with the switch of its
        /// owner's hub.
        case delivery(String, isOn: Bool)
    }

    /// A check that waits, with the index of the node that identifies it: the
    /// computed's, or for a view-model the invalidation node of its first
    /// computed. `nil` for a delivery.
    private struct Waiting {
        let id: UInt64?
        let check: Check

        /// The object to check, `nil` once it is released.
        var target: AnyObject? {
            switch check {
            case .staleness(let node): return node.object
            case .inactiveWrite(let vm): return vm.object
            case .delivery: return ReactiveDiagnostics.shared
            }
        }
    }

    private struct State {
        var sink: ((String) -> Void)?
        var schedule: Schedule = ReactiveDiagnostics.mainQueue
        var reported: Set<Report> = []
        /// The checks of the next later task, in the order they were noted,
        /// at most one per node or view-model.
        var waiting: [Waiting] = []
        var waitingIDs: Set<UInt64> = []
        var isScheduled = false
        /// The checks of released objects are dropped when this many wait, so
        /// a process whose scheduler never runs keeps no more than its live
        /// objects.
        var pruneAt = State.pruneFloor
        static let pruneFloor = 64
    }

    private let lock = NSLock()
    private var state = State()

    // ── The settings (R19.12) ───────────────────────────────────────────

    var sink: ((String) -> Void)? { lock.withLock { state.sink } }

    func replaceSink(_ sink: ((String) -> Void)?) {
        // The replaced sink is released after the lock.
        _ = lock.withLock { () -> ((String) -> Void)? in
            defer { state.sink = sink }
            return state.sink
        }
    }

    func forgetReports() {
        lock.withLock { state.reported.removeAll() }
    }

    /// The checks that wait stay, and the next check schedules a task on the
    /// new scheduler, also when the replaced one never runs its task.
    func replaceScheduler(_ schedule: @escaping Schedule) {
        // The replaced scheduler is released after the lock.
        _ = lock.withLock { () -> Schedule in
            defer {
                state.schedule = schedule
                state.isScheduled = false
            }
            return state.schedule
        }
    }

    /// The number of checks that wait for the later task, for tests.
    var waitingChecks: Int { lock.withLock { state.waiting.count } }

    // ── Reports (R19.12) ────────────────────────────────────────────────

    /// Makes `report` unless it was made before or the switch of `owner` is
    /// off (R19.11). `message` builds the text after the lock, and only for a
    /// report that is made.
    private static func reportOnce(
        _ report: Report, owner: (any ReactiveOwner)?, _ message: () -> String
    ) {
        guard Reactive.developmentDiagnostics(for: owner),
            shared.lock.withLock({ shared.state.reported.insert(report).inserted })
        else { return }
        deliver(message(), owner: owner)
    }

    private static func isReported(_ report: Report) -> Bool {
        shared.lock.withLock { shared.state.reported.contains(report) }
    }

    /// Passes `message`, a report about `owner`, to the sink. Inside an
    /// evaluation frame the later task passes it: a sink that writes there
    /// would fail the frame or trap (R16.7), which would change behavior.
    static func deliver(_ message: String, owner: (any ReactiveOwner)?) {
        guard ReactiveTracking.isEvaluating else { return send(message) }
        let isOn = owner?.developmentDiagnostics ?? Reactive.defaultDevelopmentDiagnostics
        shared.later(nil, .delivery(message, isOn: isOn))
    }

    private static func send(_ message: String) {
        ReactiveTracking.untracked {
            if let sink = shared.sink { sink(message) } else { debugPrint(message) }
        }
    }

    // ── The later task (R19.12) ─────────────────────────────────────────

    /// Adds `check` to the later task and schedules the task when none is
    /// scheduled. A check whose `id` waits already is dropped.
    private func later(_ id: UInt64?, _ check: Check) {
        // The live objects are returned, so their strong references are
        // released after the lock.
        let (schedule, _) = lock.withLock { () -> (Schedule?, [AnyObject]) in
            if let id, state.waitingIDs.contains(id) { return (nil, []) }
            let live = pruneLocked()
            if let id { state.waitingIDs.insert(id) }
            state.waiting.append(Waiting(id: id, check: check))
            guard !state.isScheduled else { return (nil, live) }
            state.isScheduled = true
            return (state.schedule, live)
        }
        schedule? { ReactiveDiagnostics.shared.runWaiting() }
    }

    /// Drops the checks of released objects once `pruneAt` checks wait, and
    /// returns the objects that are alive. Call it under the lock.
    private func pruneLocked() -> [AnyObject] {
        guard state.waiting.count >= state.pruneAt else { return [] }
        let live = state.waiting.compactMap { entry in entry.target.map { (entry, $0) } }
        state.waiting = live.map(\.0)
        state.waitingIDs = Set(state.waiting.compactMap(\.id))
        state.pruneAt = max(State.pruneFloor, 2 * live.count)
        return live.map(\.1)
    }

    /// The later task: it runs the checks that wait, each for the switch at
    /// this time.
    private func runWaiting() {
        let waiting = lock.withLock { () -> [Waiting] in
            defer {
                state.waiting = []
                state.waitingIDs = []
                state.isScheduled = false
                state.pruneAt = State.pruneFloor
            }
            return state.waiting
        }
        // #2164: acquire the reactive drain here, before a check evaluates, so
        // no check runs during a settle of another thread (R18.1, R19.12).
        for entry in waiting {
            switch entry.check {
            case .staleness(let node):
                if let node = node.object { Self.checkStaleness(of: node) }
            case .inactiveWrite(let vm):
                if let vm = vm.object { Self.checkActivation(of: vm) }
            case .delivery(let message, let isOn):
                if Reactive.developmentDiagnostics ?? isOn { Self.send(message) }
            }
        }
    }

    // ── R19.1 Staleness ─────────────────────────────────────────────────

    /// A read of the registered computed `node` of `vm` returned. A consumer
    /// read of a memoized value queues one check of the node, which the later
    /// task makes.
    static func noteRead(of node: ReactiveDerivedNode, on vm: ComponentVMBase) {
        guard Reactive.developmentDiagnostics(for: vm), ReactiveTracking.isConsumerRead,
            node.isMemoized, !isReported(Report(.staleness, type(of: vm), node.name))
        else { return }
        shared.later(node.index, .staleness(ReactiveWeak(object: node)))
    }

    private static func checkStaleness(of node: ReactiveDerivedNode) {
        guard let vm = node.owner as? ComponentVMBase, !vm._reactiveDisposalStarted,
            Reactive.developmentDiagnostics(for: vm), node.changedUntracked()
        else { return }
        reportOnce(Report(.staleness, type(of: vm), node.name), owner: vm) {
            "\(type(of: vm)).\(node.name) changed without a tracked dependency"
        }
    }

    // ── R19.3 Hand-written notification ─────────────────────────────────

    /// `vm` sends `name` outside the graph, through the helper or the
    /// local-only raise, and its development diagnostics are on. A registered
    /// name is reported: the graph announces it.
    ///
    /// The names come from the wrapper layout of the class, which is known
    /// once one view-model of the class is bound. Before, nothing is
    /// reported: finding the layout reads every stored property, which traps
    /// at an `unowned` reference to a released object.
    ///
    /// A forwarding decorator sends through the view-model it wraps, which
    /// cannot tell the decorator's call from its own. So a hand-written call
    /// for a name that only the decorator registers is not reported: the
    /// wrapped view-model may notify a plain property of that name by hand.
    static func noteSend(of name: String, on vm: ComponentVMBase) {
        guard let layout = ReactiveRegistry.shared.layout(of: type(of: vm)),
            layout.contains(where: { $0.name == name })
        else { return }
        reportOnce(Report(.handWrittenSend, type(of: vm), name), owner: vm) {
            "\(type(of: vm)).\(name): hand-written _notifyPropertyChanged of a registered name; "
                + "delete it"
        }
    }

    // ── R19.6 Reactive errors in predicates ─────────────────────────────

    /// The predicate of `command`, which runs in `frame`, wrote or closed a
    /// cycle: it reads as false (R16.7). A command whose view-model is gone is
    /// not reported: no switch is left to follow (R19.11).
    static func notePredicateFailure(
        _ error: ReactiveError, of command: any ReactiveTrackedCommand,
        _ frame: ReactiveCommandFrame
    ) {
        let owner = frame.owner
        if owner == nil && frame.hasOwner { return }
        let kind: String
        switch error {
        case .write: kind = "ReactiveError.write"
        case .cycle: kind = "ReactiveError.cycle"
        case .usage, .overflow: return
        }
        // Two assignments: Swift 6.0 finds no common type for `map` and `??`.
        let type: Any.Type
        if let owner { type = Swift.type(of: owner) } else { type = Swift.type(of: command) }
        reportOnce(Report(.predicate, type, kind), owner: owner) {
            "\(owner == nil ? command._commandLabel : "\(type)"): a command predicate raised "
                + "\(kind) (\(error)); it reads as false"
        }
    }

    // ── R19.7 Writes to a view-model that is not activated ──────────────

    /// `owner`, whose development diagnostics are on, accepted a write. When
    /// it has computeds and is not activated, the later task checks it again:
    /// a construct in the same task activates it in time.
    static func noteWrite(by owner: any ReactiveOwner) {
        guard let vm = owner as? ComponentVMBase, let first = vm._unactivatedComputeds.first,
            !isReported(Report(.inactiveWrite, type(of: vm)))
        else { return }
        shared.later(first.invalidation.index, .inactiveWrite(ReactiveWeak(object: vm)))
    }

    private static func checkActivation(of vm: ComponentVMBase) {
        let computeds = vm._unactivatedComputeds
        guard !computeds.isEmpty else { return }
        reportOnce(Report(.inactiveWrite, type(of: vm)), owner: vm) {
            "\(type(of: vm)): registered state changed while the view-model was not activated, so "
                + "its computeds (\(computeds.map(\.name).joined(separator: ", "))) were not "
                + "announced; construct, bind, own or contain it, or call activate()"
        }
    }

    // ── R19.8 Equal keys ────────────────────────────────────────────────

    /// A keyed driver of `owner` starts a load only because `key` differs from
    /// `startedKey` by `==`. Two keys of equal structure are reported; keys
    /// that the structural equality cannot decide are not.
    static func noteReload<Key: Equatable>(
        from startedKey: Key, to key: Key, owner: ComponentVMBase
    ) {
        let report = Report(.equalKey, type(of: owner))
        guard Reactive.developmentDiagnostics(for: owner), !isReported(report),
            ReactiveTracking.probe({ structurallyEqual(startedKey, key) }).0
        else { return }
        reportOnce(report, owner: owner) {
            "\(type(of: owner)): a keyed resource reloaded with a key that is structurally equal "
                + "to the key of its last load; use a value-type key, or a key whose == compares "
                + "the nested values"
        }
    }
}

extension ComponentVMBase {
    /// The computeds of this view-model while it is not activated and its
    /// disposal has not started; otherwise empty (R19.7).
    fileprivate var _unactivatedComputeds: [ReactiveComputedEntry] {
        if _reactiveDisposalStarted { return [] }
        return _reactiveLock.withLock {
            _reactiveFlags.isActivated ? [] : _reactiveStorage?.computeds ?? []
        }
    }
}

// ── Structural equality (R19.8) ─────────────────────────────────────────

/// True when `a` and `b` have the same structure: `Equatable` values that are
/// equal, one and the same object, or values of one type whose `Mirror`
/// children are equal in order, those of the superclasses included.
///
/// False also when the comparison cannot tell:
/// - at two leaves (values with no children) of a type that is not
///   `Equatable`, such as two closures;
/// - at two dictionaries or sets that are not equal by `==`, whose children
///   have no stable order;
/// - at two view-models, whose stored properties their own locks guard;
/// - 32 levels deep.
///
/// A pair of objects that was met before counts as equal, so a graph with back
/// references terminates. An `unowned` property is read as any other one, so
/// it traps once its object is released, as an `==` that reads it does.
///
/// It calls `==`, which may be user code: run it in a probe frame
/// (`ReactiveTracking.probe`).
func structurallyEqual(_ a: Any, _ b: Any) -> Bool {
    var comparison = ReactiveStructuralComparison()
    return comparison.equal(a, b, depth: 0)
}

private struct ReactiveStructuralComparison {
    private struct Pair: Hashable {
        let first: ObjectIdentifier
        let second: ObjectIdentifier
    }

    private static let depthLimit = 32

    private var pairs: Set<Pair> = []

    mutating func equal(_ a: Any, _ b: Any, depth: Int) -> Bool {
        let type = Swift.type(of: a)
        guard type == Swift.type(of: b), depth < Self.depthLimit else { return false }
        if let a = a as? any Equatable, Self.areEqual(a, b) { return true }
        if type is AnyClass {
            let (first, second) = (a as AnyObject, b as AnyObject)
            if first === second { return true }
            if first is ComponentVMBase { return false }
            let pair = Pair(first: ObjectIdentifier(first), second: ObjectIdentifier(second))
            if !pairs.insert(pair).inserted { return true }
        }
        let (first, second) = (Mirror(reflecting: a), Mirror(reflecting: b))
        guard Self.isLeaf(first) else {
            return equalChildren(first, second, depth: depth + 1)
        }
        return Self.isContainer(first) && first.children.isEmpty && second.children.isEmpty
    }

    /// The children by label and order, then those of the superclass.
    private mutating func equalChildren(_ a: Mirror, _ b: Mirror, depth: Int) -> Bool {
        guard a.children.count == b.children.count else { return false }
        for (first, second) in zip(a.children, b.children) {
            guard first.label == second.label, equal(first.value, second.value, depth: depth)
            else { return false }
        }
        guard let a = a.superclassMirror, let b = b.superclassMirror else { return true }
        return equalChildren(a, b, depth: depth)
    }

    /// True for a value with no children in any class of it, and for a
    /// dictionary or a set.
    private static func isLeaf(_ mirror: Mirror) -> Bool {
        if mirror.displayStyle == .dictionary || mirror.displayStyle == .set { return true }
        var level: Mirror? = mirror
        while let current = level {
            if !current.children.isEmpty { return false }
            level = current.superclassMirror
        }
        return true
    }

    /// True for an optional and a collection: two empty ones are equal.
    private static func isContainer(_ mirror: Mirror) -> Bool {
        switch mirror.displayStyle {
        case .optional, .collection, .dictionary, .set: return true
        default: return false
        }
    }

    private static func areEqual<T: Equatable>(_ a: T, _ b: Any) -> Bool {
        (b as? T) == a
    }
}
