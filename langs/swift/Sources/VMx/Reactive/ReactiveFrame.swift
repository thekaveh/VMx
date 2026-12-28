//
// ReactiveFrame — the frames of commands and reactions at graph level (R6.6,
// R9.2, R10.2, R10.3). The commands keep theirs in CommandTracking.swift; the
// reactions of a view-model are in Reactions.swift.
//
// Threads: the reads of a frame are under the graph lock, as the state of a
// node is (ReactiveNode.swift). A reaction runs on the thread that holds the
// drain. A command predicate runs on any thread, and two threads may run one
// at the same time.
//
import Foundation

/// A command predicate or a reaction: a consumer that a settle can affect
/// (R6.6).
class ReactiveFrame: ReactiveEntrySource {
    /// The creation-order index (R3.5).
    let index: UInt64
    /// False for a frame made with no owner: a command that no view-model
    /// owns (R10.2).
    let hasOwner: Bool
    private(set) weak var owner: (any ReactiveOwner)?
    /// `command`, or the reaction kind of R9.6.
    let kind: String
    /// The bookkeeping of the frame, under the graph lock.
    private var reads = Reads()

    private struct Reads {
        var sources: [ReactiveNode] = []
        var versions: [UInt64] = []
        /// The runs in progress, on every thread.
        var runs = 0
        /// Set when a run started during another one, until no run is left.
        var overlapped = false
        var isReleased = false
    }

    /// The nodes that the last run read, in read order (R5.2).
    var sources: [ReactiveNode] { ReactiveGraph.shared.withLock { _ in reads.sources } }
    /// The version of each source when the run first read it (R9.2).
    var sourceVersions: [UInt64] { ReactiveGraph.shared.withLock { _ in reads.versions } }
    /// Set by `release()` (R17.1).
    var isReleased: Bool { ReactiveGraph.shared.withLock { _ in reads.isReleased } }

    init(owner: (any ReactiveOwner)?, kind: String) {
        self.index = ReactiveGraph.shared.withLock { $0.nextIndex() }
        self.hasOwner = owner != nil
        self.owner = owner
        self.kind = kind
    }

    /// `Class(name):command#index` or `Class(name):kind#index` (R9.6); a
    /// frame with no owner names itself by `ownerlessLabel`.
    var entryName: String {
        "\(hasOwner ? owner?.reactiveLabel ?? "?" : ownerlessLabel):\(kind)#\(index)"
    }

    /// The label of a frame with no owner (R9.6).
    var ownerlessLabel: String { "?" }

    /// True for a reaction: its runs follow the command raises (R6.6).
    var isReaction: Bool { false }

    /// A settle changed a node that the frame read: the entry to queue, or
    /// `nil` (R6.6 b, c).
    func affected() -> ReactiveEntry? { nil }

    // ── The reads (under the graph lock) ────────────────────────────────

    /// True when a node the frame read changed after the frame read it (R9.2).
    final var changedSinceRead: Bool {
        zip(reads.sources, reads.versions).contains { $0.state.version != $1 }
    }

    /// A run starts (`ReactiveTracking.run`).
    final func beginRun() {
        if reads.runs > 0 { reads.overlapped = true }
        reads.runs += 1
    }

    /// Takes the reads of a run that ends (R5.2) and returns the sources whose
    /// edges the run may drop: the old ones. A run that overlapped another one
    /// drops none, because the other run may have read them. A parameterized
    /// command keeps them too (`keepsEarlierReads`, R10.2).
    final func takeReads(_ nodes: [ReactiveNode], versions: [UInt64]) -> [ReactiveNode] {
        let adds = keepsEarlierReads || reads.overlapped
        reads.runs -= 1
        if reads.runs == 0 { reads.overlapped = false }
        guard adds else { return replaceSources(nodes, versions: versions) }
        for (node, version) in zip(nodes, versions) where isNewSource(node) {
            reads.sources.append(node)
            reads.versions.append(version)
        }
        return []
    }

    /// True for a frame whose dependency set grows until it is forgotten.
    var keepsEarlierReads: Bool { false }

    /// True when the sources do not contain `node` yet.
    func isNewSource(_ node: ReactiveNode) -> Bool {
        !reads.sources.contains { $0 === node }
    }

    /// Replaces the sources with the reads of a run and returns the old ones.
    func replaceSources(_ nodes: [ReactiveNode], versions: [UInt64]) -> [ReactiveNode] {
        let old = reads.sources
        reads.sources = nodes
        reads.versions = versions
        return old
    }

    /// Forgets the sources and removes their edges to the frame (R6.6 b,
    /// R12.4: a raise or a stop forgets the dependencies).
    final func forgetSources(_ released: inout [Any]) {
        let old = replaceSources([], versions: [])
        for source in old { source.unlink(index) }
        released.append(old)
    }

    /// Removes `node` from the sources, with its version: the graph release
    /// of `node` (R17.1).
    func dropSource(_ node: ReactiveNode) {
        guard let position = reads.sources.firstIndex(where: { $0 === node }) else { return }
        reads.sources.remove(at: position)
        reads.versions.remove(at: position)
    }

    /// False once the frame keeps no reads: after its release (R17.1). A run
    /// in progress then commits none.
    var keepsReads: Bool { !reads.isReleased }

