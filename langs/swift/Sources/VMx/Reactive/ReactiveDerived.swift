//
// ReactiveDerived — computed and memo nodes (R3.2, R3.9, R3.11): their
// evaluation, error state and cycles (R6.4, R16), and their reads (R5.4,
// R5.6).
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

    /// The nodes that the last evaluation read, in read order (R5.2).
    var sources: [ReactiveNode] = []
    var color = Color.dirty
    /// True once the node has an outcome, a value or an error (R6.5).
    var evaluated = false
    /// True while the node's function runs: a read of the node then closes a
    /// cycle (R16.8).
    var evaluating = false
    /// The settle that last failed the node: a failed node is evaluated again
    /// at most once per settle (R3.9).
    var errorSettle: UInt64 = 0
    /// A published computed of an activated owner (R6.4 i). The owner's
    /// activation sets it before the cascade, so that from then on a read is
    /// memoized (R3.9, `ReactiveActivation`).
    var isActivated = false

    override var isPublished: Bool { kind == .computed && isActivated && hasOwner }

    override var hasOutcome: Bool { evaluated }

    /// An eager node is brought up to date by every settle that marks it
    /// (R6.4): a published computed of an activated owner, or a node that a
    /// command or a reaction reads.
    var isEager: Bool {
        !isOwnerDisposed && (isActivated || !liveFrameObservers.isEmpty)
    }

    /// True while a read returns a stored value without evaluating the node
    /// (R3.9): what the staleness check compares (R19.1).
    var isMemoized: Bool {
        evaluated && color == .clean && error == nil && !isReleased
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
    func dropSource(_ node: ReactiveNode) {
        sources.removeAll { $0 === node }
    }

    /// R17.1: the edges to the sources are removed. A node of a disposed
    /// owner is never evaluated again (R5.6).
    override func releaseSources() {
        for source in sources { source.unlink(index) }
        sources = []
        color = .clean
    }

    /// Marks the transitive dependents "check" (R6.3).
    func propagateCheck() {
        let observers = liveDerivedObservers
        ReactiveGraph.shared.withLock { $0.addPending(observers) }
        for observer in observers where observer.color == .clean {
            observer.color = .check
            observer.propagateCheck()
        }
    }

    /// Brings the node up to date: verifies "check" sources first, and
    /// evaluates when dirty (R6.4, R3.9). Returns the cycle when the node, or
    /// a source it checks, is evaluating (R16.8).
    @discardableResult
    func refresh(forRead: Bool) -> ReactiveReadFailure? {
        if isOwnerDisposed { return nil }
        if evaluating { return ReactiveReadFailure.closingCycle(at: self) }
        if color == .check {
            for case let source as ReactiveDerivedNode in sources {
                if let cycle = source.refresh(forRead: false) { return cycle }
                if color != .check { break }
            }
            if color == .check { color = .clean }
        }
        // A node in error state is evaluated again on every read, at most once
        // per settle (R3.9, R6.4).
        if color == .clean, forRead, error != nil, !failedInThisSettle { color = .dirty }
        if color == .dirty { evaluate() }
        return nil
    }

    private var failedInThisSettle: Bool {
        let settle = errorSettle
        return ReactiveGraph.shared.withLock { $0.settling && settle == $0.settleCounter }
    }

    /// Commits an evaluation that failed with `failure` (R16.1, R16.2). The
    /// change into error state, or to a different error, is a change. Swift
    /// has no stream-fed route (§4.7), so it is not reported (R16.3).
    func fail(with failure: ReactiveError, hadError: Bool) {
        errorSettle = ReactiveGraph.shared.withLock { $0.settling ? $0.settleCounter : 0 }
        // An error is an outcome, as a value is: without this flag a node that
        // only ever fails would be announced on every settle (R6.5, R16.2).
        evaluated = true
        let changed = !hadError || error != failure
        error = failure
        if changed {
            version += 1
            markObservers()
        }
    }

    /// Evaluates the baseline of an activated computed: no change and no
    /// announcement (R4.1 step 3, R16.3).
    func baseline() {
        if isOwnerDisposed { return }
        // An earlier baseline of the same activation may have pulled the node
        // already (at most once, R6.4).
        if !(evaluated && color == .clean) {
            color = .dirty
            evaluate()
        }
        rebase()
    }
}

/// A computed or a memo with its value (R3.2, R3.11).
final class ReactiveDerived<Value>: ReactiveDerivedNode {
    /// The last value; `nil` until the first evaluation that returns one.
    private(set) var value: Value?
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

    override func releaseSources() {
        super.releaseSources()
        if evaluated { compute = nil }
    }

    override func evaluate() {
        // A released node has no function; its owner is disposed, so it is
        // never evaluated (R5.6).
        guard let compute else { return }
        // A library change that the function made commits once the outermost
        // evaluation returned (R15.2, `ReactiveLibrary`).
        defer { ReactiveLibrary.commitDeferredNatives() }
        touch()
        let hadValue = evaluated
        let hadError = error != nil
        let previous = value
        evaluating = true
        let (next, failure) = ReactiveTracking.run(.derived(self), evaluation: true) {
            compute(previous)
        }
        evaluating = false
        // Clean before the equality runs: a read of the node inside it returns
        // the previous value instead of evaluating the node again (R6.10).
        color = .clean
        // R16.7, R16.8: a frame that a write or a cycle failed ends in error
        // state, and the value that its function returned is discarded.
        if let failure {
            fail(with: failure, hadError: hadError)
            return
        }
        var compared = false
        var changed = true
        if hadValue, !hadError, let previous {
            compared = true
            changed = !equality.compare(previous, next)
        }
        evaluated = true
        error = nil
        guard changed else { return }
        let from = version
        value = next
        version += 1
        if compared { noteComparedChange(from: from, to: version) }
        markObservers()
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
        guard isMemoized, let value, let compute else { return false }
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
        if evaluating {
            // R16.8: the reader that closes a cycle records its edge first, so
            // every node of the cycle recovers when the cycle opens.
            if tracked { ReactiveTracking.track(self) }
            return .failure(.closingCycle(at: self))
        }
        // R19.1: a probe changes no version and marks no dependent. It calls a
        // node that this read would evaluate directly, and keeps the value.
        if color != .clean || error != nil, let probe = ReactiveThread.current.probe {
            if let known = probe.values[index], let value = known as? Value { return .value(value) }
            let outcome = callDirectly(tracked: false)
            if case .value(let value) = outcome { probe.values.updateValue(value, forKey: index) }
            return outcome
        }
        let cycle = refresh(forRead: true)
        if tracked { ReactiveTracking.track(self) }
        if let cycle { return .failure(cycle) }
        return lastOutcome(tracked: tracked)
    }

    private func lastOutcome(tracked: Bool) -> Outcome {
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
        if evaluating { return .failure(.closingCycle(at: self)) }
        // The graph release keeps the function of a node with no outcome.
        guard let compute else { preconditionFailure("\(entryName) has no value") }
        evaluating = true
        let (result, failure) = ReactiveTracking.runDirectly(self, tracked: tracked) {
            compute(value)
        }
        evaluating = false
        if let failure { return .failure(ReactiveReadFailure(error: failure, cycle: nil)) }
        return .value(result)
    }

    override func keepSnapshotValue() { snapshotValue = value }

    override func releaseSnapshotValue() { snapshotValue = nil }

    override func snapshotMatchesValue() -> Bool {
        guard let snapshotValue, let value else { return false }
        return equality.compare(snapshotValue, value)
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
