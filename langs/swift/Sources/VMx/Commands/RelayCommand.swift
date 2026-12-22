import Combine
//
// RelayCommand — concrete `Command` backed by a predicate + task closure.
//
// See spec/04-commands.md.
//
// Behavior contract (mirrors the other flavors):
// - Predicate nil → `canExecute()` returns true unconditionally.
// - A reason function (builder `blockedReason(_:)`, spec/04 §5.1) makes `canExecute()` false while
//   it returns text, and `blockedReason()` reports that text (`ReasonedCommand`).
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
// The state and its disposal rules live in `RelayCore`, which `RelayCommandOf` shares.
// - Registered reactive state (phase 4, behind the internal switch): the predicate is tracked
//   (R10.2, `RelayCore`). `execute()` and `dispose()` are library operations: inside an evaluation
//   frame they trap, and they run untracked (R5.7).
//
import Foundation

public final class RelayCommand: Command, ReasonedCommand {
    let core: RelayCore<Void>
    private let errorsSubject = PassthroughSubject<Error, Never>()

    public convenience init(
        task: (() -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>]
    ) {
        self.init(task: task, predicate: predicate, triggers: triggers, concurrentDelivery: false)
    }

    /// With `concurrentDelivery`, `canExecuteChanged` goes through a
    /// `VMxConcurrentSubject` (see `RelayCore`). `FormVM` uses it for its
    /// approve and deny commands (ADR-0174 §2.3). With `untrackedPredicate`
    /// the predicate runs untracked and keeps no dependency set: the library
    /// commands of R10.10.
    init(
        task: (() -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        concurrentDelivery: Bool,
        blockedReason: (() -> String?)? = nil,
        untrackedPredicate: Bool = false
    ) {
        let coreTask: ((()) -> Void)?
        if let body = task {
            coreTask = { (_: ()) in body() }
        } else {
            coreTask = nil
        }
        let corePredicate: ((()) -> Bool)?
        if let check = predicate {
            corePredicate = { (_: ()) in check() }
        } else {
            corePredicate = nil
        }
        let coreReason: ((()) -> String?)?
        if let reason = blockedReason {
            coreReason = { (_: ()) in reason() }
        } else {
            coreReason = nil
        }
        core = RelayCore(
            task: coreTask,
            predicate: corePredicate,
            triggers: triggers,
            concurrentDelivery: concurrentDelivery,
            blockedReason: coreReason,
            slot: untrackedPredicate ? .untracked : .tracked
        )
    }

    public func canExecute() -> Bool {
        core.canExecute(())
    }

    /// Application text that explains why `canExecute()` is false, or nil (spec/04 §5.1).
    /// Nil when no reason function was set. Re-read on each call.
    public func blockedReason() -> String? {
        core.blockedReason(())
    }

    public func execute() {
        ReactiveLibrary.trapping("execute()", .call) { core.execute(()) }
    }

    public var canExecuteChanged: AnyPublisher<Void, Never> {
        core.canExecuteChanged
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
        core.raise()
    }

    /// Idempotent. Subsequent calls are a no-op.
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .call) { disposeNow() }
    }

    /// The disposal, which a library getter calls on a command that it built after its owner's
    /// disposal: the getter may run inside a computed, and the new command has no listener.
    func disposeNow() {
        guard core.dispose() else { return }
        errorsSubject.send(completion: .finished)
    }

    /// The number of nodes in the dependency set (R10.2), for tests.
    var dependencyCount: Int { core._dependencyCount }

    /// False for a library command (R10.10), for tests.
    var tracksPredicate: Bool { core._tracksPredicate }

    /// Entrypoint for the immutable builder.
    public static func builder() -> RelayCommandBuilder {
        RelayCommandBuilder()
    }
}
