//
// ReactiveDrain — the process-wide drain (R9): one FIFO queue of announce,
// raise and run entries, the drop and skip rules, re-entrant appends, the
// development bound with its overflow report (R9.6, §4.5), and the producer
// flush (R9.8).
//
import Foundation

/// One entry of the drain queue (R9.1).
struct ReactiveEntry {
    enum Kind {
        case announce
        case raise
        case run
    }

    let kind: Kind
    /// Held while the entry is queued: the entry is dropped once this owner
    /// published Disposed (R9.2, R9.5).
    let owner: (any ReactiveOwner)?
    /// The node of an announcement, or the frame of a raise or a run. The
    /// development bound counts by it (R9.6).
    let identity: any ReactiveEntrySource
    let deliver: () -> Void

    /// The owner whose queued-announcement count includes this entry (R9.8).
    var announcingOwner: ObjectIdentifier? {
        guard kind == .announce, let owner else { return nil }
        return ObjectIdentifier(owner)
    }

    /// The owner published Disposed: the entry is not delivered (R9.2).
    var isDropped: Bool { owner?.hasPublishedDisposed ?? false }
}

enum ReactiveDrain {
    /// Appends entries to the drain queue (R9.1).
    static func enqueue(_ entries: [ReactiveEntry]) {
        ReactiveGraph.shared.withLock { $0.enqueue(entries) }
    }

    /// Runs the queue in FIFO order until it is empty (R9.2). A write made
    /// while a drain is active only appends its entries (R9.3), so delivery
    /// never recurses on the call stack. Entries run untracked (R5.8). The
    /// bound owner is the owner that the starting write committed first
    /// (R19.11); a write made during the drain does not change it. Past the
    /// development bound the drain reports the overflow, never throws it, and
    /// abandons the rest of the queue (R9.6, §4.5).
    static func drain() {
        let begun = ReactiveGraph.shared.withLock { $0.beginDrain() }
        guard begun.started else { return }
        let counted = Reactive.developmentDiagnostics(for: begun.bound)
        ReactiveGraph.shared.withLock { $0.countRepetitions(counted) }
        ReactiveTracking.untracked {
            while let next = ReactiveGraph.shared.withLock({ $0.nextEntry() }), next.deliver {
                if !next.entry.isDropped { next.entry.deliver() }
                // A producer flush inside the entry may have passed the bound.
                if ReactiveGraph.shared.withLock({ $0.hasOverflow }) { break }
            }
        }
        let ended = ReactiveGraph.shared.withLock { $0.endDrain() }
        if let repeats = ended.overflow { report(repeats, boundTo: begun.bound) }
    }

    /// Runs `body`, the start of a reaction of `owner`, as one drain entry
    /// (R12.9): synchronously at its call site, never queued, and untracked.
    /// While it runs the drain counts as active, so its writes settle at once
    /// and only append their entries, and the reaction is never re-entered
    /// by its own write. When no drain or library publication was active and
    /// no change scope is open, the queue is drained after `body`, bound to
    /// `owner` (R19.11); otherwise the outer drain, publication or scope
    /// delivers the entries.
    static func runAsEntry(of owner: (any ReactiveOwner)?, _ body: () -> Void) {
        guard ReactiveGraph.shared.withLock({ $0.beginEntry() }) else {
            ReactiveTracking.untracked(body)
            return
        }
        ReactiveTracking.untracked(body)
        let drains = ReactiveThread.current.changeDepth == 0
        // The displaced owner is released after the lock.
        _ = ReactiveGraph.shared.withLock { state -> (any ReactiveOwner)? in
            state.endEntry()
            return drains ? state.setDrainOwner(owner) : nil
        }
        if drains { drain() }
    }

    /// Reports an overflow (R9.6, §4.5): the entry names of R9.6 with their
    /// counts, most repeated first, at most ten. The diagnostic handler of the
    /// hub of `owner`, the bound owner, receives it; without one, the report
    /// sink receives the text of `ReactiveError.overflow`. Every overflow is
    /// reported, and none traps, unlike the hub's own overflow without a
    /// handler (spec/03 §3.3).
    private static func report(
        _ repeats: [ReactiveRepetition], boundTo owner: (any ReactiveOwner)?
    ) {
        let report = MessageHubOverflowError(
            limit: ReactiveGraphState.drainLimit,
            messageTypes: repeats.map { "\($0.identity.entryName) x\($0.count)" })
        guard let handler = owner?.overflowHandler else {
            return ReactiveDiagnostics.deliver(
                ReactiveError(overflow: report).description, owner: owner)
        }
        ReactiveTracking.untracked { handler(report) }
    }

    /// Producer order (R9.8): before `owner` sends outside the graph, delivers
    /// in queue order the queued announcements up to and including the owner's
    /// last one. The end is found again after each delivery, so an
    /// announcement of `owner` that an observer queues during the flush is
    /// delivered too. Raises and runs keep their places. Each delivery counts
    /// toward the bound of the active drain; at the bound the entry stays
    /// queued, and the drain reports the overflow. Flushes nest at most 32
    /// deep. The library publications of the view-model classes call it
    /// (`ComponentVMBase._libraryPublication`), and so does a disposal before
    /// Disposed (R9.5). The other library classes call it with the sender of
    /// their messages (`ReactiveLibrary.flushSender`).
    static func flushProducer(_ owner: AnyObject) {
        let key = ObjectIdentifier(owner)
        guard ReactiveGraph.shared.withLock({ $0.beginFlush(of: key) }) else { return }
        var position = 0
        ReactiveTracking.untracked {
            while let entry = ReactiveGraph.shared.withLock({ $0.nextFlushed(key, &position) }) {
                if !entry.isDropped { entry.deliver() }
            }
        }
        ReactiveGraph.shared.withLock { $0.endFlush() }
    }
}
