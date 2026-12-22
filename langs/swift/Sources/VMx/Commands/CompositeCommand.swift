import Combine
//
// CompositeCommand — aggregates N inner commands.
//
// See spec/04-commands.md §8.1 and ADR-0012.
//
// Behaviour:
// - canExecute() returns true iff at least one inner canExecute() is true (OR).
// - execute() invokes only the inners whose canExecute() is currently true.
// - blockedReason() is nil while canExecute() is true; otherwise it is the first
//   non-nil inner reason in child order (ReasonedCommand, ADR-0331, CMDD-022).
// - canExecuteChanged forwards every inner canExecuteChanged emission through
//   the composite's own stream. With no inners it never emits until disposal.
// - dispose() makes the composite inert and is idempotent (spec §8.4,
//   ADR-0134): it releases the inner subscriptions, notifies once, and
//   completes canExecuteChanged. The inner commands stay owned by their creator.
// - Registered reactive state (phase 4, behind the internal switch): the
//   composite has no predicate and no frame of its own; a canExecute() or
//   blockedReason() call inside a frame records its raise node (R10.7,
//   R10.8). execute() and dispose() trap inside an evaluation frame and run
//   untracked (R5.7).
//
import Foundation

public final class CompositeCommand: Command, ReasonedCommand {
    private let inners: [Command]
    private let disposal = DisposalFlag()
    private let changes: WrapperChangeStream

    public init(_ inner: Command...) {
        self.inners = inner
        self.changes = WrapperChangeStream(forwarding: inner.map { $0.canExecuteChanged })
    }

    // The disposal re-reads below follow a call-out that may dispose this wrapper.
    public func canExecute() -> Bool {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { changes._recordRaise() } }
        guard !disposal.isDisposed else { return false }
        for c in inners where c.canExecute() { return !disposal.isDisposed }
        return false
    }

    public func execute() {
        ReactiveLibrary.trapping("execute()", .call) { executeNow() }
    }

    private func executeNow() {
        // A child may dispose the composite; no later child runs once disposal
        // is observed (spec §8.4, ADR-0134).
        for c in inners {
            if disposal.isDisposed { return }
            if c.canExecute() && !disposal.isDisposed { c.execute() }
        }
    }

    /// The first non-nil inner reason in child order, reported only while every child is blocked
    /// (spec §8.1, ADR-0331, CMDD-022). Nil once disposed, before any inner command is read.
    public func blockedReason() -> String? {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { changes._recordRaise() } }
        guard !disposal.isDisposed, !canExecute() else { return nil }
        for c in inners {
            // A child's reason function may dispose the composite: stop reading the children then.
            guard !disposal.isDisposed else { return nil }
            if let reason = (c as? ReasonedCommand)?.blockedReason() {
                return disposal.isDisposed ? nil : reason
            }
        }
        return nil
    }

    public var canExecuteChanged: AnyPublisher<Void, Never> {
        changes.publisher
    }

    /// Makes the composite inert (spec §8.4, ADR-0134). Idempotent. Releases
    /// the inner subscriptions, notifies once, and completes
    /// `canExecuteChanged`; the inner commands stay owned by their creator.
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) {
            _ = disposal.markDisposed()
            changes.close()
        }
    }
}
