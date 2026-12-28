//
// ReactiveDerived — computed and memo nodes (R3.2, R3.9, R3.11): their
// evaluation, error state and cycles (R6.4, R16), and their reads (R5.4,
// R5.6).
//
// Threads: only the thread that holds the drain stores an outcome (R18.1). A
// read on another thread takes the drain when it is free. Otherwise it returns
// the value of a clean node, and calls the function of any other node without
// storing the result (R18.4). The state is under the graph lock, as every
// node's is (ReactiveNode.swift).
//
import Foundation

/// The bookkeeping of a computed or memo node: a node that is also a
/// consumer.
class ReactiveDerivedNode: ReactiveNode {
    enum Color {
        case clean
        case check
        case dirty
    }

    /// The state of a derived node, under the graph lock.
    final var derived = DerivedState()

    struct DerivedState {
        /// The nodes that the last evaluation read, in read order (R5.2).
        var sources: [ReactiveNode] = []
        var color = Color.dirty
        /// True once the node has an outcome, a value or an error (R6.5).
        var evaluated = false
        /// The settle that last failed the node: a failed node is evaluated
        /// again at most once per settle (R3.9).
        var errorSettle: UInt64 = 0
        var isActivated = false
    }

    var sources: [ReactiveNode] { ReactiveGraph.shared.withLock { _ in derived.sources } }
    var color: Color { ReactiveGraph.shared.withLock { _ in derived.color } }
    var evaluated: Bool { ReactiveGraph.shared.withLock { _ in derived.evaluated } }

    /// A published computed of an activated owner (R6.4 i). The owner's
    /// activation sets it before the cascade, so that from then on a read is
    /// memoized (R3.9, `ReactiveActivation`).
    var isActivated: Bool {
        get { ReactiveGraph.shared.withLock { _ in derived.isActivated } }
        set { ReactiveGraph.shared.withLock { _ in derived.isActivated = newValue } }
    }

    override var isPublished: Bool { kind == .computed && isActivated && hasOwner }

    override var hasOutcome: Bool { derived.evaluated }

    /// An eager node is brought up to date by every settle that marks it
    /// (R6.4): a published computed of an activated owner, or a node that a
    /// command or a reaction reads.
    var isEager: Bool {
        !isOwnerDisposed && (isActivated || !liveFrameObservers.isEmpty)
    }

    /// True while the node's function runs on this thread: a read of the node
    /// then closes a cycle (R16.8).
    var isEvaluating: Bool { ReactiveThread.current.evaluating.contains(index) }

    /// True while a read returns a stored value without evaluating the node
    /// (R3.9): what the staleness check compares (R19.1).
    var isMemoized: Bool {
        ReactiveGraph.shared.withLock { _ in isUpToDate && !state.isReleased }
    }

    /// A read returns the stored value. Runs under the graph lock.
    final var isUpToDate: Bool {
        derived.evaluated && derived.color == .clean && state.error == nil
    }

    /// Evaluates the node and commits its outcome (R3.9, R6.4, R16.1).
    func evaluate() {
        preconditionFailure("ReactiveDerived overrides evaluate()")
    }

    /// The staleness check of a memoized node (R19.1): true when its function
    /// returns another value now, although no node that it read changed. It
    /// changes nothing.
    func changedUntracked() -> Bool { false }

    /// Removes `node` from the sources: the graph release of `node` (R17.1).
    /// Runs under the graph lock.
    func dropSource(_ node: ReactiveNode) {
        derived.sources.removeAll { $0 === node }
    }

    /// R17.1: the edges to the sources are removed. A node of a disposed
    /// owner is never evaluated again (R5.6).
    override func releaseSources(_ released: inout [Any]) {
        for source in derived.sources { source.unlink(index) }
        released.append(derived.sources)
        derived.sources = []
        derived.color = .clean
    }

