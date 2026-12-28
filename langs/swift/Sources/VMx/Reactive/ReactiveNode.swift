//
// ReactiveNode — the nodes of the graph (R3, R6.3, R6.8): the bookkeeping
// base class, and the source nodes that hold a value (state and signal) or a
// version (invalidation and announcement). Derived nodes are in
// ReactiveDerived.swift.
//
// Threads: the state of every node is read and written under the graph lock
// (R18.3). A function that takes the graph state, or says so, runs under it;
// every other one takes it. No equality and no other user code runs under it,
// and a replaced value is released after it.
//
import Foundation

/// A drain entry's node or frame. The development bound counts by it, and
/// `entryName` names the entry in the overflow report (R9.6).
protocol ReactiveEntrySource: AnyObject {
    var entryName: String { get }
}

/// A weak reference: a node holds the consumers that read it weakly (R17.3).
struct ReactiveWeak<Object: AnyObject> {
    weak var object: Object?
}

/// A node of any kind, with its value type erased: the graph bookkeeping of
/// R6.3 to R6.8.
class ReactiveNode: ReactiveEntrySource {
    enum Kind {
        case state
        case signal
        case computed
        case memo
        case announcement
        case invalidation
        /// A VMx library property that announces its changes (R15.1).
        case native
    }

    let kind: Kind
    /// The creation-order index (R3.5): it orders one settle's entries.
    let index: UInt64
    let name: String
    /// False for a node that was created with no owner. A node whose owner is
    /// gone counts as disposed.
    let hasOwner: Bool
    private(set) weak var owner: (any ReactiveOwner)?
    /// The bookkeeping of the node, under the graph lock.
    final var state = State()

    struct State {
        /// Grows by one whenever the value or the error state changes (R6.3).
        var version: UInt64 = 0
        /// 0 for a source node; one more than the deepest dependency for a
        /// derived node (R6.8).
        var height = 0
        /// The error state of a derived node (R16.1); always `nil` for a
        /// source.
        var error: ReactiveError?
        /// The derived nodes and the frames that read this node, by index.
        fileprivate var derivedObservers: [UInt64: ReactiveWeak<ReactiveDerivedNode>] = [:]
        fileprivate var frameObservers: [UInt64: ReactiveWeak<ReactiveFrame>] = [:]
        /// Set by the graph release of the owner (R17.1): no edge leads to or
        /// from the node, and no frame keeps it again.
        fileprivate(set) var isReleased = false

        // The outcome when the open epoch first touched the node (R6.5
        // "settled value"). The value itself is kept by the subclass.
        fileprivate var snapshotEpoch: UInt64 = 0
        fileprivate var snapshotVersion: UInt64 = 0
        fileprivate var snapshotError: ReactiveError?
        fileprivate var snapshotEvaluated = false
        /// The last version step that an equality found to be a change, so
        /// the changed set does not call the equality again for that pair
        /// (R6.5).
        var comparedChange: (from: UInt64, to: UInt64)?
    }

    var version: UInt64 { ReactiveGraph.shared.withLock { _ in state.version } }
    var height: Int { ReactiveGraph.shared.withLock { _ in state.height } }
    var error: ReactiveError? { ReactiveGraph.shared.withLock { _ in state.error } }
    var isReleased: Bool { ReactiveGraph.shared.withLock { _ in state.isReleased } }

    init(_ kind: Kind, owner: (any ReactiveOwner)?, name: String) {
        self.kind = kind
        self.index = ReactiveGraph.shared.withLock { $0.nextIndex() }
        self.name = name
        self.hasOwner = owner != nil
        self.owner = owner
    }

    /// True once the owner published Disposed, or is gone (R5.6, R6.2).
    var isOwnerDisposed: Bool {
        guard hasOwner else { return false }
        return owner?.hasPublishedDisposed ?? true
    }

    /// True for a node whose changes are announced: a state node, or a
    /// computed of an activated owner (R3.1, R3.2, R4.5).
    var isPublished: Bool { false }

    /// `Class(name).node`, or the node name for a node with no owner (R9.6).
    var entryName: String {
        guard hasOwner else { return name }
        return "\(owner?.reactiveLabel ?? "?").\(name)"
    }

    // ── Observers (under the graph lock) ────────────────────────────────

    func link(_ observer: ReactiveDerivedNode) {
        state.derivedObservers[observer.index] = ReactiveWeak(object: observer)
    }

    func link(_ observer: ReactiveFrame) {
        state.frameObservers[observer.index] = ReactiveWeak(object: observer)
    }

    func unlink(_ index: UInt64) {
        state.derivedObservers[index] = nil
        state.frameObservers[index] = nil
    }

    /// The derived nodes that read this node; drops the released ones.
    private func derivedObservers(_ released: inout [Any]) -> [ReactiveDerivedNode] {
        Self.live(&state.derivedObservers, &released)
    }

