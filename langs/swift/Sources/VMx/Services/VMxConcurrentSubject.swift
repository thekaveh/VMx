//
// A Combine subject that calls subscribers outside its lock (spec/06 §3.2, ADR-0174).

import Foundation
import Combine

/// A `Subject` whose `send(_:)` snapshots subscribers under a brief lock and
/// invokes them OUTSIDE the lock, so a slow consumer parked in one
/// subscriber's closure cannot block a concurrent `send(_:)` on the same
/// subject from another thread.
///
/// Combine's `PassthroughSubject` serializes `send(_:)` invocations — a parked
/// subscriber blocks every subsequent `send(_:)` on the same subject until the
/// in-progress call returns. That breaks the cross-language contract
/// (spec/06 §3.2 / COMP-006): a slow consumer on one child must not block the
/// publication of another child's `isCurrent` change. C#/Python/TypeScript use
/// delegate invocations or reactivex/rxjs Subjects that invoke subscribers
/// without holding a per-subject send lock; this custom Subject mirrors that
/// concurrency contract in Swift. Drop-in replacement for `PassthroughSubject`
/// on the per-VM `propertyChangedSubject` and on every `FormVM` channel
/// (ADR-0174). One `send(_:)` delivers to subscribers in subscription order;
/// two concurrent `send(_:)` calls are not ordered. Like `PassthroughSubject`,
/// it honors each subscriber's demand: a value that arrives while a
/// subscriber has no outstanding demand is dropped for that subscriber.
final class VMxConcurrentSubject<Output, Failure: Error>: Subject {
    private final class TokenSubscription: Subscription {
        private weak var parent: VMxConcurrentSubject<Output, Failure>?
        private let token: UUID
        private var cancelled = false
        init(parent: VMxConcurrentSubject<Output, Failure>, token: UUID) {
            self.parent = parent
            self.token = token
        }
        func request(_ demand: Subscribers.Demand) {
            parent?.addDemand(demand, token: token)
        }
        func cancel() {
            guard !cancelled else { return }
            cancelled = true
            parent?.removeSubscriber(token: token)
        }
    }

    private final class Entry {
        let receiveValue: (Output) -> Subscribers.Demand
        let receiveCompletion: (Subscribers.Completion<Failure>) -> Void
        // Both are guarded by the subject's `lock`.
        var cancelled: Bool = false
        var demand: Subscribers.Demand = .none
        init(
            receiveValue: @escaping (Output) -> Subscribers.Demand,
            receiveCompletion: @escaping (Subscribers.Completion<Failure>) -> Void
        ) {
            self.receiveValue = receiveValue
            self.receiveCompletion = receiveCompletion
        }
    }

    private let lock = NSLock()
    // Kept in subscription order, so one sender delivers in that order.
    private var entries: [(token: UUID, entry: Entry)] = []
    private var finished = false

    public func send(_ value: Output) {
        lock.lock()
        let snapshot = entries
        let isFinished = finished
        lock.unlock()
        if isFinished { return }
        for item in snapshot where claimDemand(item.entry) {
            // No lock is held while the subscriber runs.
            let more = item.entry.receiveValue(value)
            if more > .none {
                lock.lock()
                if !item.entry.cancelled { item.entry.demand += more }
                lock.unlock()
            }
        }
    }

    /// Takes one unit of demand from a live entry under `lock`. Returns
    /// `false`, so the value is dropped for that entry, when it was cancelled
    /// or has no outstanding demand, as `PassthroughSubject` does.
    private func claimDemand(_ entry: Entry) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !entry.cancelled, entry.demand > .none else { return false }
        if entry.demand != .unlimited { entry.demand -= 1 }
        return true
    }

    /// Reads `cancelled` under `lock`; `removeSubscriber` sets it there.
    private func isLive(_ entry: Entry) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return !entry.cancelled
    }

    /// Adds demand that a subscriber requested through its subscription.
    fileprivate func addDemand(_ demand: Subscribers.Demand, token: UUID) {
        guard demand > .none else { return }
        lock.lock()
        if let entry = entries.first(where: { $0.token == token })?.entry {
            entry.demand += demand
        }
        lock.unlock()
    }

    public func send(completion: Subscribers.Completion<Failure>) {
        lock.lock()
        if finished {
            lock.unlock()
            return
        }
        if case .finished = completion { finished = true }
        let snapshot = entries.map(\.entry)
        if case .finished = completion { entries.removeAll() }
        lock.unlock()
        for entry in snapshot where isLive(entry) {
            entry.receiveCompletion(completion)
        }
    }

    public func send(subscription: any Subscription) {
        // VMx publishes via send(_:), not via subscription handshake; this
        // exists only to satisfy the Subject protocol.
    }

    public func receive<S>(subscriber: S) where S: Subscriber, S.Failure == Failure, S.Input == Output {
        let token = UUID()
        // Capture subscriber strongly in the closures. `entries` holds the
        // Entry which holds the closures; removeSubscriber releases both.
        let entry = Entry(
            receiveValue: { value in subscriber.receive(value) },
            receiveCompletion: { completion in subscriber.receive(completion: completion) }
        )
        lock.lock()
        let alreadyFinished = finished
        if !alreadyFinished {
            entries.append((token: token, entry: entry))
        }
        lock.unlock()
        subscriber.receive(subscription: TokenSubscription(parent: self, token: token))
        if alreadyFinished {
            subscriber.receive(completion: .finished)
        }
    }

    fileprivate func removeSubscriber(token: UUID) {
        lock.lock()
        let index = entries.firstIndex { $0.token == token }
        let removed = index.map { entries.remove(at: $0).entry }
        removed?.cancelled = true
        lock.unlock()
        // The entry owns the subscriber; release it after `lock` (non-recursive)
        // so a subscriber deinit can subscribe to or send on this subject.
        withExtendedLifetime(removed) {}
    }
}