    /// Brings the node up to date: verifies "check" sources first, and
    /// evaluates when dirty (R6.4, R3.9). Call it on the thread that holds the
    /// drain. Returns the cycle when the node, or a source it checks, is
    /// evaluating (R16.8).
    @discardableResult
    func refresh(forRead: Bool) -> ReactiveReadFailure? {
        if isOwnerDisposed { return nil }
        if isEvaluating { return ReactiveReadFailure.closingCycle(at: self) }
        let checked = ReactiveGraph.shared.withLock { graph in
            derived.color == .check ? (derived.sources, graph.commits) : nil
        }
        if let (sources, commits) = checked {
            for case let source as ReactiveDerivedNode in sources {
                if let cycle = source.refresh(forRead: false) { return cycle }
                if color != .check { break }
            }
            ReactiveGraph.shared.withLock { graph in
                guard derived.color == .check else { return }
                // A commit without the drain can have marked a source again
                // after its check (R18.2): the node is then evaluated.
                derived.color = graph.commits == commits ? .clean : .dirty
            }
        }
        if ReactiveGraph.shared.withLock({ mustEvaluate($0, forRead: forRead) }) { evaluate() }
        return nil
    }

    /// True for a dirty node, and for one in error state on a read, at most
    /// once per settle (R3.9, R6.4).
    private func mustEvaluate(_ graph: ReactiveGraphState, forRead: Bool) -> Bool {
        if derived.color == .clean, forRead, state.error != nil {
            let failedInThisSettle =
                graph.settling && derived.errorSettle == graph.settleCounter
            if !failedInThisSettle { derived.color = .dirty }
        }
        return derived.color == .dirty
    }

    /// Commits an evaluation that failed with `failure` (R16.1, R16.2). The
    /// change into error state, or to a different error, is a change. Swift
    /// has no stream-fed route (§4.7), so it is not reported (R16.3). Runs
    /// under the graph lock.
    final func fail(
        with failure: ReactiveError, _ graph: inout ReactiveGraphState, _ released: inout [Any]
    ) {
        derived.errorSettle = graph.settling ? graph.settleCounter : 0
        // An error is an outcome, as a value is: without this flag a node that
        // only ever fails would be announced on every settle (R6.5, R16.2).
        derived.evaluated = true
        let changed = state.error != failure
        state.error = failure
        guard changed else { return }
        state.version += 1
        markObservers(&graph, &released)
    }

    /// Evaluates the baseline of an activated computed: no change and no
    /// announcement (R4.1 step 3, R16.3), or, when not `isSilent`, a change
    /// that the next settle announces. Call it on the thread that holds the
    /// drain.
    func baseline(isSilent: Bool = true) {
        if isOwnerDisposed { return }
        // An earlier baseline of the same activation may have pulled the node
        // already (at most once, R6.4).
        let isDue = ReactiveGraph.shared.withLock { graph -> Bool in
            if !isSilent { graph.openEpoch() }
            if derived.evaluated && derived.color == .clean { return false }
            derived.color = .dirty
            return true
        }
        if isDue { evaluate() }
        if isSilent { rebase() }
    }
}

/// A computed or a memo with its value (R3.2, R3.11).
final class ReactiveDerived<Value>: ReactiveDerivedNode {
    /// The last value; `nil` until the first evaluation that returns one.
    /// Under the graph lock, as every stored property below.
    private var stored: Value?
    let equality: ReactiveEquality<Value>
    /// The node's function. It receives the previous value (R3.11). The
    /// graph release drops it once the node has an outcome (R17.1): a node of
    /// a disposed owner then returns that outcome, and only one that was
    /// never evaluated still calls its function (R5.6).
    private var compute: ((Value?) -> Value)?
    private var snapshotValue: Value?

    init(
        _ kind: Kind = .computed, owner: (any ReactiveOwner)?, name: String,
        equality: ReactiveEquality<Value>, compute: @escaping (Value?) -> Value
    ) {
        self.equality = equality
        self.compute = compute
        super.init(kind, owner: owner, name: name)
    }

    convenience init(
        _ kind: Kind = .computed, owner: (any ReactiveOwner)?, name: String,
        compute: @escaping (Value?) -> Value
    ) where Value: Equatable {
        self.init(kind, owner: owner, name: name, equality: .equatable, compute: compute)
    }

