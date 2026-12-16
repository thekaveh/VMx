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

/// One subscription to `observeProperty`. It owns the subscription's baseline, the
/// values it has not delivered yet, and its demand. It never calls the downstream
/// subscriber while it holds `lock`.
private final class PropertyValueEndpoint<Source: ComponentVMBase, Value>: Subscription {
    // Recursive: the baseline read runs under it, and a notification that the read
    // itself causes on this thread must not deadlock.
    private let lock = NSRecursiveLock()
    private var source: Source?
    private let propertyName: String
    private let keyPath: KeyPath<Source, Value>
    private let isEqual: (Value, Value) -> Bool
    private var downstream: AnySubscriber<Value, Never>?
    private var attachment: AnyCancellable?
    private var baseline: Value?
    private var queue: [Value] = []
    private var demand: Subscribers.Demand = .none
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
    /// queues that value as the baseline. Called once, before the subscribe call returns.
    func attach() {
        lock.lock()
        guard let attachedSource = source else {
            lock.unlock()
            return
        }
        lock.unlock()

        // Not under `lock`: the subject may complete synchronously inside `sink`.
        let subscription = attachedSource.propertyChanged.sink(
            receiveCompletion: { [weak self] _ in self?.finish() },
            receiveValue: { [weak self] name in self?.propertyDidChange(name) }
        )

        lock.lock()
        guard let target = source else {
            // Finished or cancelled during `sink`: the subscription is not needed.
            lock.unlock()
            subscription.cancel()
            return
        }
        attachment = subscription
        // A subscription after disposal receives no value and completes at once.
        if target.status == .disposed {
            lock.unlock()
            finish()
            return
        }
        // Read under `lock` so a notification from another thread waits for the baseline.
        let initial = target[keyPath: keyPath]
        baseline = initial
        queue.append(initial)
        lock.unlock()
        drain()
    }

    /// Handles one VM-local notification. A notification of another name returns
    /// before the property is read.
    private func propertyDidChange(_ name: String) {
        guard name == propertyName else { return }
        lock.lock()
        let target = source
        lock.unlock()
        guard let target else { return }

        let next = target[keyPath: keyPath]

        lock.lock()
        guard source != nil, let previous = baseline, !isEqual(previous, next) else {
            lock.unlock()
            return
        }
        baseline = next
        queue.append(next)
        lock.unlock()
        drain()
    }

    /// Ends the stream after the queued values. Called when the VM-local surface
    /// completes or when the source is disposed.
    private func finish() {
        lock.lock()
        guard source != nil else {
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

    /// Delivers queued values while the subscriber has demand, then the completion
    /// once the queue is empty. One caller delivers at a time; a value queued during
    /// delivery is sent by that same loop.
    private func drain() {
        lock.lock()
        guard !delivering else {
            lock.unlock()
            return
        }
        delivering = true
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
        lock.lock()
        self.demand += demand
        lock.unlock()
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
