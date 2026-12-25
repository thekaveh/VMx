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
// Registered reactive state (phase 4, behind the internal switch, CommandTracking.swift): the
// predicate and the reason function run in the command's frame (R10.2), `canExecute()` and
// `blockedReason()` inside a frame record the raise node (R10.7), and every send on
// `canExecuteChanged` commits that node first (R15.1). The core keeps the command's slot.
//
import Combine
import Foundation

final class RelayCore<Parameter>: ReactiveTrackedCommand {
    private let task: ((Parameter) -> Void)?
    private let predicate: ((Parameter) -> Bool)?
    private let blockedReasonFn: ((Parameter) -> String?)?
    private let sendCanExecuteChanged: () -> Void
    private let finishCanExecuteChanged: () -> Void
    let canExecuteChanged: AnyPublisher<Void, Never>
    private let disposal = DisposalFlag()
    private var cancellables: Set<AnyCancellable> = []
    /// Read and written under `ReactiveCommandSlots.shared` (R10).
    var _commandSlot: ReactiveCommandSlot

    /// With `concurrentDelivery`, `canExecuteChanged` goes through a
    /// `VMxConcurrentSubject`, which holds no lock while a sink runs, so a
    /// sink on one thread never blocks a send on another (ADR-0174 §2.3).
    /// Otherwise a Combine `PassthroughSubject` delivers it. `slot` is
    /// `.untracked` for a library command (R10.10) and `.union` for
    /// `RelayCommandOf` (R10.2).
    init(
        task: ((Parameter) -> Void)?,
        predicate: ((Parameter) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        concurrentDelivery: Bool,
        blockedReason: ((Parameter) -> String?)? = nil,
        slot: ReactiveCommandSlot = .tracked
    ) {
        self.task = task
        self.predicate = predicate
        self.blockedReasonFn = blockedReason
        self._commandSlot = slot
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

        // With the switch off a trigger sends as before. A command made with
        // it on commits its raise node first (R15.1); only then does the sink
        // hold the core weakly, because a weak reference allocates.
        let send = sendCanExecuteChanged
        let tracked = !triggers.isEmpty && Reactive.trackedPredicates
        for trigger in triggers {
            let sink =
                tracked
                ? trigger.sink { [weak self] _ in self?._publishRaise(send) }
                : trigger.sink { _ in send() }
            sink.store(in: &cancellables)
        }
    }

    /// Re-reads disposal, so a `dispose()` on another thread is seen.
    var isDisposed: Bool {
        disposal.isDisposed
    }

    var _commandLabel: String {
        Parameter.self == Void.self ? "RelayCommand" : "RelayCommandOf<\(Parameter.self)>"
    }

    func _raiseTracked() {
        raise()
    }

    func canExecute(_ parameter: Parameter) -> Bool {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { _recordRaise() } }
        guard !isDisposed else { return false }
        guard predicate != nil || blockedReasonFn != nil else { return true }
        // Swift closures can't "throw and be treated as false" without an
        // explicit `throws` signature; this matches the other flavors'
        // behavior at the level of "predicate returned false".
        // The predicate runs first. The reason function runs only when the predicate allows, and
        // a non-nil reason blocks (spec/04 §5.1, rule 2). Both run in one frame, so the reason's
        // reads join the dependency set (R10.2).
        let allowed = _predicate(tracked: tracked) {
            (predicate?(parameter) ?? true) && blockedReasonFn?(parameter) == nil
        }
        return allowed && !isDisposed
    }

    /// The reason the command is blocked, or nil (spec/04 §5.1, rules 3 and 5). It is nil
    /// while disposed, and the function is not called then. A dispose during the call wins.
    func blockedReason(_ parameter: Parameter) -> String? {
        let tracked = Reactive.trackedPredicates
        defer { if tracked { _recordRaise() } }
        guard !isDisposed, let blockedReasonFn else { return nil }
        let reason = blockedReasonFn(parameter)
        return isDisposed ? nil : reason
    }

    func execute(_ parameter: Parameter) {
        guard canExecute(parameter) else { return }
        task?(parameter)
    }

    /// Emits one re-evaluation notification without invoking user closures.
    /// Calls after disposal are no-ops.
    func raise() {
        guard !isDisposed else { return }
        _publishRaise(sendCanExecuteChanged)
    }

    /// Idempotent. Returns `true` only for the call that disposed the core, so
    /// a caller can finish its own state exactly once. The terminal notification
    /// comes before completion, so a bound control re-evaluates and disables
    /// itself, as the other flavors' relay commands do.
    @discardableResult
    func dispose() -> Bool {
        guard disposal.markDisposed() else { return false }
        _releaseTracking(sendingFinal: sendCanExecuteChanged)
        cancellables.removeAll()
        finishCanExecuteChanged()
        return true
    }
}