    var value: Value? { ReactiveGraph.shared.withLock { _ in stored } }

    override func releaseSources(_ released: inout [Any]) {
        super.releaseSources(&released)
        guard derived.evaluated, let function = compute else { return }
        released.append(function)
        compute = nil
    }

    /// What one evaluation starts from.
    private struct Start {
        let compute: (Value?) -> Value
        let previous: Value?
        /// The previous outcome is a value, so an equality decides.
        let hadValue: Bool
        /// The commits so far (R18.2).
        let commits: UInt64
    }

    override func evaluate() {
        let start = ReactiveGraph.shared.releasing { graph, released -> Start? in
            // A released node has no function; its owner is disposed, so it is
            // never evaluated (R5.6).
            guard let compute else { return nil }
            touch(&graph, &released)
            return Start(
                compute: compute, previous: stored,
                hadValue: derived.evaluated && state.error == nil, commits: graph.commits)
        }
        guard let start else { return }
        // A library change that the function made commits once the outermost
        // evaluation returned (R15.2, `ReactiveLibrary`).
        defer { ReactiveLibrary.commitDeferredNatives() }
        var reads: ReactiveTracker?
        let (next, failure) = evaluating {
            ReactiveTracking.run(.derived(self), evaluation: true, ended: { reads = $0 }) {
                start.compute(start.previous)
            }
        }
        // Clean before the equality runs: a read of the node inside it returns
        // the previous value instead of evaluating the node again (R6.10).
        ReactiveGraph.shared.withLock { _ in derived.color = .clean }
        // R16.7, R16.8: a frame that a write or a cycle failed ends in error
        // state, and the value that its function returned is discarded.
        var outcome = Result<Value, ReactiveError>.success(next)
        if let failure { outcome = .failure(failure) }
        var changed: Bool?
        if failure == nil, start.hadValue, let previous = start.previous {
            changed = !equality.compare(previous, next)
        }
        ReactiveGraph.shared.releasing { graph, released in
            store(outcome, compared: changed, &graph, &released)
            // R18.2: a source that another thread committed during the run is
            // not in the outcome. The node stays dirty, and the settle that
            // the commit requests evaluates it again.
            if graph.commits != start.commits, reads?.isOutdated == true {
                derived.color = .dirty
            }
        }
        withExtendedLifetime(reads) {}
    }

    /// Stores the outcome of an evaluation; `compared` is what the equality
    /// found, `nil` when none ran. Runs under the graph lock.
    private func store(
        _ outcome: Result<Value, ReactiveError>, compared: Bool?,
        _ graph: inout ReactiveGraphState, _ released: inout [Any]
    ) {
        switch outcome {
        case .failure(let failure):
            fail(with: failure, &graph, &released)
        case .success(let next):
            derived.evaluated = true
            state.error = nil
            guard compared ?? true else { return }
            if let stored { released.append(stored) }
            stored = next
            state.version += 1
            if compared != nil { state.comparedChange = (state.version - 1, state.version) }
            markObservers(&graph, &released)
        }
    }

    /// Runs `body`, which calls the node's function, as an evaluation of the
    /// node on this thread (R16.8).
    private func evaluating<T>(_ body: () -> T) -> T {
        let thread = ReactiveThread.current
        thread.evaluating.insert(index)
        defer { thread.evaluating.remove(index) }
        return body()
    }

    /// The function runs in a probe frame, and so do the comparisons, so what
    /// they read is no consumer read and queues no further check. A frame that
    /// a write or a cycle failed decides nothing.
    ///
    /// The values compare by the node's equality. It finds a new object or
    /// closure different although nothing changed, so a difference counts
    /// only when the function gives one value twice: a second call then
    /// equals the first. This takes the place of the structural pass of R19.1:
    /// a `Mirror` child of an `unowned` property traps once its object is
    /// released, and the check must not end the process.
    override func changedUntracked() -> Bool {
        let current = ReactiveGraph.shared.withLock { _ in
            isUpToDate
                ? stored.flatMap { value in compute.map { (value: value, compute: $0) } } : nil
        }
        guard let (value, compute) = current else { return false }
        // The results are released after the frame closed, as those of an
        // evaluation are: a `deinit` may write registered state.
        var results: [Value] = []
        defer { withExtendedLifetime(results) {} }
        let (changed, failure) = ReactiveTracking.probe { () -> Bool in
            results.append(compute(value))
            if equality.compare(value, results[0]) { return false }
            results.append(compute(value))
            return equality.compare(results[0], results[1])
        }
        return failure == nil && changed
    }

