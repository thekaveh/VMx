import Combine
import XCTest

@testable import VMx

private struct ValidationModel: Equatable {
    var name: String
    var value: Int
}

final class FormVMValidationTests: XCTestCase {
    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    /// FORM-016 — field validator populates field error.
    func testForm016FieldValidatorPopulatesFieldError() {
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in },
            validators: ["name": { $0.name.isEmpty ? "required" : nil }]
        )
        XCTAssertEqual(sut.fieldError("name"), "required")
        // Catalog FORM-016: Errors[f] contains the same error.
        XCTAssertEqual(sut.errors["name"], "required")
    }

    /// FORM-017 — model validator populates errors.
    func testForm017ModelValidatorPopulatesErrors() {
        let sut = FormVM(
            initial: ValidationModel(name: "x", value: -1),
            persister: { _ in },
            modelValidator: { _ in ["value": "negative"] }
        )
        XCTAssertEqual(sut.errors["value"], "negative")

        // A nil value removes a field validator's error.
        let clearing = FormVM(
            initial: ValidationModel(name: "", value: -1),
            persister: { _ in },
            validators: ["name": { _ in "required" }],
            modelValidator: { _ in ["name": String?.none, "value": "negative"] }
        )
        XCTAssertNil(clearing.fieldError("name"))
        XCTAssertNil(clearing.errors["name"])
        XCTAssertEqual(clearing.errors["value"], "negative")
    }

    /// FORM-018 — isValid reflects errors.
    func testForm018IsValidReflectsErrors() {
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in },
            validators: ["name": { _ in "required" }]
        )
        XCTAssertFalse(sut.isValid)
        XCTAssertFalse(sut.errors.isEmpty)

        // Empty effective Errors map ⇒ isValid == true.
        let valid = FormVM(
            initial: ValidationModel(name: "ok", value: 1),
            persister: { _ in },
            validators: ["name": { $0.name.isEmpty ? "required" : nil }]
        )
        XCTAssertTrue(valid.errors.isEmpty)
        XCTAssertTrue(valid.isValid)
    }

    /// FORM-019 — invalid form blocks approval.
    func testForm019InvalidFormBlocksApproval() async throws {
        var calls = 0
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in calls += 1 },
            validators: ["name": { _ in "required" }]
        )
        XCTAssertFalse(sut.approveCommand.canExecute())
        try await sut.approveAsync()
        XCTAssertEqual(calls, 0)
    }

    /// FORM-020 — validation reruns after model mutation.
    func testForm020ValidationRerunsAfterMutation() {
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in },
            validators: ["name": { $0.name.isEmpty ? "required" : nil }]
        )
        sut.setModel(ValidationModel(name: "ok", value: 1))
        XCTAssertTrue(sut.errors.isEmpty)
        XCTAssertTrue(sut.isValid)
    }

    /// FORM-021 — errorsChanged fires only on effective changes.
    func testForm021ErrorsChangedFiresOnlyOnEffectiveChanges() {
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in },
            validators: ["name": { $0.name.isEmpty ? "required" : nil }]
        )
        var seen: [[String: String]] = []
        sut.errorsChanged.sink { seen.append($0) }.store(in: &cancellables)
        sut.setModel(ValidationModel(name: "", value: 2))
        sut.setModel(ValidationModel(name: "ok", value: 2))
        XCTAssertEqual(seen, [[:]])
    }

    /// FORM-022 — builder registers validators immutably.
    func testForm022BuilderRegistersValidatorsImmutably() throws {
        let base = FormVM<ValidationModel>.builder()
            .initial(ValidationModel(name: "", value: 1))
            .persister { _ in }
        let withValidator = base.validator("name") { _ in "required" }
        let sut = try withValidator.build()
        XCTAssertEqual(sut.fieldError("name"), "required")
        // Catalog FORM-022: the original builder is unchanged — a form built from
        // `base` (before .validator was chained) has no validator, so no error.
        let baseForm = try base.build()
        XCTAssertNil(baseForm.fieldError("name"))
    }

    /// FORM-023 — clearing errors enables approval when other gates pass.
    func testForm023ClearingErrorsEnablesApproval() {
        let sut = FormVM(
            initial: ValidationModel(name: "", value: 1),
            persister: { _ in },
            strict: true,
            validators: ["name": { $0.name.isEmpty ? "required" : nil }]
        )
        sut.setModel(ValidationModel(name: "ok", value: 2))
        XCTAssertTrue(sut.approveCommand.canExecute())
    }
}
