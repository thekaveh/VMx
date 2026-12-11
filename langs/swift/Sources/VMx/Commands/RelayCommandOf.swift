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
//
import Foundation
import Combine

public final class RelayCommandOf<T> {
    private let core: RelayCore<T>

    public init(
        task: ((T) -> Void)?,
        predicate: ((T) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>]
    ) {
        core = RelayCore(
            task: task,
            predicate: predicate,
            triggers: triggers,
            concurrentDelivery: false
        )
    }

    /// Builder entry: the public initializer's command, with a reason function (spec/04 §5.1).
    init(
        task: ((T) -> Void)?,
        predicate: ((T) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        blockedReason: ((T) -> String?)?
    ) {
        core = RelayCore(
            task: task,
            predicate: predicate,
            triggers: triggers,
            concurrentDelivery: false,
            blockedReason: blockedReason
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
        core.execute(parameter)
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
        core.dispose()
    }

    /// Entrypoint for the immutable builder.
    public static func builder() -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder()
    }
}