    // ────────────────────────────────────────────────────────────────────

    /// Forgets the sources, for a caller that does not hold the graph lock.
    final func forgetSources() {
        ReactiveGraph.shared.releasing { _, released in forgetSources(&released) }
    }

    /// The graph release of the frame (R17.1): it forgets its sources and
    /// records none again, also from a run in progress.
    func release() {
        ReactiveGraph.shared.releasing { _, released in
            reads.isReleased = true
            forgetSources(&released)
        }
    }

    /// An entry of this frame, held with its owner while it is queued; `nil`
    /// once the owner is gone. A frame with no owner is never dropped for
    /// one (R9.2).
    func entry(_ kind: ReactiveEntry.Kind, deliver: @escaping () -> Void) -> ReactiveEntry? {
        let owner = owner
        if hasOwner && owner == nil { return nil }
        return ReactiveEntry(kind: kind, owner: owner, identity: self, deliver: deliver)
    }
}

/// The frame of a command predicate: a settle that changes a node it read
/// queues one raise and clears its reads (R6.6 b, R10.3).
final class ReactiveCommandFrame: ReactiveFrame {
    private let onRaise: () -> Void
    private let label: String
    /// A parameterized command keeps the union of the reads of every
    /// evaluation since its last raise (R10.2).
    let isUnion: Bool
    /// The indices of a union's sources, so a read joins it in constant time
    /// and the set grows linearly (R10.2).
    private var unionIndices: Set<UInt64> = []

    /// A frame of a command that `owner` owns (R9.2), or of one that no
    /// view-model owns, which names itself `label` (R9.6).
    init(
        owner: (any ReactiveOwner)?, label: String = "?", union: Bool = false,
        onRaise: @escaping () -> Void
    ) {
        self.onRaise = onRaise
        self.label = label
        self.isUnion = union
        super.init(owner: owner, kind: "command")
    }

    override var ownerlessLabel: String { label }

    /// Runs `predicate` as an evaluation frame of this command (R10.2). Its
    /// reads also count for the running frame, so a computed that calls
    /// `canExecute()` depends on the same nodes. A write or a cycle inside it
    /// fails the run, and the reads stay (R16.4, R16.7, R16.8).
    func evaluate<T>(_ predicate: () -> T) -> Result<T, ReactiveError> {
        let (result, failure) = ReactiveTracking.run(
            .frame(self), evaluation: true, passThrough: true, predicate)
        ReactiveLibrary.commitDeferredNatives()
        if let failure { return .failure(failure) }
        return .success(result)
    }

    override var keepsEarlierReads: Bool { isUnion }

    override func isNewSource(_ node: ReactiveNode) -> Bool {
        isUnion ? unionIndices.insert(node.index).inserted : super.isNewSource(node)
    }

    override func replaceSources(_ nodes: [ReactiveNode], versions: [UInt64]) -> [ReactiveNode] {
        if isUnion { unionIndices = Set(nodes.map(\.index)) }
        return super.replaceSources(nodes, versions: versions)
    }

    override func dropSource(_ node: ReactiveNode) {
        unionIndices.remove(node.index)
        super.dropSource(node)
    }

    override func affected() -> ReactiveEntry? {
        forgetSources()
        return entry(.raise, deliver: onRaise)
    }
}

/// A graph-level reaction frame with no view-model lifecycle, for the tests
/// of the graph core: a settle that changes a node it read marks it dirty
/// and queues one run (R6.6 c, R9.2). A view-model's reactions are
/// `ReactiveReaction`s.
final class ReactiveReactionFrame: ReactiveFrame {
    private let body: () -> Void
    /// Set by a settle that changed a node the frame read; cleared before each
    /// run (R9.2). Read and written on the thread that holds the drain.
    private(set) var isDirty = false

    /// A reaction frame of `kind` (`effect`, `reaction`, … of R9.6) whose run
    /// is `body`.
    init(owner: any ReactiveOwner, kind: String, run body: @escaping () -> Void) {
        self.body = body
        super.init(owner: owner, kind: kind)
    }

    override var isReaction: Bool { true }

    override func affected() -> ReactiveEntry? {
        isDirty = true
        return runEntry()
    }

    private func runEntry() -> ReactiveEntry? {
        entry(.run) { self.process() }
    }

    /// Starts the frame with its first run as a drain entry (R12.9 at graph
    /// level): the runs that its writes queue come after it, and the drain
    /// delivers them when it is idle.
    func start() {
        ReactiveGate.perform { [self] in
            isDirty = true
            guard let entry = runEntry() else { return }
            // The displaced owner is released after the lock.
            _ = ReactiveGraph.shared.withLock { state -> (any ReactiveOwner)? in
                let displaced = state.setDrainOwner(entry.owner)
                state.enqueue([entry])
                return displaced
            }
            ReactiveDrain.drain()
        }
    }

    /// One run (R9.2): skipped when the frame is no longer dirty. A run clears
    /// the flag first; afterwards the frame stays dirty only when a node it
    /// read changed after it read it.
    func process() {
        guard isDirty else { return }
        isDirty = false
        _ = ReactiveTracking.run(.frame(self), evaluation: false, body)
        if isDirty && !ReactiveGraph.shared.withLock({ _ in changedSinceRead }) { isDirty = false }
    }
}
