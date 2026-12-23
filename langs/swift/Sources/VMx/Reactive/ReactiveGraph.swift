//
// ReactiveGraph — the process-wide state of the reactive graph (R9.1): the
// index counter, the open epoch and its bound owner, the settle flags, the
// drain queue with its per-owner counts and repetitions, and the drain hold of
// library publications (R15.2).
//
// Lock order: the graph lock is a leaf. No user code runs, and no reference
// that the state drops is released, while it is held: a state change that
// removes references returns them, so they are released after the lock.
//
import Foundation

/// The state behind `ReactiveGraph.shared`. Every access goes through
/// `ReactiveGraph.withLock`.
struct ReactiveGraphState {
    /// The development bound: one entry processed this often in one drain
    /// (R9.6).
    static let drainLimit = 10_000
    /// Producer flushes deliver synchronously; this bounds their nesting
    /// (R9.8).
    static let flushDepthLimit = 32

    /// One process-wide creation-order counter for nodes and frames (R3.5).
    private var lastIndex: UInt64 = 0
    /// A copy of the override of R19.13 (`Reactive.developmentDiagnostics`),
    /// so that a write learns it from the lock it takes anyway (R19.7).
    var developmentOverride: Bool?

    // ── Epochs and settles (R6.4, R6.5, R7) ─────────────────────────────

    /// The open epoch: the nodes that one write or one change scope touches.
    private(set) var epoch: UInt64?
    private var lastEpoch: UInt64 = 0
    /// The nodes of the open epoch that took a snapshot, in touch order.
    private var touched: [ReactiveNode] = []
    /// The owner of the first node that the open epoch commits (R19.11);
    /// `nil` until a node commits.
    private var epochOwner: ReactiveBoundOwner?
    /// The bound owner of the next drain, set by the settle or the start that
    /// begins it, and read when the drain starts (R19.11).
    private var drainOwner: (any ReactiveOwner)?
    private(set) var settling = false
    private(set) var settleCounter: UInt64 = 0
    /// The derived nodes that a commit marked since the last settle batch.
    private var pending: [UInt64: ReactiveDerivedNode] = [:]

    // ── The drain (R9) ──────────────────────────────────────────────────

    /// The FIFO queue. A slot that a producer flush delivered is `nil`.
    private var queue: [ReactiveEntry?] = []
    private var head = 0
    private var draining = false
    /// The library publications that hold the drain now (R15.2): no drain
    /// starts until the outermost one returns.
    private(set) var holds = 0
    /// Queued announcement entries per owner, so that a direct send with
    /// nothing queued costs one lookup (R9.8).
    private var queuedAnnouncements: [ObjectIdentifier: Int] = [:]
    private var flushDepth = 0
    /// The deliveries of the active drain per entry identity; `nil` while no
    /// drain runs or its bound is off (R9.6).
    private var repetitions: [ObjectIdentifier: ReactiveRepetition]?
    /// The most repeated entries, once a delivery passed the bound (R9.6).
    private var overflow: [ReactiveRepetition]?

    /// True when no epoch, settle, drain, flush or hold is open and nothing
    /// is queued or bound.
    var isIdle: Bool {
        epoch == nil && epochOwner == nil && drainOwner == nil && !settling && !draining
            && flushDepth == 0 && holds == 0 && queue.isEmpty && queuedAnnouncements.isEmpty
    }

    mutating func nextIndex() -> UInt64 {
        lastIndex += 1
        return lastIndex
    }

    // ── Epochs ──────────────────────────────────────────────────────────

    mutating func openEpoch() {
        guard epoch == nil else { return }
        lastEpoch += 1
        epoch = lastEpoch
    }

    /// The first node that an epoch commits names the owner whose switch
    /// decides the drain bound, and whose hub receives its overflow (R19.11,
    /// §4.5).
    mutating func noteCommit(owner: (any ReactiveOwner)?) {
        // A commit during a settle (a deferred native commit) joins the
        // settle, whose drain owner is decided.
        if epochOwner == nil && !settling { epochOwner = ReactiveBoundOwner(owner: owner) }
    }

