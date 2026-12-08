//
// RelayCore — the state that `RelayCommand` and `RelayCommandOf<T>` share (#1932).
//
// It owns the task and predicate, the `canExecuteChanged` stream, the trigger
// subscriptions, and the disposal flag. Each public command wraps one core and
// keeps its own public names and initializers. Behaviour, per spec/04-commands.md
// §4.3 and §5 and ADR-0068 (a disposed relay command is inert):
// - the predicate is re-read after it runs, so a dispose during it wins;
// - `dispose()` is idempotent and notifies once, then completes the stream.
//
import Foundation
import Combine

final class RelayCore<Parameter> {
    private let task: ((Parameter) -> Void)?
    private let predicate: ((Parameter) -> Bool)?
    private let sendCanExecuteChanged: () -> Void
    private let finishCanExecuteChanged: () -> Void
    let canExecuteChanged: AnyPublisher<Void, Never>
    private let disposal = DisposalFlag()
    private var cancellables: Set<AnyCancellable> = []

    /// With `concurrentDelivery`, `canExecuteChanged` goes through a
    /// `VMxConcurrentSubject`, which holds no lock while a sink runs, so a
    /// sink on one thread never blocks a send on another (ADR-0174 §2.3).
    /// Otherwise a Combine `PassthroughSubject` delivers it.
    init(
        task: ((Parameter) -> Void)?,
        predicate: ((Parameter) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        concurrentDelivery: Bool
    ) {
        self.task = task
        self.predicate = predicate
        if concurrentDelivery {
            let subject = VMxConcurrentSubject<Void, Never>()
            sendCanExecuteChanged = { subject.send(()) }
            finishCanExecuteChanged = { subject.send(completion: .finished) }
            canExecuteChanged = subject.eraseToAnyPublisher()
        } else {
            let subject = PassthroughSubject<Void, Never>()
            sendCanExecuteChanged = { subject.send(()) }
            finishCanExecuteChanged = { subject.send(completion: .finished) }
            canExecuteChanged = subject.eraseToAnyPublisher()
        }

        let send = sendCanExecuteChanged
        for trigger in triggers {
            trigger
                .sink { _ in send() }
                .store(in: &cancellables)
        }
    }

    /// Re-reads disposal, so a `dispose()` on another thread is seen.
    var isDisposed: Bool {
        disposal.isDisposed
    }

    func canExecute(_ parameter: Parameter) -> Bool {
        guard !isDisposed else { return false }
        guard let predicate else { return true }
        // Swift closures can't "throw and be treated as false" without an
        // explicit `throws` signature; this matches the other flavors'
        // behavior at the level of "predicate returned false".
        return predicate(parameter) && !isDisposed
    }

    func execute(_ parameter: Parameter) {
        guard canExecute(parameter) else { return }
        task?(parameter)
    }

    /// Emits one re-evaluation notification without invoking user closures.
    /// Calls after disposal are no-ops.
    func raise() {
        guard !isDisposed else { return }
        sendCanExecuteChanged()
    }

    /// Idempotent. Returns `true` only for the call that disposed the core, so
    /// a caller can finish its own state exactly once. The terminal notification
    /// comes before completion, so a bound control re-evaluates and disables
    /// itself, as the other flavors' relay commands do.
    @discardableResult
    func dispose() -> Bool {
        guard disposal.markDisposed() else { return false }
        sendCanExecuteChanged()
        cancellables.removeAll()
        finishCanExecuteChanged()
        return true
    }
}
