//
// ReactiveFrame — the frames of commands and reactions at graph level (R6.6,
// R9.2, R10.3). #2140 builds the commands on them; the reactions of a
// view-model are in Reactions.swift.
//
import Foundation

/// A command predicate or a reaction: a consumer that a settle can affect
/// (R6.6).
class ReactiveFrame: ReactiveEntrySource {
    /// The creation-order index (R3.5).
    let index: UInt64
    private weak var owner: (any ReactiveOwner)?
    /// `command`, or the reaction kind of R9.6.
    let kind: String
    /// The nodes that the last run read, in read order (R5.2).
    private(set) var sources: [ReactiveNode] = []
    /// The version of each source when the run first read it (R9.2).
    private(set) var sourceVersions: [UInt64] = []
    /// Set by `release()` (R17.1): the frame keeps no source again, also
    /// from a run in progress.
    private(set) var isReleased = false

    init(owner: any ReactiveOwner, kind: String) {
        self.index = ReactiveGraph.shared.withLock { $0.nextIndex() }
        self.owner = owner
        self.kind = kind
    }

    /// `Class(name):command#index` or `Class(name):kind#index` (R9.6).
    var entryName: String {
        "\(owner?.reactiveLabel ?? "?"):\(kind)#\(index)"
    }

    /// True for a reaction: its runs follow the command raises (R6.6).
    var isReaction: Bool { false }

    /// A settle changed a node that the frame read: the entry to queue, or
    /// `nil` (R6.6 b, c).
    func affected() -> ReactiveEntry? { nil }

    /// True when a node the frame read changed after the frame read it (R9.2).
    var changedSinceRead: Bool {
        zip(sources, sourceVersions).contains { $0.version != $1 }
    }

    /// Replaces the sources with the reads of a run and returns the old ones.
    func replaceSources(_ nodes: [ReactiveNode], versions: [UInt64]) -> [ReactiveNode] {
        let old = sources
        sources = nodes
        sourceVersions = versions
        return old
    }

    /// Forgets the sources and removes their edges to the frame (R6.6 b,
    /// R12.4: a raise or a stop forgets the dependencies).
    func forgetSources() {
        for source in replaceSources([], versions: []) { source.unlink(index) }
    }

    /// Removes `node` from the sources, with its version: the graph release
    /// of `node` (R17.1).
    func dropSource(_ node: ReactiveNode) {
        guard let position = sources.firstIndex(where: { $0 === node }) else { return }
        sources.remove(at: position)
        sourceVersions.remove(at: position)
    }

    /// False once the frame keeps no reads: after its release (R17.1). A run
    /// in progress then commits none.
    var keepsReads: Bool { !isReleased }

    /// The graph release of the frame (R17.1): it forgets its sources and
    /// records none again.
    func release() {
        isReleased = true
        forgetSources()
    }

    /// An entry of this frame, held with its owner while it is queued; `nil`
    /// once the owner is gone.
    func entry(_ kind: ReactiveEntry.Kind, deliver: @escaping () -> Void) -> ReactiveEntry? {
        guard let owner else { return nil }
        return ReactiveEntry(kind: kind, owner: owner, identity: self, deliver: deliver)
    }
}

/// The frame of a command predicate: a settle that changes a node it read
/// queues one raise and clears its reads (R6.6 b, R10.3).
final class ReactiveCommandFrame: ReactiveFrame {
    private let onRaise: () -> Void

    init(owner: any ReactiveOwner, onRaise: @escaping () -> Void) {
        self.onRaise = onRaise
        super.init(owner: owner, kind: "command")
    }

    /// Runs `predicate` as an evaluation frame of this command (R10.2). A
    /// write inside it fails the run, and the reads stay (R16.4, R16.7).
    func evaluate<T>(_ predicate: () -> T) -> Result<T, ReactiveError> {
        let (result, failure) = ReactiveTracking.run(.frame(self), evaluation: true, predicate)
        ReactiveLibrary.commitDeferredNatives()
        if let failure { return .failure(failure) }
        return .success(result)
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
    /// run (R9.2).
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

    /// One run (R9.2): skipped when the frame is no longer dirty. A run clears
    /// the flag first; afterwards the frame stays dirty only when a node it
    /// read changed after it read it.
    func process() {
        guard isDirty else { return }
        isDirty = false
        _ = ReactiveTracking.run(.frame(self), evaluation: false, body)
        if isDirty && !changedSinceRead { isDirty = false }
    }
}
