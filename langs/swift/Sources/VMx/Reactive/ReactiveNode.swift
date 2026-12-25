//
// ReactiveNode — the nodes of the graph (R3, R6.3, R6.8): the bookkeeping
// base class, and the source nodes that hold a value (state and signal) or a
// version (invalidation and announcement). Derived nodes are in
// ReactiveDerived.swift.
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
    /// Grows by one whenever the value or the error state changes (R6.3).
    var version: UInt64 = 0
    /// 0 for a source node; one more than the deepest dependency for a
    /// derived node (R6.8).
    var height = 0
    /// The error state of a derived node (R16.1); always `nil` for a source.
    var error: ReactiveError?
    /// The derived nodes and the frames that read this node, by index.
    private var derivedObservers: [UInt64: ReactiveWeak<ReactiveDerivedNode>] = [:]
    private var frameObservers: [UInt64: ReactiveWeak<ReactiveFrame>] = [:]
    /// Set by the graph release of the owner (R17.1): no edge leads to or
    /// from the node, and no frame keeps it again.
    private(set) var isReleased = false

    // The outcome when the open epoch first touched the node (R6.5 "settled
    // value"). The value itself is kept by the subclass.
    private var snapshotEpoch: UInt64 = 0
    private var snapshotVersion: UInt64 = 0
    private var snapshotError: ReactiveError?
    private var snapshotEvaluated = false
    /// The last version step that an equality found to be a change, so the
    /// changed set does not call the equality again for that pair (R6.5).
    private var comparedChange: (from: UInt64, to: UInt64)?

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

    // ── Observers ───────────────────────────────────────────────────────

    func link(_ observer: ReactiveDerivedNode) {
        derivedObservers[observer.index] = ReactiveWeak(object: observer)
    }

    func link(_ observer: ReactiveFrame) {
        frameObservers[observer.index] = ReactiveWeak(object: observer)
    }

    func unlink(_ index: UInt64) {
        derivedObservers[index] = nil
        frameObservers[index] = nil
    }

    /// The derived nodes that read this node; drops the released ones.
    var liveDerivedObservers: [ReactiveDerivedNode] { Self.live(&derivedObservers) }

    /// The frames that read this node; drops the released ones.
    var liveFrameObservers: [ReactiveFrame] { Self.live(&frameObservers) }

    /// The objects that `observers` still reaches, after dropping the
    /// released ones.
    private static func live<T>(_ observers: inout [UInt64: ReactiveWeak<T>]) -> [T] {
        let live = observers.values.compactMap(\.object)
        if live.count < observers.count {
            observers = observers.filter { $0.value.object != nil }
        }
        return live
    }

    /// The number of consumers that read this node.
    var observerCount: Int {
        liveDerivedObservers.count + liveFrameObservers.count
    }

    /// The graph release of this node (R17.1): every edge to and from it is
    /// removed, so no consumer keeps it and it keeps no source. Its readers
    /// keep its last value (R5.6). Idempotent.
    func release() {
        guard !isReleased else { return }
        isReleased = true
        for observer in liveDerivedObservers { observer.dropSource(self) }
        for observer in liveFrameObservers { observer.dropSource(self) }
        derivedObservers = [:]
        frameObservers = [:]
        releaseSources()
    }

    /// Removes the edges from this node to its sources; a derived node has
    /// some (R17.1).
    func releaseSources() {}

    /// The node changed: its direct dependents become dirty and their
    /// transitive dependents "check" (R6.3).
    func markObservers() {
        let observers = liveDerivedObservers
        ReactiveGraph.shared.withLock { $0.addPending(observers) }
        for observer in observers {
            let wasClean = observer.color == .clean
            observer.color = .dirty
            if wasClean { observer.propagateCheck() }
        }
    }

    // ── Epoch snapshots (R6.5) ──────────────────────────────────────────

    /// Takes the node's snapshot the first time it changes in the open epoch.
    func touch() {
        let epoch = ReactiveGraph.shared.withLock { $0.epoch }
        guard let epoch, snapshotEpoch != epoch else { return }
        takeSnapshot(epoch)
    }

    /// Makes the current outcome the settled one inside the open epoch, also
    /// when the node already took its snapshot: a baseline is no change (R4.1
    /// step 3).
    func rebase() {
        let epoch = ReactiveGraph.shared.withLock { $0.epoch }
        guard let epoch else { return }
        takeSnapshot(epoch)
    }

    private func takeSnapshot(_ epoch: UInt64) {
        if snapshotEpoch != epoch {
            snapshotEpoch = epoch
            ReactiveGraph.shared.withLock { $0.appendTouched(self) }
        }
        snapshotVersion = version
        snapshotError = error
        snapshotEvaluated = hasOutcome
        keepSnapshotValue()
    }

    /// An equality found the step from version `from` to version `to` to be a
    /// change.
    func noteComparedChange(from: UInt64, to: UInt64) {
        comparedChange = (from, to)
    }

    /// R6.5: the node changed in the epoch when its outcome differs from the
    /// settled one. A change to a different error is a change (R16.2); the
    /// same error again is not. A node whose version did not move has not
    /// changed, and a step that an equality already found to be a change is
    /// not compared again.
    var changedSinceSnapshot: Bool {
        if !snapshotEvaluated || (error == nil) != (snapshotError == nil) { return true }
        if let error { return error != snapshotError }
        if version == snapshotVersion { return false }
        if let step = comparedChange, step.from == snapshotVersion, step.to == version {
            return true
        }
        return !snapshotMatchesValue()
    }

    /// Releases the snapshot value at the end of a settle, so that an old
    /// value does not outlive it.
    func releaseSnapshot() {
        snapshotError = nil
        comparedChange = nil
        releaseSnapshotValue()
    }

    // ── Overridden by the value-holding subclasses ─────────────────────

    /// False for a derived node that has no outcome yet.
    var hasOutcome: Bool { true }

    func keepSnapshotValue() {}

    func releaseSnapshotValue() {}

    /// True when the snapshot value equals the current value by the node's
    /// equality.
    func snapshotMatchesValue() -> Bool { false }
}

/// A state node or a signal: a value with an equality (R3.1, R3.11).
final class ReactiveSource<Value>: ReactiveNode {
    private(set) var value: Value
    let equality: ReactiveEquality<Value>
    private var snapshotValue: Value?

    init(
        _ kind: Kind = .state, owner: (any ReactiveOwner)?, name: String, initial: Value,
        equality: ReactiveEquality<Value>
    ) {
        self.value = initial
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
        if !isOwnerDisposed { ReactiveTracking.track(self) }
        return value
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
            commit: { self.value = newValue })
    }

    override func keepSnapshotValue() { snapshotValue = value }

    override func releaseSnapshotValue() { snapshotValue = nil }

    override func snapshotMatchesValue() -> Bool {
        guard let snapshotValue else { return false }
        return equality.compare(snapshotValue, value)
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
    /// Stores the new value.
    let commit: () -> Void
}
