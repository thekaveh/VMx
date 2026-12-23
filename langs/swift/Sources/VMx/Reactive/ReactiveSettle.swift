//
// ReactiveSettle — writes, commits and settles (R6): acceptance, the commit
// with its coloring, the settle in height-then-index order with the equality
// cut-off, the changed set, and the schedule of one settle's entries (R6.6,
// R8.1).
//
import Foundation

enum ReactiveSettle {
    /// One write of several source nodes (R6.1, R6.2); see `Reactive.write`.
    static func write(_ assignments: [ReactiveAssignment]) throws -> Bool {
        try ReactiveTracking.assertWritable("A write")
        var accepted = false
        var diagnosed: [any ReactiveOwner] = []
        for assignment in assignments {
            // R6.2: a write to a disposed owner's node is ignored without an
            // error. The equality runs before anything changes, in its own
            // context (R6.10).
            if assignment.node.isOwnerDisposed || assignment.isUnchanged() { continue }
            accepted = true
            if let owner = commitWrite(assignment.node, store: assignment.commit) {
                diagnosed.append(owner)
            }
            // The equality found this step to be a change (R6.5).
            assignment.node.noteComparedChange(
                from: assignment.node.version - 1, to: assignment.node.version)
        }
        if accepted { afterCommit() }
        for owner in diagnosed { ReactiveDiagnostics.noteWrite(by: owner) }
        return accepted
    }

    /// One write that bumps version nodes; it is always accepted (R6.1, R6.2).
    static func bump(_ nodes: [ReactiveVersion]) throws {
        try ReactiveTracking.assertWritable("An invalidation")
        var accepted = false
        var diagnosed: [any ReactiveOwner] = []
        for node in nodes where !node.isOwnerDisposed {
            accepted = true
            if let owner = commitWrite(node, store: {}) { diagnosed.append(owner) }
        }
        if accepted { afterCommit() }
        for owner in diagnosed { ReactiveDiagnostics.noteWrite(by: owner) }
    }

    /// The commit of native nodes at a library publication point (R15.1,
    /// R15.2): each node changed, so its version grows and its dependents are
    /// marked. It only marks: the library operation that encloses it settles
    /// when the outermost operation returns (`ReactiveLibrary`). It takes only
    /// the graph lock, so it may run under a view-model's leaf locks.
    static func markNative(_ nodes: [ReactiveVersion]) {
        for node in nodes { commit(node) {} }
    }

    /// Commits one node of an accepted write. Returns its owner when the
    /// owner's development diagnostics are on: the write is then noted for the
    /// check of R19.7. The switch costs no lock of its own.
    private static func commitWrite(
        _ node: ReactiveNode, store: () -> Void
    ) -> (any ReactiveOwner)? {
        let override = commit(node, store: store)
        guard override != false, let owner = node.owner,
            override ?? owner.developmentDiagnostics
        else { return nil }
        return owner
    }

    /// R6.3: stores the value, adds one to the version, and marks the
    /// dependents. The first node that an epoch commits names its bound owner
    /// (R19.11). Returns the development override (R19.13).
    @discardableResult
    private static func commit(_ node: ReactiveNode, store: () -> Void) -> Bool? {
        let owner = node.owner
        let override = ReactiveGraph.shared.withLock { state -> Bool? in
            state.openEpoch()
            state.noteCommit(owner: owner)
            return state.developmentOverride
        }
        node.touch()
        store()
        node.version += 1
        node.markObservers()
        return override
    }

    /// Settles and drains after an accepted write, unless a change scope is
    /// open (R6.4, R6.7, R7.1).
    private static func afterCommit() {
        guard ReactiveThread.current.changeDepth == 0 else { return }
        settle()
        ReactiveDrain.drain()
    }

    /// Settles the open epoch and appends its entries to the drain queue
    /// (R6.4 to R6.6, R8.1).
    static func settle() {
        let begun = ReactiveGraph.shared.withLock { $0.beginSettle() }
        guard begun.started else { return }
        while true {
            let batch = ReactiveGraph.shared.withLock { $0.takePending() }
                .filter(\.isEager)
                .sorted(by: heightThenIndex)
            if batch.isEmpty { break }
            // Nothing evaluates while a settle starts, so no cycle is found here.
            for node in batch { node.refresh(forRead: false) }
        }
        let touched = ReactiveGraph.shared.withLock { $0.endSettle() }
        let changed = touched.filter(\.changedSinceSnapshot)
        // The settled values are released, so an old value does not outlive
        // the settle (R6.5).
        for node in touched { node.releaseSnapshot() }

        // (a) one announcement per changed published node, by height, then
        // index (R6.6 a, R8.1).
        var entries = changed.filter { $0.isPublished && !$0.isOwnerDisposed }
            .sorted(by: heightThenIndex)
            .compactMap(announcement)
        // (b) command raises, then (c) reaction runs, each by index (R6.6 b,
        // c). The edges are installed at read time, so the observers of a
        // changed node include a frame that is running now.
        var affected: [UInt64: ReactiveFrame] = [:]
        for node in changed {
            for frame in node.liveFrameObservers { affected[frame.index] = frame }
        }
        let frames = affected.values.sorted { $0.index < $1.index }
        entries += frames.filter { !$0.isReaction }.compactMap { $0.affected() }
        entries += frames.filter(\.isReaction).compactMap { $0.affected() }
        ReactiveGraph.shared.withLock { $0.enqueue(entries) }
    }

    private static func heightThenIndex(_ a: ReactiveNode, _ b: ReactiveNode) -> Bool {
        (a.height, a.index) < (b.height, b.index)
    }

    /// The announcement entry of a node: the helper call of its owner (R8.3,
    /// R9.2).
    private static func announcement(_ node: ReactiveNode) -> ReactiveEntry? {
        guard let owner = node.owner else { return nil }
        let name = node.name
        return ReactiveEntry(kind: .announce, owner: owner, identity: node) {
            owner.announce(name)
        }
    }
}