    /// The frames that read this node; drops the released ones.
    func frameObservers(_ released: inout [Any]) -> [ReactiveFrame] {
        Self.live(&state.frameObservers, &released)
    }

    /// The objects that `observers` still reaches, after dropping the
    /// released ones. Their references end after the lock.
    private static func live<T>(
        _ observers: inout [UInt64: ReactiveWeak<T>], _ released: inout [Any]
    ) -> [T] {
        if observers.isEmpty { return [] }
        let live = observers.values.compactMap(\.object)
        if live.count < observers.count {
            observers = observers.filter { $0.value.object != nil }
        }
        released.append(live)
        return live
    }

    /// The frames that read this node now.
    var liveFrameObservers: [ReactiveFrame] {
        ReactiveGraph.shared.releasing { frameObservers(&$1) }
    }

    /// The number of consumers that read this node.
    var observerCount: Int {
        ReactiveGraph.shared.releasing { derivedObservers(&$1).count + frameObservers(&$1).count }
    }

    /// The graph release of this node (R17.1): every edge to and from it is
    /// removed, so no consumer keeps it and it keeps no source. Its readers
    /// keep its last value (R5.6). Idempotent.
    func release() {
        ReactiveGraph.shared.releasing { _, released in
            guard !state.isReleased else { return }
            state.isReleased = true
            for observer in derivedObservers(&released) { observer.dropSource(self) }
            for observer in frameObservers(&released) { observer.dropSource(self) }
            state.derivedObservers = [:]
            state.frameObservers = [:]
            releaseSources(&released)
        }
    }

    /// Removes the edges from this node to its sources; a derived node has
    /// some (R17.1). Runs under the graph lock.
    func releaseSources(_ released: inout [Any]) {}

    /// The node changed: its direct dependents become dirty and their
    /// transitive dependents "check" (R6.3). All of them wait for the next
    /// settle. Runs under the graph lock, in one step with the change.
    func markObservers(_ graph: inout ReactiveGraphState, _ released: inout [Any]) {
        var marked: [ReactiveDerivedNode] = []
        for observer in derivedObservers(&released) {
            graph.addPending(observer)
            if observer.derived.color == .clean { marked.append(observer) }
            observer.derived.color = .dirty
        }
        while let node = marked.popLast() {
            for observer in node.derivedObservers(&released) {
                graph.addPending(observer)
                guard observer.derived.color == .clean else { continue }
                observer.derived.color = .check
                marked.append(observer)
            }
        }
    }

    // ── Commits and epoch snapshots (R6.3, R6.5) ────────────────────────

    /// R6.3 in one step: `store` replaces the value and returns the old one,
    /// the version grows by one, and the dependents are marked. The first node
    /// that an epoch commits names its bound owner (R19.11). It may run under
    /// a view-model's leaf locks. Returns the version and the development
    /// override (R19.13).
    @discardableResult
    final func commit(_ store: () -> Any?) -> (version: UInt64, override: Bool?) {
        let owner = owner
        let thread = ReactiveThread.current
        if thread.refusals > 0 { thread.hasUngatedCommits = true }
        return ReactiveGraph.shared.releasing { graph, released in
            graph.commits += 1
            graph.openEpoch()
            graph.noteCommit(owner: owner)
            touch(&graph, &released)
            if let old = store() { released.append(old) }
            state.version += 1
            markObservers(&graph, &released)
            return (state.version, graph.developmentOverride)
        }
    }

    /// Takes the node's snapshot the first time it changes in the open epoch.
    /// Runs under the graph lock.
    final func touch(_ graph: inout ReactiveGraphState, _ released: inout [Any]) {
        guard let epoch = graph.epoch, state.snapshotEpoch != epoch else { return }
        takeSnapshot(epoch, &graph, &released)
    }

    /// Makes the current outcome the settled one inside the open epoch, also
    /// when the node already took its snapshot: a baseline is no change (R4.1
    /// step 3).
    func rebase() {
        ReactiveGraph.shared.releasing { graph, released in
            guard let epoch = graph.epoch else { return }
            takeSnapshot(epoch, &graph, &released)
        }
    }

    private func takeSnapshot(
        _ epoch: UInt64, _ graph: inout ReactiveGraphState, _ released: inout [Any]
    ) {
        if state.snapshotEpoch != epoch {
            state.snapshotEpoch = epoch
            graph.appendTouched(self)
        }
        state.snapshotVersion = state.version
        state.snapshotError = state.error
        state.snapshotEvaluated = hasOutcome
        if let old = exchangeSnapshotValue(keeping: true) { released.append(old) }
    }

    /// An equality found the step from the version before `version` to it to
    /// be a change.
    func noteComparedChange(to version: UInt64) {
        ReactiveGraph.shared.withLock { _ in state.comparedChange = (version - 1, version) }
    }

