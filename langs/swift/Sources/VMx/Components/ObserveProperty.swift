//
// observeProperty — the typed value stream of one component view-model property.
//
// See spec/05-component-vm.md §2.4 (CVM-014 to CVM-016).
//
import Combine
import Foundation

/// The value stream of one property of `source`, comparing values with `Equatable`.
///
/// Each subscription reads the property during its subscribe call and emits that
/// value, then emits each changed value, and completes when `source` is disposed.
/// Notifications of other properties do not read this property. Cancelling the
/// subscription detaches it from `source`.
///
/// The property can change on more than one thread. A subscription delivers one value
/// at a time and no older value after a newer one, and it can skip a value that a
/// newer one replaced (ADR-0478).
public func observeProperty<Source: ComponentVMBase, Value: Equatable>(
    _ source: Source,
    _ propertyName: String,
    _ keyPath: KeyPath<Source, Value>
) -> AnyPublisher<Value, Never> {
    observeProperty(source, propertyName, keyPath, isEqual: { $0 == $1 })
}

/// The value stream of one property of `source`, comparing values with `isEqual`.
///
/// Behaves as the `Equatable` overload does; a value that `isEqual` reports equal to
/// the previous value is not emitted.
public func observeProperty<Source: ComponentVMBase, Value>(
    _ source: Source,
    _ propertyName: String,
    _ keyPath: KeyPath<Source, Value>,
    isEqual: @escaping (Value, Value) -> Bool
) -> AnyPublisher<Value, Never> {
    PropertyValuePublisher(
        source: source,
        propertyName: propertyName,
        keyPath: keyPath,
        isEqual: isEqual
    )
    .eraseToAnyPublisher()
}

/// The publisher behind `observeProperty`. Each subscription gets its own endpoint.
private struct PropertyValuePublisher<Source: ComponentVMBase, Value>: Publisher {
    typealias Output = Value
    typealias Failure = Never

    let source: Source
    let propertyName: String
    let keyPath: KeyPath<Source, Value>
    let isEqual: (Value, Value) -> Bool

    func receive<Downstream: Subscriber>(subscriber: Downstream)
    where Downstream.Input == Value, Downstream.Failure == Never {
        let endpoint = PropertyValueEndpoint(
            source: source,
            propertyName: propertyName,
            keyPath: keyPath,
            isEqual: isEqual,
            downstream: AnySubscriber(subscriber)
        )
        subscriber.receive(subscription: endpoint)
        endpoint.attach()
    }
}

/// One subscription to `observeProperty` (spec/05 §2.4 rule 8). It owns the
/// subscription's baseline, the values it has not delivered yet, and its demand.
///
/// A read is accepted only if no other read was accepted since it began; else the
/// property is read again. Each accepted read therefore began after the one before
/// it ended, so the values are queued in the order in which the property had them.
/// One caller at a time delivers the queue. `lock` guards the state, and it is not
/// held while the key path, `isEqual` or the downstream subscriber runs.
private final class PropertyValueEndpoint<Source: ComponentVMBase, Value>: Subscription {
    // Recursive: releasing a value or the subscriber under it can run a `deinit`
    // that cancels this subscription.
    private let lock = NSRecursiveLock()
    /// The observed view-model; `nil` once the stream takes no more values.
    private var source: Source?
    private let propertyName: String
    private let keyPath: KeyPath<Source, Value>
    private let isEqual: (Value, Value) -> Bool
    private var downstream: AnySubscriber<Value, Never>?
    private var attachment: AnyCancellable?
    /// The value of the last accepted read that changed it; `nil` before the first
    /// read.
    private var baseline: Value?
    /// Counts the accepted reads.
    private var accepted = 0
    /// Notifications whose read is not finished.
    private var reading = 0
    /// The property was announced before the baseline was read.
    private var announcedEarly = false
    private var queue: [Value] = []
    private var demand: Subscribers.Demand = .none
    /// The source completed during a read, so the stream completes after its value.
    private var completing = false
    private var completePending = false
    private var delivering = false

