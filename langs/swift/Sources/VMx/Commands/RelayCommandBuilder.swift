import Combine
//
// RelayCommandBuilder — immutable fluent builder for `RelayCommand`.
//
// See spec/10-builders.md. Every setter copies the receiver into a new
// builder; the original is untouched (BLD-001).
//
import Foundation

public struct RelayCommandBuilder {
    private let taskClosure: (() -> Void)?
    private let predicateClosure: (() -> Bool)?
    private let triggers: [AnyPublisher<Void, Never>]
    private let blockedReasonClosure: (() -> String?)?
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
        task: (() -> Void)?,
        predicate: (() -> Bool)?,
        triggers: [AnyPublisher<Void, Never>],
        blockedReason: (() -> String?)?,
        untracked: Bool
    ) {
        self.taskClosure = task
        self.predicateClosure = predicate
        self.triggers = triggers
        self.blockedReasonClosure = blockedReason
        self.untracked = untracked
    }

    public func task(_ fn: @escaping () -> Void) -> RelayCommandBuilder {
        RelayCommandBuilder(
            task: fn,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    public func predicate(_ fn: @escaping () -> Bool) -> RelayCommandBuilder {
        RelayCommandBuilder(
            task: taskClosure,
            predicate: fn,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    /// Sets the reason function (spec/04 §5.1). While it returns text, `canExecute()` is false and
    /// `blockedReason()` reports the text. A nil result does not block.
    public func blockedReason(_ fn: @escaping () -> String?) -> RelayCommandBuilder {
        RelayCommandBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: fn,
            untracked: untracked
        )
    }

    /// The command's predicate runs untracked and keeps no dependency set:
    /// for the commands that a VMx library class builds for itself (R10.10).
    func untrackedPredicate() -> RelayCommandBuilder {
        RelayCommandBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            blockedReason: blockedReasonClosure,
            untracked: true
        )
    }

    /// Additive: every call appends a new trigger to the set. Mirrors
    /// the TS / Python behavior.
    public func triggers(_ publisher: AnyPublisher<Void, Never>) -> RelayCommandBuilder {
        RelayCommandBuilder(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers + [publisher],
            blockedReason: blockedReasonClosure,
            untracked: untracked
        )
    }

    public func build() -> RelayCommand {
        RelayCommand(
            task: taskClosure,
            predicate: predicateClosure,
            triggers: triggers,
            concurrentDelivery: false,
            blockedReason: blockedReasonClosure,
            untrackedPredicate: untracked
        )
    }
}