    /// Ends the epoch of the node: takes its snapshot, so an old value does
    /// not outlive the settle, and returns the check of R6.5. The node changed
    /// in the epoch when its outcome differs from the settled one. A change to
    /// a different error is a change (R16.2); the same error again is not. A
    /// node whose version did not move has not changed, and a step that an
    /// equality already found to be a change is not compared again. Runs under
    /// the graph lock; the check, which can call a custom equality, runs after
    /// it.
    final func takeChangeCheck() -> () -> Bool {
        var known: Bool?
        if !state.snapshotEvaluated || state.error != state.snapshotError {
            known = true
        } else if state.error != nil || state.version == state.snapshotVersion {
            known = false
        } else if let step = state.comparedChange, step.from == state.snapshotVersion,
            step.to == state.version
        {
            known = true
        }
        state.snapshotError = nil
        state.comparedChange = nil
        let matches = snapshotComparison()
        // The snapshot value lives on in `matches`, which outlives the lock.
        _ = exchangeSnapshotValue(keeping: false)
        return { known ?? !matches() }
    }

    // ── Overridden by the value-holding subclasses (under the lock) ─────

    /// False for a derived node that has no outcome yet.
    var hasOutcome: Bool { true }

    /// Keeps the current value as the snapshot value, or none, and returns
    /// the snapshot value before.
    func exchangeSnapshotValue(keeping: Bool) -> Any? { nil }

    /// The comparison of the snapshot value with the current value by the
    /// node's equality. It keeps both values.
    func snapshotComparison() -> () -> Bool { { false } }
}

/// A state node or a signal: a value with an equality (R3.1, R3.11).
final class ReactiveSource<Value>: ReactiveNode {
    /// Under the graph lock.
    private var stored: Value
    let equality: ReactiveEquality<Value>
    private var snapshotValue: Value?

    var value: Value { ReactiveGraph.shared.withLock { _ in stored } }

    init(
        _ kind: Kind = .state, owner: (any ReactiveOwner)?, name: String, initial: Value,
        equality: ReactiveEquality<Value>
    ) {
        self.stored = initial
        self.equality = equality
        super.init(kind, owner: owner, name: name)
    }

    convenience init(
        _ kind: Kind = .state, owner: (any ReactiveOwner)?, name: String, initial: Value
    ) where Value: Equatable {
        self.init(kind, owner: owner, name: name, initial: initial, equality: .equatable)
    }

    override var isPublished: Bool { kind == .state && hasOwner }

    /// A tracked read (R5.1). A node of an owner that published Disposed
    /// records nothing (R5.6).
    func read() -> Value {
        guard let tracker = ReactiveThread.current.tracker, !isOwnerDisposed else { return value }
        return ReactiveGraph.shared.withLock { _ in
            tracker.record(self)
            return stored
        }
    }

    /// An untracked read (R3.11, R5.5).
    func peek() -> Value { value }

    /// One write of this node (R6.1). Returns whether it was accepted. Inside
    /// an evaluation frame it throws `ReactiveError.write`, applies nothing and
    /// fails the frame (R6.2, R16.7).
    @discardableResult
    func write(_ newValue: Value) throws -> Bool {
        try Reactive.write([assign(newValue)])
    }

    /// One write that cannot throw, as a wrapper's setter: it traps inside an
    /// evaluation frame (R16.7, §4.5).
    func set(_ newValue: Value) {
        do {
            try write(newValue)
        } catch {
            preconditionFailure(String(describing: error))
        }
    }

    /// The assignment of `newValue` to this node, for a write of several
    /// nodes (R6.1).
    func assign(_ newValue: Value) -> ReactiveAssignment {
        ReactiveAssignment(
            node: self,
            isUnchanged: { self.equality.compare(self.value, newValue) },
            commit: {
                defer { self.stored = newValue }
                return self.stored
            })
    }

    override func exchangeSnapshotValue(keeping: Bool) -> Any? {
        defer { snapshotValue = keeping ? stored : nil }
        return snapshotValue
    }

    override func snapshotComparison() -> () -> Bool {
        guard let snapshotValue else { return { false } }
        return { [equality, stored] in equality.compare(snapshotValue, stored) }
    }
}

/// A node whose value is its version: the invalidation node of a computed or
/// a memo (R3.10, R6.1), an announcement node (R15.3), or a native node
/// (R15.1). A bump is always a change.
final class ReactiveVersion: ReactiveNode {
    override init(_ kind: Kind = .invalidation, owner: (any ReactiveOwner)?, name: String) {
        super.init(kind, owner: owner, name: name)
    }

    /// A tracked read (R5.1).
    @discardableResult
    func read() -> UInt64 {
        if !isOwnerDisposed { ReactiveTracking.track(self) }
        return version
    }
}

/// One key of a write: a source node and its new value (R6.1).
struct ReactiveAssignment {
    let node: ReactiveNode
    /// True when the new value equals the current one by the node's equality.
    let isUnchanged: () -> Bool
    /// Stores the new value and returns the old one. Runs under the graph
    /// lock.
    let commit: () -> Any?
}
