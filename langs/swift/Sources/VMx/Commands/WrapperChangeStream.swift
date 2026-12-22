import Combine
//
// WrapperChangeStream — the `canExecuteChanged` stream a command wrapper owns.
//
// See spec/04-commands.md §8.4 and ADR-0134.
//
// `CompositeCommand`, `DecoratorCommand`, and `ConfirmationDecoratorCommand`
// hold their own subscriptions to the inner change streams and forward them
// through this stream. `close()` releases those subscriptions, notifies once,
// and completes the wrapper's stream, as a disposed `RelayCommand` does. The
// inner streams are never completed; they stay with the inner commands.
//
// Registered reactive state (phase 4, behind the internal switch,
// CommandTracking.swift): the stream keeps its wrapper's slot. Each send
// commits the wrapper's raise node first (R10.7, R15.1), and a decorator's
// tracked extra predicate raises through `raise()` (R10.8).
//
import Foundation

final class WrapperChangeStream: ReactiveTrackedCommand {
    private let subject = PassthroughSubject<Void, Never>()
    private let lock = NSLock()
    private var closed = false
    private var subscriptions: [AnyCancellable] = []
    /// Read and written under `ReactiveCommandSlots.shared` (R10).
    var _commandSlot: ReactiveCommandSlot

    /// `tracked` for a decorator with an extra predicate: the predicate runs
    /// in the stream's frame (R10.8).
    init(forwarding sources: [AnyPublisher<Void, Never>], tracked: Bool = false) {
        _commandSlot = tracked ? .tracked : .untracked
        var subscriptions: [AnyCancellable] = []
        for source in sources {
            // Capture the stream weakly: an inner command must not keep a
            // discarded wrapper's stream alive.
            subscriptions.append(source.sink { [weak self] _ in self?.raise() })
        }
        lock.lock()
        self.subscriptions = subscriptions
        lock.unlock()
    }

    var publisher: AnyPublisher<Void, Never> {
        subject.eraseToAnyPublisher()
    }

    var _commandLabel: String { "DecoratorCommand" }

    func _raiseTracked() {
        raise()
    }

    /// One notification: a forwarded inner raise, or a decorator's own raise
    /// merged with them (R10.8). Nothing after `close()`.
    func raise() {
        lock.lock()
        let isClosed = closed
        lock.unlock()
        guard !isClosed else { return }
        _publishRaise { subject.send(()) }
    }

    /// Releases the inner subscriptions, notifies once, and completes the
    /// stream. Idempotent. Callbacks run outside the lock.
    func close() {
        lock.lock()
        guard !closed else {
            lock.unlock()
            return
        }
        closed = true
        let released = subscriptions
        subscriptions = []
        lock.unlock()
        released.forEach { $0.cancel() }
        _releaseTracking { subject.send(()) }
        subject.send(completion: .finished)
    }
}