    init(
        source: Source,
        propertyName: String,
        keyPath: KeyPath<Source, Value>,
        isEqual: @escaping (Value, Value) -> Bool,
        downstream: AnySubscriber<Value, Never>
    ) {
        self.source = source
        self.propertyName = propertyName
        self.keyPath = keyPath
        self.isEqual = isEqual
        self.downstream = downstream
    }

    /// Attaches to the source's VM-local surface, then reads the property and
    /// delivers that value as the baseline. Called once, before the subscribe call
    /// returns.
    func attach() {
        guard let target = lock.withLock({ source }) else { return }
        let subscription = target.propertyChanged.sink(
            receiveCompletion: { [weak self] _ in self?.finish() },
            receiveValue: { [weak self] name in self?.propertyDidChange(name) }
        )
        let isAttached = lock.withLock {
            guard source != nil else { return false }
            attachment = subscription
            return true
        }
        guard isAttached else {
            // Finished or cancelled during `sink`: the subscription is not needed.
            subscription.cancel()
            return
        }
        // A subscription after disposal receives no value and completes at once.
        if target.status == .disposed {
            finish()
            return
        }

        let initial = target[keyPath: keyPath]
        lock.lock()
        guard source != nil else {
            lock.unlock()
            return
        }
        baseline = initial
        queue.append(initial)
        delivering = true
        let readsAgain = announcedEarly
        if readsAgain { reading += 1 }
        lock.unlock()
        deliver()
        if readsAgain { readChange() }
    }

    /// Handles one VM-local notification. A notification of another name returns
    /// before the property is read.
    private func propertyDidChange(_ name: String) {
        guard name == propertyName else { return }
        lock.lock()
        guard baseline != nil else {
            announcedEarly = true
            lock.unlock()
            return
        }
        reading += 1
        lock.unlock()
        readChange()
    }

    /// Reads the property for one notification, which `reading` counts already.
    private func readChange() {
        while true {
            lock.lock()
            guard let target = source, let previous = baseline else {
                lock.unlock()
                return
            }
            let acceptedBefore = accepted
            lock.unlock()

            let next = target[keyPath: keyPath]
            let differs = !isEqual(previous, next)

            lock.lock()
            guard source != nil else {
                lock.unlock()
                return
            }
            guard accepted == acceptedBefore else {
                lock.unlock()
                continue
            }
            accepted += 1
            if differs {
                baseline = next
                queue.append(next)
            }
            reading -= 1
            let finishes = completing && reading == 0
            lock.unlock()
            if finishes { finish() } else { drain() }
            return
        }
    }

    /// Ends the stream after the queued values, and after the value of a read that
    /// runs. Called when the VM-local surface completes or when the source is
    /// disposed.
    private func finish() {
        lock.lock()
        guard source != nil else {
            lock.unlock()
            return
        }
        guard reading == 0 else {
            completing = true
            lock.unlock()
            return
        }
        source = nil
        completePending = true
        let subscription = attachment
        attachment = nil
        lock.unlock()
        subscription?.cancel()
        drain()
    }

    /// Delivers the queue unless another call already does.
    private func drain() {
        let isClaimed = lock.withLock {
            guard !delivering else { return false }
            delivering = true
            return true
        }
        if isClaimed { deliver() }
    }

    /// Delivers queued values while the subscriber has demand, then the completion
    /// once the queue is empty. A value queued during delivery is sent by the same
    /// loop. The caller claimed `delivering`.
    private func deliver() {
        lock.lock()
        while let subscriber = downstream, demand > .none, !queue.isEmpty {
            let value = queue.removeFirst()
            if demand != .unlimited { demand -= 1 }
            lock.unlock()
            let more = subscriber.receive(value)
            lock.lock()
            demand += more
        }
        var completion: AnySubscriber<Value, Never>?
        if completePending, queue.isEmpty {
            completePending = false
            completion = downstream
            downstream = nil
        }
        delivering = false
        lock.unlock()
        completion?.receive(completion: .finished)
    }

    func request(_ demand: Subscribers.Demand) {
        guard demand > .none else { return }
        lock.withLock { self.demand += demand }
        drain()
    }

    func cancel() {
        lock.lock()
        let subscription = attachment
        attachment = nil
        source = nil
        downstream = nil
        queue.removeAll()
        lock.unlock()
        subscription?.cancel()
    }
}
