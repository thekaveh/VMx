import Combine
//
// RelayCommandOfBuilder<T> — immutable fluent builder for `RelayCommandOf<T>`.
//
// See spec/10-builders.md. Every setter copies the receiver into a new
// builder; the original is untouched (BLD-001).
//
import Foundation

public struct RelayCommandOfBuilder<T> {
    private let taskClosure: ((T) -> Void)?
    private let predicateClosure: ((T) -> Bool)?
    private let triggers: [AnyPublisher<Void, Never>]
    private let blockedReasonClosure: ((T) -> String?)?
    /// A library command's predicate runs untracked (R10.10).
    private let untracked: Bool

    public init() {
        self.taskClosure = nil
        self.predicateClosure = nil
        self.triggers = []
        self.blockedReasonClosure = nil
        self.untracked = false
    }

    private init(
        task: ((T) -> Void)?,
        predicate: ((T) -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        blockedReason: ((T) -> String?)?,
        untracked: Bool
    ) {
        self.taskClosure = task
        self.predicateClosure = predicate
        self.triggers = triggers
        self.blockedReasonClosure = blockedReason
        self.untracked = untracked
    }

    public func task(_ fn: @escaping (T) -> Void) -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder(
            task: fn,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    public func predicate(_ fn: @escaping (T) -> Bool) -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder(
            task: taskClosure,
            predicate: fn,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    /// Sets the reason function (spec/04 §5.1). It receives the same parameter as the predicate.
    /// While it returns text, `canExecute(_:)` is false and `blockedReason(_:)` reports the text.
    public func blockedReason(_ fn: @escaping (T) -> String?) -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: fn,
            untracked: untracked
        )
    }

    /// The command's predicate runs untracked and keeps no dependency set:
    /// for the commands that a VMx library class builds for itself (R10.10).
    func untrackedPredicate() -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: true
        )
    }

    /// Additive: every call appends a new trigger to the set. Mirrors
    /// the TS / Python behavior.
    public func triggers(_ publisher: AnyPublisher<Void, Never>) -> RelayCommandOfBuilder<T> {
        RelayCommandOfBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers + [publisher],
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    public func build() -> RelayCommandOf<T> {
        RelayCommandOf(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untrackedPredicate: untracked
        )
    }
}
