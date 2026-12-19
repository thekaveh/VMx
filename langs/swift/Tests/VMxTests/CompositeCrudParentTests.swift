//
// CompositeCrudParentTests.swift
//
// Conformance IDs: COMP-019, COMP-020, COMP-021, COMP-022, COMP-023,
//                  and also COMP-024, COMP-027, COMP-056.
// See spec/06-composite-vm.md §7 (Modeled CRUD + parent reference) and ADR-0016.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

// ── Private test helpers ──────────────────────────────────────────────────────

/// Minimal `AnyObject` type used as the `VM` parameter in COMP-019..024.
private final class TestVM {}

/// Reference-type call recorder for `() -> Void` closures.
/// A class (not struct) avoids the "@escaping capture of 'var'" restriction
/// when the closure is stored as an @escaping parameter (HIER-014 pattern).
private final class VoidRecorder {
    var callCount = 0
    func record() { callCount += 1 }
}

/// Reference-type call recorder for closures that pass a `TestVM`.
private final class VMRecorder {
    var calls: [TestVM] = []
    func record(_ vm: TestVM) { calls.append(vm) }
}

/// Reference holder for a mutable `current` value captured by @escaping closures.
private final class CurrentHolder {
    var value: TestVM?
    init(_ v: TestVM? = nil) { value = v }
}

/// One confirm prompt driven by a test: `opened` yields when the prompt opens,
/// and `answers` delivers the test's answer. Both streams buffer, so the
/// prompt and the test may reach their steps in either order.
private final class PromptGate {
    let opened: AsyncStream<Void>
    let answers: AsyncStream<Bool>
    let openedSink: AsyncStream<Void>.Continuation
    let answerSink: AsyncStream<Bool>.Continuation

    init() {
        var openedSink: AsyncStream<Void>.Continuation?
        opened = AsyncStream { openedSink = $0 }
        var answerSink: AsyncStream<Bool>.Continuation?
        answers = AsyncStream { answerSink = $0 }
        self.openedSink = openedSink!
        self.answerSink = answerSink!
    }
}

// ── Test class ────────────────────────────────────────────────────────────────

final class CompositeCrudParentTests: XCTestCase {

    // MARK: — Modeled CRUD (COMP-019..024)

    /// COMP-019 — CreateNewCommand invokes createNew action exactly once.
    func testComp019CreateNewCommandInvokesCreateNew() {
        let recorder = VoidRecorder()
        let crud = ModeledCrudCommands<TestVM>(
            current: { nil },
            createNew: { recorder.record() },
            updateCurrent: { _ in },
            deleteCurrent: { _ in }
        )
        crud.createNewCommand.execute()
        XCTAssertEqual(
            recorder.callCount, 1,
            "createNewCommand.execute() must invoke createNew exactly once")
        crud.dispose()
    }

    /// COMP-020 — UpdateCurrentCommand invokes updateCurrent with the current VM.
    func testComp020UpdateCurrentCommandInvokesUpdateWithCurrentVM() {
        let vm = TestVM()
        let holder = CurrentHolder(vm)
        let recorder = VMRecorder()
        let crud = ModeledCrudCommands<TestVM>(
            current: { holder.value },
            createNew: {},
            updateCurrent: { recorder.record($0) },
            deleteCurrent: { _ in }
        )
        crud.updateCurrentCommand.execute()
        XCTAssertEqual(
            recorder.calls.count, 1,
            "updateCurrent must be invoked exactly once")
        XCTAssertTrue(
            recorder.calls.first === vm,
            "updateCurrent must receive the current() VM")
        crud.dispose()
    }

    /// COMP-021 — UpdateCurrentCommand.canExecute() is false when current() returns nil.
    func testComp021UpdateCurrentCommandCanExecuteFalseWhenCurrentNil() {
        let crud = ModeledCrudCommands<TestVM>(
            current: { nil },
            createNew: {},
            updateCurrent: { _ in },
            deleteCurrent: { _ in }
        )
        XCTAssertFalse(
            crud.updateCurrentCommand.canExecute(),
            "updateCurrentCommand.canExecute() must be false when current() == nil")
        crud.dispose()
    }

    /// COMP-022 — DeleteCurrentCommand invokes deleteCurrent with the current VM.
    func testComp022DeleteCurrentCommandInvokesDeleteWithCurrentVM() {
        let vm = TestVM()
        let holder = CurrentHolder(vm)
        let recorder = VMRecorder()
        let crud = ModeledCrudCommands<TestVM>(
            current: { holder.value },
            createNew: {},
            updateCurrent: { _ in },
            deleteCurrent: { recorder.record($0) }
        )
        crud.deleteCurrentCommand.execute()
        XCTAssertEqual(
            recorder.calls.count, 1,
            "deleteCurrent must be invoked exactly once")
        XCTAssertTrue(
            recorder.calls.first === vm,
            "deleteCurrent must receive the current() VM")
        crud.dispose()
    }

    /// COMP-023 — DeleteCurrentCommand.canExecute() is false when current() returns nil.
    func testComp023DeleteCurrentCommandCanExecuteFalseWhenCurrentNil() {
        let crud = ModeledCrudCommands<TestVM>(
            current: { nil },
            createNew: {},
            updateCurrent: { _ in },
            deleteCurrent: { _ in }
        )
        XCTAssertFalse(
            crud.deleteCurrentCommand.canExecute(),
            "deleteCurrentCommand.canExecute() must be false when current() == nil")
        crud.dispose()
    }