    mutating func appendTouched(_ node: ReactiveNode) {
        touched.append(node)
    }

    mutating func addPending(_ nodes: [ReactiveDerivedNode]) {
        for node in nodes { pending[node.index] = node }
    }

    mutating func takePending() -> [ReactiveDerivedNode] {
        let taken = Array(pending.values)
        pending.removeAll()
        return taken
    }

    /// Starts the settle of the open epoch, or returns `false` when none is
    /// open. The epoch's bound owner becomes the next drain's (R19.11).
    mutating func beginSettle() -> (started: Bool, displaced: (any ReactiveOwner)?) {
        guard epoch != nil else { return (false, nil) }
        let displaced = drainOwner
        drainOwner = epochOwner?.owner
        epochOwner = nil
        settling = true
        settleCounter += 1
        return (true, displaced)
    }

    /// Ends the settle: closes the epoch and returns the nodes it touched.
    mutating func endSettle() -> [ReactiveNode] {
        settling = false
        epoch = nil
        let nodes = touched
        touched = []
        return nodes
    }

    /// The owner whose start of a reaction begins the next drain (R19.11).
    mutating func setDrainOwner(_ owner: (any ReactiveOwner)?) -> (any ReactiveOwner)? {
        let displaced = drainOwner
        drainOwner = owner
        return displaced
    }

    // ── The queue ───────────────────────────────────────────────────────

    /// Appends entries to the FIFO drain queue (R9.1).
    mutating func enqueue(_ entries: [ReactiveEntry]) {
        for entry in entries {
            queue.append(entry)
            if let key = entry.announcingOwner {
                queuedAnnouncements[key, default: 0] += 1
            }
        }
    }

    /// An entry left the queue: delivered, dropped or abandoned.
    private mutating func dequeued(_ entry: ReactiveEntry) {
        guard let key = entry.announcingOwner, let count = queuedAnnouncements[key] else { return }
        queuedAnnouncements[key] = count > 1 ? count - 1 : nil
    }

    /// The queued announcement entries of `owner` (R9.8).
    func queuedAnnouncements(of owner: any ReactiveOwner) -> Int {
        queuedAnnouncements[ObjectIdentifier(owner)] ?? 0
    }

    /// The entries that wait in the queue.
    var queuedEntries: Int {
        queue[head...].reduce(0) { $1 == nil ? $0 : $0 + 1 }
    }

    /// Holds the drain for a library publication (R15.2).
    mutating func holdDrain() {
        holds += 1
    }

    /// Ends one hold of the drain.
    mutating func releaseDrain() {
        holds -= 1
    }

    /// Starts a drain, or returns `false` when one is active or the queue is
    /// empty. Either way the drain owner is consumed: a drain keeps the bound
    /// owner it started with (R19.11). While a library publication holds the
    /// drain, nothing starts and the owner is kept for the drain that starts
    /// when the outermost publication returns (R15.2).
    mutating func beginDrain() -> (started: Bool, bound: (any ReactiveOwner)?) {
        guard holds == 0 else { return (false, nil) }
        let bound = drainOwner
        drainOwner = nil
        guard !draining, head < queue.count else { return (false, bound) }
        draining = true
        return (true, bound)
    }

    /// Starts one drain entry outside the queue, a reaction's start (R12.9):
    /// the drain counts as active, so a write only appends its entries.
    /// Returns `false`, and changes nothing, while a drain is active or a
    /// library publication holds it.
    mutating func beginEntry() -> Bool {
        guard !draining, holds == 0 else { return false }
        draining = true
        return true
    }

    /// Ends the entry that `beginEntry()` started.
    mutating func endEntry() {
        draining = false
    }

    /// Turns the repetition count of the active drain on or off (R9.6).
    mutating func countRepetitions(_ counted: Bool) {
        repetitions = counted ? [:] : nil
    }

