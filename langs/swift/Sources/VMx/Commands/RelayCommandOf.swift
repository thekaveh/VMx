import Combine
//
// RelayCommandOf<T> — parameterized concrete command backed by a predicate + task closure.
//
// See spec/04-commands.md.
//
// Behavior contract (mirrors the other flavors and RelayCommand):
// - Predicate nil → `canExecute(_:)` returns true unconditionally.
// - A reason function (builder `blockedReason(_:)`, spec/04 §5.1) makes `canExecute(_:)` false while
//   it returns text, and `blockedReason(_:)` reports that text.
// - Task nil → `execute(_:)` is a no-op (no error raised).
// - `execute(_:)` is gated on `canExecute(_:)`: if false, returns immediately.
// - Trigger emissions fire `canExecuteChanged`.
// - `raiseCanExecuteChanged()` emits one imperative re-evaluation notification.
// - Disposed commands are inert: `canExecute(_:)` returns false and `execute(_:)` is a no-op.
// - Builder is immutable: every setter returns a new builder instance.
// - Triggers are additive across `.triggers(...)` calls.
//
// The state and its disposal rules live in `RelayCore`, which `RelayCommand` shares.
// - Registered reactive state (phase 4, behind the internal switch): the predicate is tracked, and
//   the dependency set is the union of the reads of every evaluation since the last raise (R10.2).
//   `execute(_:)` and `dispose()` trap inside an evaluation frame and run untracked (R5.7).
//
import Foundation

public final class RelayCommandOf<T> {
    let core: RelayCore<T>

    public init(
        task: ((T) -> Void)?,
        predicate: ((T) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>]
    ) {
        core = RelayCore(
            task: task,
            predicate: predicate,
            triggers: triggers,
            concurrentDelivery: false,
            slot: .union
        )
    }

    /// Builder entry: the public initializer's command, with a reason function (spec/04 §5.1).
    /// With `untrackedPredicate` the predicate runs untracked and keeps no dependency set: the
    /// library commands of R10.10.
    init(
        task: ((T) -> Void)?,
        predicate: ((T) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        blockedReason: ((T) -> String?)?,
        untrackedPredicate: Bool = false
    ) {
        core = RelayCore(
            task: task,
            predicate: predicate,
            triggers: triggers,
            concurrentDelivery: false,
            blockedReason: blockedReason,
            slot: untrackedPredicate ? .untracked : .union
        )
    }

    public func canExecute(_ parameter: T) -> Bool {
        core.canExecute(parameter)
    }

    /// Application text that explains why `canExecute(_:)` is false for `parameter`, or nil
    /// (spec/04 §5.1). The reason function receives the same parameter as the predicate.
    public func blockedReason(_ parameter: T) -> String? {
        core.blockedReason(parameter)
    }

    public func execute(_ parameter: T) {
        ReactiveLibrary.trapping("execute()", .call) { core.execute(parameter) }
    }

    public var canExecuteChanged: AnyPublisher<Void, Never> {
        core.canExecuteChanged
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
        _ = core.dispose()
    }

    /// The number of nodes in the dependency set (R10.2), for tests.
    var dependencyCount: Int { core._dependencyCount }

    /// False for a library command (R10.10), for tests.
    var tracksPredicate: Bool { core._tracksPredicate }

    /// Entrypoint for the immutable builder.
    public static func builder() -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder()
    }
}