    /// COMP-024 — DeleteCurrentCommand with confirmDelete is a ConfirmationDecoratorCommand:
    /// confirm→false records nothing; confirm→true records the VM.
    func testComp024DeleteCommandConfirmGate() async throws {
        let vm = TestVM()

        // confirm→false: action must NOT be invoked.
        let recorderNo = VMRecorder()
        let crudNo = ModeledCrudCommands<TestVM>(
            current: { vm },
            createNew: {},
            updateCurrent: { _ in },
            deleteCurrent: { recorderNo.record($0) },
            confirmDelete: { false }
        )
        XCTAssertTrue(
            crudNo.deleteCurrentCommand is ConfirmationDecoratorCommand,
            "deleteCurrentCommand must be a ConfirmationDecoratorCommand when confirmDelete is supplied"
        )
        let decoratorNo = crudNo.deleteCurrentCommand as! ConfirmationDecoratorCommand
        try await decoratorNo.executeAsync()
        XCTAssertEqual(
            recorderNo.calls.count, 0,
            "confirm→false: deleteCurrent must NOT be invoked")
        crudNo.dispose()

        // confirm→true: action IS invoked with the current VM.
        let recorderYes = VMRecorder()
        let crudYes = ModeledCrudCommands<TestVM>(
            current: { vm },
            createNew: {},
            updateCurrent: { _ in },
            deleteCurrent: { recorderYes.record($0) },
            confirmDelete: { true }
        )
        let decoratorYes = crudYes.deleteCurrentCommand as! ConfirmationDecoratorCommand
        try await decoratorYes.executeAsync()
        XCTAssertEqual(
            recorderYes.calls.count, 1,
            "confirm→true: deleteCurrent must be invoked exactly once")
        XCTAssertTrue(
            recorderYes.calls.first === vm,
            "confirm→true: deleteCurrent must receive the current() VM")
        crudYes.dispose()
    }

    // MARK: — Confirmed selection (COMP-056)

    /// COMP-056 — a selection change while confirming skips the action.
    /// Update and Delete each record `a` as the prompt opens, see `b` current
    /// when the prompt is approved, and so run no action.
    func testComp056SelectionChangeWhileConfirmingSkipsTheAction() async throws {
        let a = TestVM()
        let b = TestVM()
        for updateOperation in [true, false] {
            let operation = updateOperation ? "Update" : "Delete"
            let result = try await runSelectionChangeWhileConfirming(
                updateOperation: updateOperation, from: a, to: b)
            XCTAssertEqual(
                result.asked.count, 1,
                "\(operation): the prompt must record the item current when it opened")
            XCTAssertTrue(
                result.asked.first === a,
                "\(operation): the prompt must record A, the item current when it opened")
            XCTAssertTrue(
                result.acted.isEmpty,
                "\(operation): the selection changed while the prompt was open, so no action must run"
            )
        }
    }

    /// Starts a confirmed Update (`updateOperation`) or Delete with `from` current,
    /// moves the selection to `to` while the prompt is open, then approves.
    /// Returns what the prompt recorded and what the action received.
    private func runSelectionChangeWhileConfirming(
        updateOperation: Bool, from a: TestVM, to b: TestVM
    ) async throws -> (asked: [TestVM], acted: [TestVM]) {
        let holder = CurrentHolder(a)
        let asked = VMRecorder()
        let acted = VMRecorder()
        let prompt = PromptGate()
        let confirm: () async throws -> Bool = {
            if let named = holder.value { asked.record(named) }
            prompt.openedSink.yield(())
            for await answer in prompt.answers { return answer }
            return false
        }
        let crud = ModeledCrudCommands<TestVM>(
            current: { holder.value },
            createNew: {},
            updateCurrent: { acted.record($0) },
            deleteCurrent: { acted.record($0) },
            confirmUpdate: updateOperation ? confirm : nil,
            confirmDelete: updateOperation ? nil : confirm
        )
        let command = updateOperation ? crud.updateCurrentCommand : crud.deleteCurrentCommand
        let decorator = command as! ConfirmationDecoratorCommand

        let running = Task { try await decorator.executeAsync() }
        var opened = prompt.opened.makeAsyncIterator()
        _ = await opened.next()  // the prompt is open and has recorded `from`
        holder.value = b  // the selection moves while the prompt is open
        prompt.answerSink.yield(true)  // the user approves
        try await running.value
        crud.dispose()
        return (asked.calls, acted.calls)
    }

    // MARK: — Parent reference (COMP-027)

    /// COMP-027 — Adding a child sets its parent (canSelect true + select delegates to composite);
    /// removing the child clears its parent (canSelect false, select is a no-op).
    func testComp027AddSetsParentRemoveClearsParent() throws {
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("composite")
            .withNullServices()
            .children { [] }
            .build()
        try composite.construct()

        let child = try ComponentVM.builder()
            .name("c")
            .withNullServices()
            .build()
        try child.construct()

        // Before add: no parent → not selectable.
        XCTAssertFalse(
            child.canSelect(),
            "child.canSelect() must be false before add (no parent)")

        // add() wires parent → selectable; select() delegates through parent.
        composite.add(child)
        XCTAssertTrue(
            child.canSelect(),
            "child.canSelect() must be true after add (parent set)")
        child.select()
        XCTAssertTrue(
            composite.current === child,
            "composite.current must be child after child.select()")
        XCTAssertTrue(
            child.isCurrent,
            "child.isCurrent must be true after select()")

        // Deselect first, then remove: parent cleared → not selectable; select() is a no-op.
        child.deselect()
        XCTAssertNil(
            composite.current,
            "composite.current must be nil after child.deselect()")

        let removed = composite.remove(child)
        XCTAssertTrue(
            removed,
            "composite.remove(child) must return true")
        XCTAssertFalse(
            child.canSelect(),
            "child.canSelect() must be false after remove (parent cleared)")
        child.select()  // no-op: _parent is nil
        XCTAssertNil(
            composite.current,
            "composite.current must remain nil after select() with no parent")
    }
}