    /// Takes the next entry of the active drain; `nil` when the queue is
    /// empty. `deliver` is `false` when the entry passed the development bound.
    mutating func nextEntry() -> (entry: ReactiveEntry, deliver: Bool)? {
        while head < queue.count {
            let slot = queue[head]
            queue[head] = nil
            head += 1
            guard let entry = slot else { continue }
            dequeued(entry)
            return (entry, countDelivery(entry))
        }
        return nil
    }

    var hasOverflow: Bool { overflow != nil }

    /// Ends the drain. Returns the abandoned rest of the queue and the counts,
    /// to release after the lock, and the most repeated entries when the drain
    /// passed the bound (R9.6).
    mutating func endDrain() -> (released: [Any], overflow: [ReactiveRepetition]?) {
        let rest = queue[head...].compactMap { $0 }
        for entry in rest { dequeued(entry) }
        let released: [Any] = [queue, repetitions as Any]
        let repeats = overflow
        queue = []
        head = 0
        repetitions = nil
        overflow = nil
        draining = false
        return (released, repeats)
    }

    /// Counts one delivery of the active drain, also one that a producer flush
    /// makes (R9.6, R9.8). Returns `false` when the entry passed the bound.
    private mutating func countDelivery(_ entry: ReactiveEntry) -> Bool {
        guard overflow == nil else { return false }
        guard var counts = repetitions else { return true }
        repetitions = nil
        let key = ObjectIdentifier(entry.identity)
        let order = counts.count
        var repetition = counts[key] ?? ReactiveRepetition(identity: entry.identity, order: order)
        repetition.count += 1
        counts[key] = repetition
        if repetition.count > Self.drainLimit {
            let repeats = counts.values.filter { $0.count > 1 }.sorted {
                $0.count != $1.count ? $0.count > $1.count : $0.order < $1.order
            }
            overflow = Array(repeats.prefix(10))
        }
        repetitions = counts
        return overflow == nil
    }

    // ── The producer flush (R9.8) ───────────────────────────────────────

    /// Starts a producer flush for `owner`, or returns `false` when nothing of
    /// it is queued or flushes nest 32 deep.
    mutating func beginFlush(of owner: ObjectIdentifier) -> Bool {
        guard queuedAnnouncements[owner] != nil, flushDepth < Self.flushDepthLimit else {
            return false
        }
        flushDepth += 1
        return true
    }

    mutating func endFlush() {
        flushDepth -= 1
    }

    /// The next queued announcement at or after `position` while `owner` has
    /// one queued, or `nil`. At the bound the entry stays queued and the drain
    /// abandons the queue (R9.6).
    mutating func nextFlushed(_ owner: ObjectIdentifier, _ position: inout Int) -> ReactiveEntry? {
        guard queuedAnnouncements[owner] != nil else { return nil }
        position = max(position, head)
        while position < queue.count {
            let index = position
            position += 1
            guard let entry = queue[index], entry.kind == .announce else { continue }
            guard countDelivery(entry) else { return nil }
            queue[index] = nil
            dequeued(entry)
            return entry
        }
        return nil
    }
}

/// The owner that an epoch committed first; `owner` is `nil` for a node with
/// no owner (R19.11).
struct ReactiveBoundOwner {
    let owner: (any ReactiveOwner)?
}

/// How often the active drain processed one entry (R9.6).
struct ReactiveRepetition {
    let identity: any ReactiveEntrySource
    /// The order of the entry's first delivery, which breaks ties.
    let order: Int
    var count = 0
}

/// The process-wide graph state behind one leaf lock.
final class ReactiveGraph: @unchecked Sendable {
    static let shared = ReactiveGraph()

    private let lock = NSLock()
    private var state = ReactiveGraphState()

    /// Runs `body` with the state under the lock. `body` must not run user
    /// code or release a reference that the state drops.
    func withLock<R>(_ body: (inout ReactiveGraphState) -> R) -> R {
        lock.lock()
        defer { lock.unlock() }
        return body(&state)
    }
}