    /// A tracked read (R5.4): brings the node up to date and records the edge
    /// after the pull, so the frame records the version it read (R9.2).
    ///
    /// Swift computed functions cannot throw (R16.8, §6 question 18). Inside
    /// an evaluation, a read that fails returns the node's last value and fails
    /// the running frame; a read that closes a cycle fails every frame of the
    /// cycle. Outside every evaluation, or with no last value, it traps.
    func read() -> Value { plain(resolve(tracked: true)) }

    /// An untracked read (R3.11, R5.5): brings the node up to date and records
    /// nothing. It fails as `read()` does.
    func peek() -> Value { plain(resolve(tracked: false)) }

    /// The throwing read of §4.5 (`Reactive.read`): a node in error state
    /// throws its error, and a read that closes a cycle throws
    /// `ReactiveError.cycle` (R16.1, R16.8). The node whose evaluation was
    /// read again still fails, also when the caller catches the error.
    func readThrowing() throws -> Value {
        try throwing(resolve(tracked: true))
    }

    /// A read of a registered computed whose owner is not activated (R3.10):
    /// the function is called directly. The call has no frame of its own and
    /// memoizes nothing, so its reads, the invalidation node first, belong to
    /// the caller's frame. A read of the node during the call closes a cycle
    /// (R16.8); with no last value that traps, as `read()` does.
    func readUnactivated() -> Value { plain(callDirectly(tracked: true)) }

    /// The throwing form of `readUnactivated()` (`Reactive.read`).
    func readUnactivatedThrowing() throws -> Value {
        try throwing(callDirectly(tracked: true))
    }

    /// The value of a plain read. A failure inside an evaluation returns the
    /// last value and fails the running frames; outside every evaluation, or
    /// with no last value, it traps (R16.8).
    private func plain(_ outcome: Outcome) -> Value {
        switch outcome {
        case .value(let value):
            return value
        case .failure(let failure):
            guard ReactiveTracking.failRunningFrames(failure), let value else {
                preconditionFailure(failure.error.description)
            }
            return value
        }
    }

    private func throwing(_ outcome: Outcome) throws -> Value {
        switch outcome {
        case .value(let value): return value
        case .failure(let failure): throw failure.error
        }
    }

    /// The outcome of a read: a value, or a failure.
    private enum Outcome {
        case value(Value)
        case failure(ReactiveReadFailure)
    }

    /// The outcome of a read: a value, the node's error, or a cycle.
    private func resolve(tracked: Bool) -> Outcome {
        // R5.6: a node of a disposed owner returns its last outcome, with no
        // edge.
        if isOwnerDisposed { return lastOutcome(tracked: tracked) }
        if isEvaluating {
            // R16.8: the reader that closes a cycle records its edge first, so
            // every node of the cycle recovers when the cycle opens.
            if tracked { ReactiveTracking.track(self) }
            return .failure(.closingCycle(at: self))
        }
        let tracker = tracked ? ReactiveThread.current.tracker : nil
        if let value = upToDateValue(tracker) { return .value(value) }
        // R19.1: a probe changes no version and marks no dependent. It calls a
        // node that this read would evaluate directly, and keeps the value.
        if let probe = ReactiveThread.current.probe {
            if let known = probe.values[index], let value = known as? Value { return .value(value) }
            let outcome = callDirectly(tracked: false)
            if case .value(let value) = outcome { probe.values.updateValue(value, forKey: index) }
            return outcome
        }
        let stored = ReactiveGate.tryHold { () -> Outcome in
            let cycle = refresh(forRead: true)
            if tracked { ReactiveTracking.track(self) }
            if let cycle { return .failure(cycle) }
            return lastOutcome(tracked: tracked)
        }
        return stored ?? foreignOutcome(tracker)
    }

