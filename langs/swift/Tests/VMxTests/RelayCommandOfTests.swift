import Combine
//
// RelayCommandOf<T> conformance tests.
//
// Claimed IDs: CMD-005, CMD-016, CMD-017, CMD-027, CMD-028.
//
import XCTest

@testable import VMx

final class RelayCommandOfTests: XCTestCase {

    func testPredicateDisposalInvalidatesAdmission() {
        var invoked = false
        var command: RelayCommandOf<Int>!
        command = RelayCommandOf<Int>.builder()
            .predicate { _ in
                command.dispose()
                return true
            }
            .task { _ in invoked = true }
            .build()

        XCTAssertFalse(command.canExecute(1))
        command.execute(1)
        XCTAssertFalse(invoked)
    }

    /// CMD-005 — Parameterized variant passes parameter to the task; predicate gates on parameter.
    func testCmd005ParameterizedVariantPassesParameter() {
        var recorder: [Int] = []
        let cmd = RelayCommandOf<Int>.builder()
            .task { p in recorder.append(p) }
            .build()

        cmd.execute(42)

        XCTAssertEqual(recorder, [42])
    }

    /// CMD-017 — parameterized imperative raise emits exactly once.
    func testCmd017ParameterizedImperativeRaiseEmitsOnce() {
        let cmd = RelayCommandOf<Int>.builder().build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }

        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 1)
        cancel.cancel()
    }

    /// CMD-016 — parameterized imperative raise after disposal is a no-op.
    func testCmd016ParameterizedImperativeRaiseAfterDisposalIsNoOp() {
        let cmd = RelayCommandOf<Int>.builder().build()
        // Disposal finishes the change subject, and a finished subject drops
        // later values. So the closed channel alone keeps a later raise from
        // reaching this subscriber, with or without the disposed check.
        // `testParameterizedRaiseFromFinalDisposalNotificationPublishesNothingMore`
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
    func testParameterizedRaiseFromFinalDisposalNotificationPublishesNothingMore() {
        let cmd = RelayCommandOf<Int>.builder().build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { _ in
            fires += 1
            if fires == 1 { cmd.raiseCanExecuteChanged() }
        }

        cmd.dispose()

        XCTAssertEqual(fires, 1)
        cancel.cancel()
    }

    /// CMD-005 (predicate sub-case) — predicate receives the parameter and gates execution.
    func testCmd005PredicateGatesOnParameter() {
        var recorder: [Int] = []
        let cmd = RelayCommandOf<Int>.builder()
            .task { p in recorder.append(p) }
            .predicate { p in p > 0 }
            .build()

        cmd.execute(-1)  // blocked by predicate
        cmd.execute(10)  // allowed

        XCTAssertEqual(recorder, [10])
    }

    /// CMD-013 — disposed RelayCommandOf instances are inert.
    func testCmd013DisposedRelayCommandOfIsInert() {
        var recorder: [Int] = []
        let cmd = RelayCommandOf<Int>.builder()
            .task { p in recorder.append(p) }
            .build()

        cmd.dispose()
        cmd.execute(42)

        XCTAssertFalse(cmd.canExecute(42))
        XCTAssertEqual(recorder, [])
    }

    /// Disposing emits one terminal `canExecuteChanged` value before completion —
    /// parity with `RelayCommand` + the C#/Python/TypeScript relay commands (7 of 8
    /// sync relay dispose paths emit this; this variant was the lone omission).
    func testDisposeEmitsTerminalCanExecuteChanged() {
        let cmd = RelayCommandOf<Int>.builder()
            .task { _ in }
            .build()

        var emissions = 0
        let c = cmd.canExecuteChanged.sink { emissions += 1 }

        cmd.dispose()

        XCTAssertEqual(emissions, 1, "dispose must emit one terminal canExecuteChanged")
        c.cancel()
    }

    /// CMD-027 — the parameterized form gives the reason function the same parameter as the predicate.
    /// A non-nil reason for that parameter gates `canExecute` and is reported by `blockedReason`.
    func testCmd027BlockedReasonReceivesThePredicateParameter() {
        var predicateSeen: [Int] = []
        var reasonSeen: [Int] = []
        let cmd = RelayCommandOf<Int>.builder()
            .task { _ in }
            .predicate { value in
                predicateSeen.append(value)
                return value > 0
            }
            .blockedReason { value in
                reasonSeen.append(value)
                return value > 5 ? "too big" : nil
            }
            .build()

        XCTAssertFalse(cmd.canExecute(7))
        XCTAssertEqual(cmd.blockedReason(7), "too big")
        XCTAssertTrue(cmd.canExecute(3))
        XCTAssertNil(cmd.blockedReason(3))
        XCTAssertEqual(predicateSeen, [7, 3], "the predicate sees each canExecute parameter")
        XCTAssertEqual(
            reasonSeen, [7, 7, 3, 3], "the reason sees each parameter it is asked about")
    }

    /// CMD-028 — a disposed parameterized command reports no reason, and its reason function is not called.
    func testCmd028DisposedParameterizedCommandReportsNoReasonAndDoesNotCallFunction() {
        var reasonCalls = 0
        let cmd = RelayCommandOf<Int>.builder()
            .task { _ in }
            .blockedReason { _ in
                reasonCalls += 1
                return "busy"
            }
            .build()

        cmd.dispose()

        XCTAssertNil(cmd.blockedReason(1))
        XCTAssertFalse(cmd.canExecute(1))
        XCTAssertEqual(reasonCalls, 0)
    }
}
