//
// CurrentValueStream — the stream behind `DerivedProperty.values`
// (spec/15 §4.3, ADR-0450).
//
import Combine
import Foundation

/// Replays the current value to each new subscriber, then delivers each later
/// value.
///
/// `set(_:)` puts a value into every inbox, and `deliver()` empties the
/// inboxes, so the property can deliver `valueChanged` between them. An inbox
/// is emptied by one call at a time, on any thread. A value that a subscriber
/// stores during a delivery therefore arrives after the value that it handles,
/// and no subscriber receives an older value last. A Combine
/// `CurrentValueSubject` gives neither: a nested `send(_:)` overtakes the outer
/// one for the later subscribers.
final class CurrentValueStream<Output>: Publisher {
    typealias Failure = Never

    /// One subscriber, with the values that it has not received yet.
    fileprivate final class Inbox: Subscription {
        private let lock = NSLock()
        private var subscriber: AnySubscriber<Output, Never>?
        private var pending: [Output]
        private var demand: Subscribers.Demand = .none
        private var completes = false
        /// True while a call delivers to the subscriber, and until `start()`.
        private var busy = true
        private weak var stream: CurrentValueStream?

        init(_ stream: CurrentValueStream, _ subscriber: AnySubscriber<Output, Never>) {
            self.stream = stream
            self.subscriber = subscriber
            self.pending = stream.current.map { [$0] } ?? []
        }

        /// Opens the inbox once the subscriber has its subscription, so that a
        /// `complete()` on another thread cannot overtake it.
        func start() {
            lock.withLock { busy = false }
            empty()
        }

        func request(_ more: Subscribers.Demand) {
            lock.withLock { demand += more }
            empty()
        }

        func cancel() {
            stream?.remove(self)
            // Released after the lock, as in `set(_:)`.
            let released = lock.withLock { () -> (AnySubscriber<Output, Never>?, [Output]) in
                defer { (subscriber, pending, completes) = (nil, [], false) }
                return (subscriber, pending)
            }
            withExtendedLifetime(released) {}
        }

        /// Adds `value`. Of the values beyond the demand, only the newest stays,
        /// as in a `CurrentValueSubject`. Returns the one that it replaces.
        func add(_ value: Output) -> Output? {
            lock.withLock {
                defer { pending.append(value) }
                guard let limit = demand.max, pending.count > limit else { return nil }
                return pending.removeLast()
            }
        }

        func complete() {
            lock.withLock { completes = true }
            empty()
        }

        /// Delivers the pending values in order, as far as the demand goes,
        /// unless another call already does.
        func empty() {
            lock.lock()
            guard !busy else { return lock.unlock() }
            busy = true
            while let subscriber, demand > .none, !pending.isEmpty {
                let value = pending.removeFirst()
                demand -= 1
                lock.unlock()
                let more = subscriber.receive(value)
                lock.lock()
                demand += more
            }
            busy = false
            guard completes, let finished = subscriber else { return lock.unlock() }
            (subscriber, pending, completes) = (nil, [], false)
            lock.unlock()
            finished.receive(completion: .finished)
        }
    }

    private let lock = NSLock()
    fileprivate private(set) var current: Output?
    private var inboxes: [Inbox] = []
    private var completed = false

    func receive<S: Subscriber>(subscriber: S) where S.Input == Output, S.Failure == Never {
        let inbox = lock.withLock { () -> Inbox? in
            guard !completed else { return nil }
            let inbox = Inbox(self, AnySubscriber(subscriber))
            inboxes.append(inbox)
            return inbox
        }
        // After disposal: completion only (ADR-0310).
        guard let inbox else { return Empty().receive(subscriber: subscriber) }
        subscriber.receive(subscription: inbox)
        inbox.start()
    }

    /// Stores the current value and puts it into every inbox. Call `deliver()`
    /// after it.
    func set(_ value: Output) {
        // Released after the lock: a deinit can run code of the application.
        let released = lock.withLock { () -> [Output?] in
            defer { current = value }
            return inboxes.map { $0.add(value) } + [current]
        }
        withExtendedLifetime(released) {}
    }

    /// Empties every inbox, in the order of the subscriptions.
    func deliver() {
        for inbox in lock.withLock({ inboxes }) { inbox.empty() }
    }

    /// Releases the current value, delivers what the inboxes still hold, then
    /// completes each subscriber.
    func complete() {
        let (finished, released) = lock.withLock { () -> ([Inbox], Output?) in
            defer { (completed, current, inboxes) = (true, nil, []) }
            return (inboxes, current)
        }
        withExtendedLifetime(released) {}
        for inbox in finished { inbox.complete() }
    }

    private func remove(_ inbox: Inbox) {
        lock.withLock { inboxes.removeAll { $0 === inbox } }
    }
}
