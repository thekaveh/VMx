//
// RelayCommandOf<T> — parameterized concrete command backed by a predicate + task closure.
//
// See spec/04-commands.md.
//
// Behavior contract (mirrors the other flavors and RelayCommand):
// - Predicate nil → `canExecute(_:)` returns true unconditionally.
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

    public func canExecute(_ parameter: T) -> Bool {
        core.canExecute(parameter)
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
