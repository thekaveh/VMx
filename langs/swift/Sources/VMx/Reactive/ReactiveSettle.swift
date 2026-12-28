//
// ReactiveSettle — writes, commits and settles (R6): acceptance, the commit
// with its coloring, the settle in height-then-index order with the equality
// cut-off, the changed set, and the schedule of one settle's entries (R6.6,
// R8.1). A write waits for the drain while another thread holds it (R18.2,
// ReactiveGate.swift).
//
import Foundation

enum ReactiveSettle {
    /// One write of several source nodes (R6.1, R6.2); see `Reactive.write`.
    static func write(_ assignments: [ReactiveAssignment]) throws -> Bool {
        try ReactiveTracking.assertWritable("A write")
        return asWrite { diagnosed in
            var accepted = false
            for assignment in assignments {
                // R6.2: a write to a disposed owner's node is ignored without
                // an error. The equality runs before anything changes, in its
                // own context (R6.10).
                if assignment.node.isOwnerDisposed || assignment.isUnchanged() { continue }
                accepted = true
                let version = commitWrite(assignment.node, store: assignment.commit, &diagnosed)
                // The equality found this step to be a change (R6.5).
                assignment.node.noteComparedChange(to: version)
            }
            return accepted
        }
    }

    /// One write that bumps version nodes; it is always accepted (R6.1, R6.2).
    static func bump(_ nodes: [ReactiveVersion]) throws {
        try ReactiveTracking.assertWritable("An invalidation")
        _ = asWrite { diagnosed in
            var accepted = false
            for node in nodes where !node.isOwnerDisposed {
                accepted = true
                commitWrite(node, store: { nil }, &diagnosed)
            }
            return accepted
        }
    }

    /// Runs `body`, which commits and returns whether it accepted the write,
    /// on the thread that holds the drain (R18.1, R18.2), then settles and
    /// drains, unless a change scope is open (R6.4, R6.7, R7.1). After a
    /// refused wait the end of the call requests the settle instead
    /// (`ReactiveGate.leave`). `body` adds the owners whose development check
    /// notes the write (R19.7).
    private static func asWrite(_ body: (inout [any ReactiveOwner]) -> Bool) -> Bool {
        var diagnosed: [any ReactiveOwner] = []
        let accepted = ReactiveGate.hold { entry in
            let accepted = body(&diagnosed)
            if accepted && entry == .held { settleAndDrain() }
            return accepted
        }
        for owner in diagnosed { ReactiveDiagnostics.noteWrite(by: owner) }
        return accepted
    }

    /// Settles and drains, unless a change scope is open (R6.4, R6.7, R7.1):
    /// the end of a write and of a change scope, and a requested settle
    /// (R18.2). Call it on the thread that holds the drain.
    static func settleAndDrain() {
        guard ReactiveThread.current.changeDepth == 0 else { return }
        settle()
        ReactiveDrain.drain()
    }

    /// The commit of native nodes at a library publication point (R15.1,
    /// R15.2): each node changed, so its version grows and its dependents are
    /// marked. It only marks: the library operation that encloses it settles
    /// when the outermost operation returns (`ReactiveLibrary`). It takes only
    /// the graph lock, so it may run under a view-model's leaf locks.
    static func markNative(_ nodes: [ReactiveVersion]) {
        for node in nodes { node.commit { nil } }
    }

    /// Commits one node of an accepted write and returns its version. The
    /// node's owner joins `diagnosed` when its development diagnostics are on:
    /// the write is then noted for the check of R19.7. The switch costs no
    /// lock of its own.
    @discardableResult
    private static func commitWrite(
        _ node: ReactiveNode, store: () -> Any?, _ diagnosed: inout [any ReactiveOwner]
    ) -> UInt64 {
        let (version, override) = node.commit(store)
        if override != false, let owner = node.owner, override ?? owner.developmentDiagnostics {
            diagnosed.append(owner)
        }
        return version
    }

    /// Settles the open epoch and appends its entries to the drain queue
    /// (R6.4 to R6.6, R8.1). Call it on the thread that holds the drain.
    static func settle() {
        let begun = ReactiveGraph.shared.withLock { $0.beginSettle() }
        guard begun.started else { return }
        // The settle ends when no node waits: an evaluation, or a commit of a
        // thread without the drain (R18.2), can mark more.
        var touched: [(node: ReactiveNode, changed: () -> Bool)]?
        while touched == nil {
            let batch = ReactiveGraph.shared.withLock { $0.takePending() }.filter(\.isEager)
            // Nothing evaluates while a settle starts, so no cycle is found here.
            for node in heightThenIndex(batch) { node.refresh(forRead: false) }
            touched = ReactiveGraph.shared.withLock { $0.endSettle() }
        }
        let changed = (touched ?? []).filter { $0.changed() }.map(\.node)

        // (a) one announcement per changed published node, by height, then
        // index (R6.6 a, R8.1).
        let published = changed.filter { $0.isPublished && !$0.isOwnerDisposed }
        var entries = heightThenIndex(published).compactMap(announcement)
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
        ReactiveGraph.shared.withLock { $0.endSchedule(entries) }
    }

    /// `nodes` by height, then index (R6.8, R8.1).
    private static func heightThenIndex<Node: ReactiveNode>(_ nodes: [Node]) -> [Node] {
        if nodes.count < 2 { return nodes }
        let heights = ReactiveGraph.shared.withLock { _ in nodes.map(\.state.height) }
        return zip(heights, nodes)
            .sorted { ($0.0, $0.1.index) < ($1.0, $1.1.index) }
            .map(\.1)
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