    /// The value of a node that is up to date, on any thread, or `nil`. The
    /// read is recorded in the same step.
    private func upToDateValue(_ tracker: ReactiveTracker?) -> Value? {
        ReactiveGraph.shared.withLock { _ in
            guard isUpToDate, let stored else { return nil }
            tracker?.record(self)
            return stored
        }
    }

    /// R18.4: a read of a node that is not up to date while another thread
    /// holds the drain. Its function runs here, and the result is not stored,
    /// so no edge and no version changes. A frame that encloses the read
    /// records the node first, so a later change finds the frame; the drainer
    /// is asked to bring the node up to date, which the frame now needs (R6.4).
    private func foreignOutcome(_ tracker: ReactiveTracker?) -> Outcome {
        if let tracker {
            ReactiveGraph.shared.withLock { _ in tracker.record(self) }
            ReactiveDrain.requestUpdate(of: self)
            if let value = upToDateValue(nil) { return .value(value) }
        }
        let start = ReactiveGraph.shared.withLock { _ in (stored, compute) }
        guard let compute = start.1 else { return lastOutcome(tracked: false) }
        let (result, failure) = evaluating {
            ReactiveTracking.detached(self) { compute(start.0) }
        }
        if let failure { return .failure(ReactiveReadFailure(error: failure, cycle: nil)) }
        return .value(result)
    }

    private func lastOutcome(tracked: Bool) -> Outcome {
        let (error, value) = ReactiveGraph.shared.withLock { _ in (state.error, stored) }
        if let error { return .failure(ReactiveReadFailure(error: error, cycle: nil)) }
        if let value { return .value(value) }
        return callDirectly(tracked: tracked)
    }

    /// Calls the function directly, without memoizing (R3.10): for a computed
    /// whose owner is not activated, for a node of a disposed owner that was
    /// never evaluated, which has no last value (R5.6), and for a node that is
    /// not up to date inside a probe (R19.1). The call is no frame of its own:
    /// its reads belong to the caller's frame. A read of the node during the
    /// call is a cycle (R16.8).
    private func callDirectly(tracked: Bool) -> Outcome {
        if isEvaluating { return .failure(.closingCycle(at: self)) }
        let (value, function) = ReactiveGraph.shared.withLock { _ in (stored, compute) }
        // The graph release keeps the function of a node with no outcome.
        guard let function else { preconditionFailure("\(entryName) has no value") }
        let (result, failure) = evaluating {
            ReactiveTracking.runDirectly(self, tracked: tracked) { function(value) }
        }
        if let failure { return .failure(ReactiveReadFailure(error: failure, cycle: nil)) }
        return .value(result)
    }

    override func exchangeSnapshotValue(keeping: Bool) -> Any? {
        defer { snapshotValue = keeping ? stored : nil }
        return snapshotValue
    }

    override func snapshotComparison() -> () -> Bool {
        guard let snapshotValue, let stored else { return { false } }
        return { [equality] in equality.compare(snapshotValue, stored) }
    }
}

/// A read that failed: the node's error, or a cycle that the read closed.
struct ReactiveReadFailure {
    let error: ReactiveError
    /// The evaluating node that the read found again (R16.8).
    let cycle: ReactiveDerivedNode?

    /// The cycle closed at `node`, which was read during its own evaluation.
    /// That evaluation fails with the cycle error even when its function
    /// catches it: a cycle cannot be hidden (R16.8).
    static func closingCycle(at node: ReactiveDerivedNode) -> ReactiveReadFailure {
        let error = ReactiveError.cycle("\(node.entryName) was read during its own evaluation")
        ReactiveTracking.failEvaluation(of: node, with: error)
        return ReactiveReadFailure(error: error, cycle: node)
    }
}
