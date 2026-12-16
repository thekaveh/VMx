import Combine
//
// RelayCommand conformance tests.
//
// Claimed IDs: CMD-001..004, CMD-006, CMD-014..016, CMD-021, CMD-024, CMD-025, CMD-027, CMD-028, plus BLD-005 (additive triggers on
// the command builder). CMD-005 (parameterized RelayCommandOf) and CMD-007
// (truth-table fixture) are covered by RelayCommandOfTests /
// RelayCommandTruthTableTests (Phase 3 Inc 4).
//
import XCTest

@testable import VMx

final class RelayCommandTests: XCTestCase {

    func testPredicateDisposalInvalidatesAdmission() {
        var invoked = false
        var command: RelayCommand!
        command = RelayCommand.builder()
            .predicate {
                command.dispose()
                return true
            }
            .task { invoked = true }
            .build()

        XCTAssertFalse(command.canExecute())
        command.execute()
        XCTAssertFalse(invoked)
    }

    /// CMD-001 — execute invokes the configured task.
    func testCmd001ExecuteInvokesTask() {
        var calls = 0
        let cmd = RelayCommand.builder()
            .task { calls += 1 }
            .build()
        cmd.execute()
        XCTAssertEqual(calls, 1)
    }

    /// CMD-002 — `canExecute` with no predicate returns true.
    func testCmd002CanExecuteDefault() {
        let cmd = RelayCommand.builder().task {}.build()
        XCTAssertTrue(cmd.canExecute())
    }

    /// CMD-003 — `canExecute` returns the predicate result.
    func testCmd003CanExecutePredicate() {
        let cmd = RelayCommand.builder()
            .task {}
            .predicate { false }
            .build()
        XCTAssertFalse(cmd.canExecute())
    }

    /// CMD-024 — structural: the predicate is `() -> Bool`, so a Swift predicate cannot throw, and `canExecute()` is called without `try`.
    func testCmd024PredicateCannotThrow() {
        let predicate: () -> Bool = { false }
        let cmd = RelayCommand.builder()
            .task {}
            .predicate(predicate)
            .build()
        XCTAssertFalse(cmd.canExecute())
    }

    /// CMD-004 — Trigger emission fires `canExecuteChanged`.
    func testCmd004TriggerFiresCanExecuteChanged() {
        let trigger = PassthroughSubject<Void, Never>()
        let cmd = RelayCommand.builder()
            .triggers(trigger.eraseToAnyPublisher())
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { _ in fires += 1 }
        trigger.send(())
        XCTAssertEqual(fires, 1)
        cancel.cancel()
    }

