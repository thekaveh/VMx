//
// Error `localizedDescription` tests (#1596).
//
// Foundation fills `localizedDescription` from `LocalizedError.errorDescription`
// only. Each public Swift error type conforms to `LocalizedError`: a type that
// has a `description` returns it (#1596), and the others return a message per
// case (#2327).
//
// The BLD-002 test checks the message clause: the standard message names the
// missing builder field.
//
import XCTest

@testable import VMx

final class ErrorLocalizedDescriptionTests: XCTestCase {

    /// BLD-002 — the missing-field error's `localizedDescription` names the
    /// missing field. `description` and `missingField` keep their values.
    func testBld002LocalizedDescriptionNamesMissingField() {
        XCTAssertThrowsError(
            try ComponentVMBuilder()
                .withNullServices()
                .build()
        ) { err in
            guard let e = err as? BuilderValidationError else {
                XCTFail("expected BuilderValidationError, got \(err)")
                return
            }
            XCTAssertEqual(e.missingField, "name")
            XCTAssertEqual(
                e.description,
                "Required field 'name' was not set on the builder."
            )
            XCTAssertEqual(err.localizedDescription, e.description)
            XCTAssertTrue(
                err.localizedDescription.contains("'name'"),
                "localizedDescription was: \(err.localizedDescription)"
            )
        }
    }

    func testStatusTransitionErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            StatusTransitionError(currentStatus: .destructed, attemptedOperation: "construct")
        )
    }

    func testCompositeMembershipErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            CompositeMembershipError(memberName: "a", compositeName: "c")
        )
    }

    func testContainerRollbackErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            ContainerRollbackError(
                originalError: BuilderValidationError(missingField: "x"),
                compensationError: BuilderValidationError(missingField: "y")
            )
        )
    }

    /// #2306 — a token-pager rollback is not always a container change, so the
    /// description names the lifecycle operation instead.
    func testContainerRollbackErrorDescriptionNamesTheLifecycleOperation() {
        let error = ContainerRollbackError(
            originalError: BuilderValidationError(missingField: "x"),
            compensationError: BuilderValidationError(missingField: "y")
        )
        XCTAssertTrue(
            error.description.hasPrefix("lifecycle operation failed: "),
            "description was: \(error.description)"
        )
        XCTAssertFalse(
            error.description.contains("container"),
            "description was: \(error.description)"
        )
    }

    func testChildTransitionErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            ChildTransitionError(childName: "child", reason: "did not reach Constructed")
        )
    }

    func testMessageHubOverflowErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            MessageHubOverflowError(limit: 3, messageTypes: ["A", "B"])
        )
    }

    func testObservableDictionaryErrorLocalizedDescriptionMatchesDescription() {
        assertLocalizedDescriptionMatchesDescription(
            ObservableDictionaryError.duplicateKey(key1: "a", key2: "b")
        )
    }

    /// #2327 — one error of each of six remaining types has its exact message.
    /// The next two tests check the other cases and `TreeSelectionError`.
    func testRemainingErrorTypesHaveLocalizedMessages() {
        let expected: [(Error, String)] = [
            (
                DerivedPropertyError.noValueYet,
                "The derived property has no value yet: no source has emitted."
            ),
            (DerivedPropertySourcesError.noSources, "At least one source is required."),
            (HierarchyError.disposed, "The structural operation reached a disposed node."),
            (ContainerOwnershipError.cycle, "The operation would create a parent cycle."),
            (
                KeyedServicedCollectionError.duplicateKey,
                "A membership with the same key already exists."
            ),
            (
                VMCollectionIndexError(index: 5, count: 2),
                "Index 5 is out of range for 2 children."
            ),
        ]
        for (error, message) in expected {
            XCTAssertEqual(error.localizedDescription, message, "\(error)")
        }
    }

    /// #2327 — every case of every remaining type replaces Foundation's generic text.
    func testRemainingErrorCasesAvoidTheGenericText() {
        let errors: [Error] = [
            DerivedPropertyError.noValueYet, DerivedPropertyError.cannotSet,
            DerivedPropertySourcesError.noSources, TreeSelectionError.notInTree,
            HierarchyError.invalidReparent, HierarchyError.invalidFactoryOutput,
            HierarchyError.disposed, ContainerOwnershipError.duplicate,
            ContainerOwnershipError.cycle, ContainerOwnershipError.inconsistentParent,
            KeyedServicedCollectionError.duplicateKey,
        ]
        for error in errors {
            XCTAssertEqual(
                error.localizedDescription,
                (error as? LocalizedError)?.errorDescription,
                "\(error)"
            )
            XCTAssertFalse(error.localizedDescription.contains("error 0."), "\(error)")
        }
    }

    /// #2327 — `attachmentFailed` shows the inner error's message, or its
    /// type when the inner error has none.
    func testAttachmentFailedShowsTheInnerMessage() {
        struct PlainError: Error {}
        let rollback = ContainerRollbackError(
            originalError: BuilderValidationError(missingField: "x"),
            compensationError: BuilderValidationError(missingField: "y")
        )
        XCTAssertEqual(
            (ContainerOwnershipError.attachmentFailed(rollback) as Error).localizedDescription,
            "Child attachment failed: \(rollback.description)"
        )
        XCTAssertEqual(
            (ContainerOwnershipError.attachmentFailed(VMCollectionIndexError(index: 3, count: 1))
                as Error).localizedDescription,
            "Child attachment failed: Index 3 is out of range for 1 children."
        )
        XCTAssertEqual(
            (ContainerOwnershipError.attachmentFailed(PlainError()) as Error).localizedDescription,
            "Child attachment failed: PlainError()"
        )
    }

    /// #2327 — `String(describing:)` keeps printing the case name.
    func testRemainingErrorTypesKeepTheirCaseNames() {
        XCTAssertEqual(String(describing: TreeSelectionError.notInTree), "notInTree")
        XCTAssertEqual(String(describing: HierarchyError.invalidReparent), "invalidReparent")
    }

    private func assertLocalizedDescriptionMatchesDescription<E: Error & CustomStringConvertible>(
        _ error: E,
        file: StaticString = #filePath,
        line: UInt = #line
    ) {
        let wrapped: Error = error
        XCTAssertEqual(
            wrapped.localizedDescription,
            error.description,
            file: file,
            line: line
        )
    }
}
