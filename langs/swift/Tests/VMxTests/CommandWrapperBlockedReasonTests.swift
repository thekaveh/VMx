//
// CommandWrapperBlockedReasonTests — conformance tests CMDD-021 and CMDD-022.
//
// CompositeCommand, DecoratorCommand, and ConfirmationDecoratorCommand conform to
// ReasonedCommand (ADR-0331, spec/04-commands.md §8.1 to §8.3, ADR-0330). A decorator
// reports its inner command's reason, a composite reports one only while every child is
// blocked, and a disposed wrapper reports none.
//
import Combine
import XCTest

@testable import VMx

final class CommandWrapperBlockedReasonTests: XCTestCase {

    // MARK: - CMDD-021

    /// CMDD-021 — a decorator reports its inner command's blocked reason, and a disposed decorator
    /// reports nil without reading the inner command.
    func testCmdd021DecoratorReportsInnerBlockedReason() {
        var reads = 0
        let inner = RelayCommand.builder()
            .blockedReason {
                reads += 1
                return "locked"
            }
            .build()
        let decorator = DecoratorCommand(inner)

        XCTAssertFalse(decorator.canExecute())
        XCTAssertEqual(decorator.blockedReason(), "locked")

        decorator.dispose()
        let readsAtDispose = reads
        XCTAssertNil(decorator.blockedReason(), "a disposed decorator reports no reason")
        XCTAssertEqual(
            reads, readsAtDispose, "a disposed decorator does not read its inner command")
    }

    /// CMDD-021 — a confirmation decorator reports its inner command's blocked reason, and nil once disposed.
    func testCmdd021ConfirmationDecoratorReportsInnerBlockedReason() {
        let inner = RelayCommand.builder()
            .blockedReason { "locked" }
            .build()
        let confirmation = ConfirmationDecoratorCommand(inner, confirm: { true })

        XCTAssertFalse(confirmation.canExecute())
        XCTAssertEqual(confirmation.blockedReason(), "locked")

        confirmation.dispose()
        XCTAssertNil(
            confirmation.blockedReason(), "a disposed confirmation decorator reports no reason")
    }

    // MARK: - CMDD-022

    /// CMDD-022 — a composite reports a blocked reason only when every child is blocked: the first blocked
    /// child's reason in child order while all are blocked, nil once one child can execute, and nil when disposed.
    func testCmdd022CompositeReportsReasonOnlyWhenEveryChildIsBlocked() {
        var reasonB: String? = "b"
        let a = RelayCommand.builder().blockedReason { "a" }.build()
        let b = RelayCommand.builder().blockedReason { reasonB }.build()
        let composite = CompositeCommand(a, b)

        XCTAssertFalse(composite.canExecute())
        XCTAssertEqual(
            composite.blockedReason(), "a", "the first blocked child's reason, in child order")

        reasonB = nil
        var fires = 0
        let cancel = composite.canExecuteChanged.sink { fires += 1 }
        b.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 1, "the composite re-notifies when a child's reason changes")
        XCTAssertTrue(composite.canExecute())
        XCTAssertNil(
            composite.blockedReason(), "a composite with an executable child reports no reason")
        cancel.cancel()

        composite.dispose()
        XCTAssertNil(composite.blockedReason(), "a disposed composite reports no reason")
    }
}