    /// CMD-014 — imperative raise emits exactly once without evaluating delegates.
    func testCmd014ImperativeRaiseEmitsOnceWithoutEvaluatingDelegates() {
        var predicateCalls = 0
        var taskCalls = 0
        let cmd = RelayCommand.builder()
            .predicate {
                predicateCalls += 1
                return true
            }
            .task { taskCalls += 1 }
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }

        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 1)
        XCTAssertEqual(predicateCalls, 0)
        XCTAssertEqual(taskCalls, 0)
        cancel.cancel()
    }

    /// CMD-015 — repeated imperative raises and trigger emissions remain additive.
    func testCmd015RepeatedImperativeAndTriggerNotificationsAreAdditive() {
        let trigger = PassthroughSubject<Void, Never>()
        let cmd = RelayCommand.builder()
            .triggers(trigger.eraseToAnyPublisher())
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }

        cmd.raiseCanExecuteChanged()
        cmd.raiseCanExecuteChanged()
        trigger.send(())

        XCTAssertEqual(fires, 3)
        cancel.cancel()
    }

    /// CMD-021 — structural: `canExecuteChanged` has the failure type `Never`
    /// and a Combine sink cannot throw, so no handler can fail. With a trigger
    /// built through an operator, two handlers each see both trigger
    /// notifications, the imperative raise, and the final notification that
    /// disposal sends.
    func testCmd021CanExecuteChangedHandlersCannotFailAndAllReceive() {
        let source = PassthroughSubject<Int, Never>()
        let cmd = RelayCommand.builder()
            .triggers(source.map { _ in () }.eraseToAnyPublisher())
            .build()
        XCTAssertTrue(failureType(of: cmd.canExecuteChanged) == Never.self)
        var first = 0
        var second = 0
        let a = cmd.canExecuteChanged.sink { first += 1 }
        let b = cmd.canExecuteChanged.sink { second += 1 }

        source.send(1)
        source.send(2)
        XCTAssertEqual(first, 2)
        XCTAssertEqual(second, 2)

        cmd.raiseCanExecuteChanged()
        XCTAssertEqual(first, 3)
        XCTAssertEqual(second, 3)

        // Disposal sends one final notification before it finishes the channel.
        cmd.dispose()
        XCTAssertEqual(first, 4)
        XCTAssertEqual(second, 4)
        a.cancel()
        b.cancel()
        cmd.dispose()
    }

    private func failureType<P: Publisher>(of _: P) -> Any.Type { P.Failure.self }

    /// CMD-016 — imperative raise after disposal is a no-op.
    func testCmd016ImperativeRaiseAfterDisposalIsNoOp() {
        let cmd = RelayCommand.builder().build()
        // Disposal finishes the change subject, and a finished subject drops
        // later values. So the closed channel alone keeps a later raise from
        // reaching this subscriber, with or without the disposed check.
        // `testRaiseFromFinalDisposalNotificationPublishesNothingMore`
        // observes the check itself.
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }
        cmd.dispose()
        fires = 0

        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 0)
        cancel.cancel()
    }

    /// A raise from the final disposal notification publishes nothing more (#1341).
    /// `dispose()` sets the disposed flag, sends one final value, then finishes
    /// the subject. A raise from that value reaches the open subject, so only
    /// the disposed check drops it.
    func testRaiseFromFinalDisposalNotificationPublishesNothingMore() {
        let cmd = RelayCommand.builder().build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { _ in
            fires += 1
            if fires == 1 { cmd.raiseCanExecuteChanged() }
        }

        cmd.dispose()

        XCTAssertEqual(fires, 1)
        cancel.cancel()
    }

    /// CMD-006 — execute with null task is a no-op.
    func testCmd006ExecuteWithNullTaskIsNoOp() {
        let cmd = RelayCommand.builder().build()
        cmd.execute()  // must not crash
        XCTAssertTrue(cmd.canExecute())
    }

    /// Execute is gated on canExecute: skips the task when false
    /// (spec/04 §5; no dedicated catalog ID).
    func testExecuteSkippedWhenPredicateFalse() {
        var calls = 0
        let cmd = RelayCommand.builder()
            .task { calls += 1 }
            .predicate { false }
            .build()
        cmd.execute()
        XCTAssertEqual(calls, 0)
    }

    /// BLD-005 — additive setters: multiple `.triggers(...)` calls retain
    /// prior values in insertion order; a repeated non-additive `task`
    /// overwrites the earlier one.
    func testBld005MultipleTriggersAdditive() {
        let t1 = PassthroughSubject<Void, Never>()
        let t2 = PassthroughSubject<Void, Never>()
        let cmd = RelayCommand.builder()
            .triggers(t1.eraseToAnyPublisher())
            .triggers(t2.eraseToAnyPublisher())
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { _ in fires += 1 }
        t1.send(())
        t2.send(())
        XCTAssertEqual(fires, 2)
        cancel.cancel()

        // Insertion order: each trigger records when the command subscribes to
        // it. The command subscribes its triggers in init, in insertion order,
        // so the build-time subscription sequence is the insertion order. This
        // probes the subscription order directly; Combine's fan-out order to
        // several subscribers of one subject is unspecified, so a delivery-order
        // probe is not a valid check.
        let parent = PassthroughSubject<Void, Never>()
        var subscribed: [String] = []
        let o1 = parent.handleEvents(receiveSubscription: { _ in subscribed.append("o1") })
            .eraseToAnyPublisher()
        let o2 = parent.handleEvents(receiveSubscription: { _ in subscribed.append("o2") })
            .eraseToAnyPublisher()
        let orderCmd = RelayCommand.builder().triggers(o1).triggers(o2).build()
        XCTAssertEqual(
            subscribed, ["o1", "o2"], "o1 must be subscribed before o2 (insertion order)")
        withExtendedLifetime(orderCmd) {}

        // A non-additive setter overwrites: only the second task runs.
        var ranFirst = 0
        var ranSecond = 0
        let overwritten = RelayCommand.builder()
            .task { ranFirst += 1 }
            .task { ranSecond += 1 }
            .build()
        overwritten.execute()
        XCTAssertEqual(ranFirst, 0, "a repeated task() must overwrite, not accumulate")
        XCTAssertEqual(ranSecond, 1)
    }

    /// Dispose is idempotent (no dedicated catalog ID).
    func testDisposeIdempotent() {
        let cmd = RelayCommand.builder().task {}.build()
        cmd.dispose()
        cmd.dispose()  // must not crash
    }

    /// CMD-013 — disposed RelayCommand instances are inert.
    func testCmd013DisposedRelayCommandIsInert() {
        var calls = 0
        let cmd = RelayCommand.builder()
            .task { calls += 1 }
            .build()

        cmd.dispose()
        cmd.execute()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(calls, 0)
    }

    /// CMD-025 — disposing an idle relay command or parameterized relay command sends one
    /// `canExecuteChanged`, read as inert, and a repeated disposal sends nothing.
    func testCmd025DisposingAnIdleRelayCommandNotifiesOnceReadingInert() {
        let relay = RelayCommand.builder().build()
        let parameterized = RelayCommandOf<Int>.builder().build()
        var seen: [String] = []
        let cancelRelay = relay.canExecuteChanged.sink {
            seen.append("relay:\(relay.canExecute())")
        }
        let cancelOf = parameterized.canExecuteChanged.sink {
            seen.append("of:\(parameterized.canExecute(0))")
        }

        relay.dispose()
        relay.dispose()
        parameterized.dispose()
        parameterized.dispose()

        XCTAssertEqual(seen, ["relay:false", "of:false"])
        cancelRelay.cancel()
        cancelOf.cancel()
    }

    /// CMD-027 — a reason function gates `canExecute` and reports the reason. While it returns text,
    /// `canExecute` is false, `blockedReason` is that text, and `execute` runs no task. Once it returns
    /// nil and `raiseCanExecuteChanged()` runs, a subscriber is notified once and the command is enabled.
    func testCmd027BlockedReasonGatesCanExecuteAndReportsReason() {
        var reason: String? = "busy"
        var taskRuns = 0
        let cmd = RelayCommand.builder()
            .task { taskRuns += 1 }
            .blockedReason { reason }
            .build()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(cmd.blockedReason(), "busy")
        cmd.execute()
        XCTAssertEqual(taskRuns, 0, "a non-nil reason must stop execute")

        reason = nil
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }
        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 1)
        XCTAssertTrue(cmd.canExecute())
        XCTAssertNil(cmd.blockedReason())
        cmd.execute()
        XCTAssertEqual(taskRuns, 1)
        cancel.cancel()
    }

    /// CMD-027 — a command whose predicate returns false and whose reason function returns nil is
    /// blocked by the predicate alone: `canExecute` is false and `blockedReason` is nil.
    func testCmd027PredicateFalseWithNilReasonIsBlockedWithoutReason() {
        let cmd = RelayCommand.builder()
            .task {}
            .predicate { false }
            .blockedReason { nil }
            .build()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertNil(cmd.blockedReason())
    }

    /// The predicate runs first: when it returns false, the reason function is not evaluated for
    /// `canExecute`, but it still runs for `blockedReason` (spec/04 §5.1, rule 2; no dedicated ID).
    func testBlockedReasonIsNotEvaluatedForCanExecuteWhenPredicateFalse() {
        var reasonCalls = 0
        let cmd = RelayCommand.builder()
            .task {}
            .predicate { false }
            .blockedReason {
                reasonCalls += 1
                return "gated"
            }
            .build()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(reasonCalls, 0)
        XCTAssertEqual(cmd.blockedReason(), "gated")
        XCTAssertEqual(reasonCalls, 1)
    }

    /// CMD-028 — a disposed relay command reports no reason and does not call its reason function.
    func testCmd028DisposedRelayCommandReportsNoReasonAndDoesNotCallFunction() {
        var reasonCalls = 0
        let cmd = RelayCommand.builder()
            .task {}
            .blockedReason {
                reasonCalls += 1
                return "busy"
            }
            .build()

        cmd.dispose()

        XCTAssertNil(cmd.blockedReason())
        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(reasonCalls, 0)
    }

    /// Rule 4 (no dedicated ID): a Swift reason function is `() -> String?` and cannot throw, so a
    /// failing reason function is treated like a failing predicate (CMD-024) and nothing propagates.
    /// The reads below take no `try`.
    func testBlockedReasonFunctionCannotThrow() {
        let reason: () -> String? = { "busy" }
        let cmd = RelayCommand.builder()
            .task {}
            .blockedReason(reason)
            .build()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(cmd.blockedReason(), "busy")
    }
}
