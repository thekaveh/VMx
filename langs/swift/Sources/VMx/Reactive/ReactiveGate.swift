//
// ReactiveGate — the one drain of the process as a resource that a thread
// holds (R18.1, R18.2): a top-level write, a change scope, a library
// operation, an activation and a reaction's start hold it. A call from
// another thread waits for it, and the wait is an edge of `ThreadWaitGraph`.
//
// Rules of spec/proposals/2026-11-15-registered-reactive-state.md §3.16. The
// wait that would close a wait-for cycle is refused. The refused call then
// commits without the drain and leaves its settle, its send or its start to
// the drainer, as an entry of the queue.
//
// Lock order: the drain is held while user code runs, as a hub's drain is; it
// is no lock. The graph lock guards the holder, and `ThreadWaitGraph` takes
// its own lock inside it. A thread waits for the drain holding no VMx lock.
//
import Foundation

enum ReactiveGate {
    /// How a call entered.
    enum Entry {
        /// This thread is the drainer.
        case held
        /// The wait would have closed a cycle: the call runs without the
        /// drain (R18.2).
        case refused
    }

    /// True when this thread is the drainer.
    static var isHeld: Bool { ReactiveThread.current.gateDepth > 0 }

    /// Enters the drain, and waits while another thread holds it. Calls nest
    /// (R9.3). Inside a refused call every further call is refused at once, so
    /// a refused change scope runs without the drain to its end. Without
    /// `waits` a call that would wait is refused.
    static func enter(waits: Bool = true) -> Entry {
        let thread = ReactiveThread.current
        let graph = ReactiveGraph.shared
        if thread.refusals == 0,
            thread.gateDepth > 0
                || (waits ? graph.acquire(thread.id) : graph.tryAcquire(thread.id))
        {
            thread.gateDepth += 1
            return .held
        }
        thread.refusals += 1
        return .refused
    }

    /// Ends the call that `enter()` started. The outermost holder first runs
    /// what refused calls queued meanwhile. The outermost refused call requests
    /// one settle of what it committed (R18.2).
    static func leave(_ entry: Entry) {
        let thread = ReactiveThread.current
        switch entry {
        case .held:
            if thread.gateDepth == 1 {
                while !ReactiveGraph.shared.release() {
                    ReactiveTracking.asDrainer(ReactiveDrain.drain)
                }
            }
            thread.gateDepth -= 1
        case .refused:
            thread.refusals -= 1
            guard thread.refusals == 0, thread.hasUngatedCommits else { return }
            thread.hasUngatedCommits = false
            ReactiveDrain.request(.settle)
        }
    }

    /// Runs `body` inside `enter()` and `leave(_:)`.
    static func hold<T>(_ body: (Entry) throws -> T) rethrows -> T {
        let entry = enter()
        defer { leave(entry) }
        return try body(entry)
    }

    /// Runs `body` as the drainer when no other thread holds the drain, and
    /// returns `nil` otherwise. It never waits and records no edge, so a read
    /// may call it.
    static func tryHold<T>(_ body: () -> T) -> T? {
        let thread = ReactiveThread.current
        guard
            thread.refusals == 0,
            thread.gateDepth > 0 || ReactiveGraph.shared.tryAcquire(thread.id)
        else { return nil }
        thread.gateDepth += 1
        defer { leave(.held) }
        return body()
    }

    /// Runs `work` on the drainer (R18.5): on this thread once it holds the
    /// drain, or, after a refused wait, as an entry of the queue.
    static func perform(_ work: @escaping () -> Void) {
        hold { entry in
            if entry == .held { work() } else { ReactiveDrain.request(.work(work)) }
        }
    }

    /// Runs `body` as the drainer after `ReactiveGraph.append` took the free
    /// drain for this thread, also inside a refused call.
    static func runAcquired(_ body: () -> Void) {
        let thread = ReactiveThread.current
        let refusals = thread.refusals
        thread.refusals = 0
        thread.gateDepth = 1
        ReactiveTracking.asDrainer(body)
        leave(.held)
        thread.refusals = refusals
    }
}
