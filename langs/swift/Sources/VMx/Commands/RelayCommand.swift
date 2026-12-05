//
// RelayCommand — concrete `Command` backed by a predicate + task closure.
//
// See spec/04-commands.md.
//
// Behavior contract (mirrors the other flavors):
// - Predicate nil → `canExecute()` returns true unconditionally.
// - Task nil → `execute()` is a no-op (no error raised).
// - `execute()` is gated on `canExecute()`: if false, returns immediately.
// - The task and predicate closures are non-throwing (`() -> Void`, `() -> Bool`).
//   Host code handles its own errors (spec/04-commands.md §2, §3).
// - `errors` carries only the failures that the built-in `ReconstructCommand`
//   reports, one per failed execution (spec/05-component-vm.md §5, ADR-0263).
//   No other relay command sends on it, and `execute()` still returns no error.
// - Trigger emissions fire `canExecuteChanged`.
// - `raiseCanExecuteChanged()` emits one imperative re-evaluation notification.
// - Disposed commands are inert: `canExecute()` returns false and `execute()` is a no-op.
// - Builder is immutable: every setter returns a new builder instance.
// - Triggers are additive across `.triggers(...)` calls.
//
import Foundation
import Combine

public final class RelayCommand: Command {
    private let task: (() -> Void)?
    private let predicate: (() -> Bool)?
    private let sendCanExecuteChanged: () -> Void
    private let finishCanExecuteChanged: () -> Void
    private let canExecuteChangedPublisher: AnyPublisher<Void, Never>
    private let errorsSubject = PassthroughSubject<Error, Never>()
    private var cancellables: Set<AnyCancellable> = []
    private let disposalLock = NSLock()
    private var disposed = false

    /// Re-reads disposal under the lock, so a `dispose()` on another thread is seen.
    private var isDisposed: Bool {
        disposalLock.lock()
        defer { disposalLock.unlock() }
        return disposed
    }

    public convenience init(
        task: (() -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>]
    ) {
        self.init(task: task, predicate: predicate, triggers: triggers, concurrentDelivery: false)
    }

    /// With `concurrentDelivery`, `canExecuteChanged` goes through a
    /// `VMxConcurrentSubject`, which holds no lock while a sink runs, so a
    /// sink on one thread never blocks a send on another. `FormVM` uses it
    /// for its approve and deny commands (ADR-0174 §2.3). Otherwise a Combine
    /// `PassthroughSubject` delivers it.
    init(
        task: (() -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        concurrentDelivery: Bool
    ) {
        self.task = task
        self.predicate = predicate
        if concurrentDelivery {
            let subject = VMxConcurrentSubject<Void, Never>()
            sendCanExecuteChanged = { subject.send(()) }
            finishCanExecuteChanged = { subject.send(completion: .finished) }
            canExecuteChangedPublisher = subject.eraseToAnyPublisher()
        } else {
            let subject = PassthroughSubject<Void, Never>()
            sendCanExecuteChanged = { subject.send(()) }
            finishCanExecuteChanged = { subject.send(completion: .finished) }
            canExecuteChangedPublisher = subject.eraseToAnyPublisher()
        }

        let send = sendCanExecuteChanged
        for trigger in triggers {
            trigger
                .sink { _ in send() }
                .store(in: &cancellables)
        }
    }

    public func canExecute() -> Bool {
        guard !isDisposed else { return false }
        guard let predicate else { return true }
        // Swift closures can't "throw and be treated as false" without an
        // explicit `throws` signature; this matches the other flavors'
        // behavior at the level of "predicate returned false".
        return predicate() && !isDisposed
    }

    public func execute() {
        guard canExecute() else { return }
        task?()
    }

    public var canExecuteChanged: AnyPublisher<Void, Never> {
        canExecuteChangedPublisher
    }

    /// Failures of this command's execution that the command reports, one per failed `execute()`.
    /// Only the built-in `ReconstructCommand` reports here (spec/05-component-vm.md §5, ADR-0263).
    /// A subscriber gets no earlier failures, and the publisher completes when the command is disposed.
    public var errors: AnyPublisher<Error, Never> {
        errorsSubject.eraseToAnyPublisher()
    }

    /// Reports one failed execution of this command on `errors`. The built-in reconstruct command calls it
    /// from its task. After disposal, Combine ignores the value.
    func reportFailure(_ error: Error) {
        errorsSubject.send(error)
    }

    /// Emits one re-evaluation notification without invoking user closures.
    /// Repeated calls are additive; calls after disposal are no-ops.
    public func raiseCanExecuteChanged() {
        guard !isDisposed else { return }
        sendCanExecuteChanged()
    }

    /// Idempotent. Subsequent calls are a no-op.
    public func dispose() {
        disposalLock.lock()
        let wasDisposed = disposed
        disposed = true
        disposalLock.unlock()
        guard !wasDisposed else { return }
        sendCanExecuteChanged()
        cancellables.removeAll()
        finishCanExecuteChanged()
        errorsSubject.send(completion: .finished)
    }

    /// Entrypoint for the immutable builder.
    public static func builder() -> RelayCommandBuilder {
        RelayCommandBuilder()
    }
}
