//
// FormResetTests.swift — FORM-047..050 conformance tests.
//
// `reset(_:)` replaces the model and the snapshot in one step, revalidates,
// and never persists. A reset that commits while an approval is in flight
// supersedes that approval's post-persist commit, and a reset made from the
// post-persist commit is queued until `onApproved` returns. Swift callbacks
// cannot throw, so FORM-048 covers its disposal clause only. See
// spec/20-form-vm.md §5.6 and ADR-0332.
//

import Combine
import Foundation
import XCTest

@testable import VMx

/// Thread-safe ordered record of observed events.
private final class ResetEventLog: @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String] = []

    func append(_ event: String) {
        lock.lock()
        storage.append(event)
        lock.unlock()
    }

    func clear() {
        lock.lock()
        storage.removeAll()
        lock.unlock()
    }

    var events: [String] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}

/// Thread-safe counter.
private final class ResetCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var storage = 0

    func increment() {
        lock.lock()
        storage += 1
        lock.unlock()
    }

    var value: Int {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}

/// Late-bound reference for a callback created before its form.
private final class ResetFormRef: @unchecked Sendable {
    weak var form: FormVM<String>?
}

/// Persister that parks its call until the test releases it.
private final class ResetGate: @unchecked Sendable {
    let started = XCTestExpectation(description: "persister parked")
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var recorded: [String] = []

    /// Models passed to the persister, in call order.
    var calls: [String] {
        lock.lock()
        defer { lock.unlock() }
        return recorded
    }

    func persist(_ model: String) async {
        await withCheckedContinuation { (parked: CheckedContinuation<Void, Never>) in
            lock.lock()
            recorded.append(model)
            continuation = parked
            lock.unlock()
            started.fulfill()
        }
    }

    /// Resumes the parked call with success.
    func release() {
        lock.lock()
        let parked = continuation
        continuation = nil
        lock.unlock()
        parked?.resume()
    }
}

/// Runs `approveAsync()` in an unstructured task and records how it ended.
private final class ResetRun: @unchecked Sendable {
    let finished: XCTestExpectation
    private let lock = NSLock()
    private var failure: Error?

    init(_ form: FormVM<String>, _ description: String) {
        finished = XCTestExpectation(description: description)
        let box = UncheckedSendableBox(form)
        Task { [self, box] in
            do {
                try await box.value.approveAsync()
            } catch {
                self.record(error)
            }
            self.finished.fulfill()
        }
    }

    private func record(_ error: Error) {
        lock.lock()
        failure = error
        lock.unlock()
    }

    /// The error the run threw, or `nil` when it returned normally.
    var error: Error? {
        lock.lock()
        defer { lock.unlock() }
        return failure
    }
}

/// Logs the notifications a reset publishes: `errorsChanged`, the approve
/// command's `canExecuteChanged`, the form's hub messages, and `onApproved`.
private func logResetNotifications(
    of form: FormVM<String>,
    hub: MessageHub,
    into log: ResetEventLog,
    _ cancellables: inout Set<AnyCancellable>
) {
    form.errorsChanged
        .sink { _ in log.append("ErrorsChanged") }
        .store(in: &cancellables)
    form.approveCommand.canExecuteChanged
        .sink { _ in log.append("CanExecuteChanged") }
        .store(in: &cancellables)
    hub.messages
        .sink { [weak form] message in
            guard let form, message.senderObject === form else { return }
            if message is FormRevertedMessage {
                log.append("FormRevertedMessage")
            } else if let changed = message as? PropertyChangedMessage,
                changed.propertyName == "model"
            {
                log.append("model message")
            }
        }
        .store(in: &cancellables)
    form.onApproved
        .sink { _ in log.append("OnApproved") }
        .store(in: &cancellables)
}

final class FormResetTests: XCTestCase {

    // ── FORM-047 ──────────────────────────────────────────────────────────────

    /// FORM-047 — reset replaces the model and the snapshot without persisting: a dirty,
    /// invalid form reset to a valid model is clean and valid, runs no persister, and
    /// publishes ErrorsChanged, CanExecuteChanged and one model message in that order.
    /// A second reset to the same model publishes only the model message.
    func testForm047_resetReplacesModelAndSnapshotWithoutPersisting() {
        let hub = MessageHub()
        let log = ResetEventLog()
        let persisted = ResetCounter()
        var cancellables = Set<AnyCancellable>()
        let form = FormVM(
            initial: "initial",
            persister: { (_: String) in persisted.increment() },
            hub: hub,
            validators: ["name": { candidate in candidate == "bad" ? "bad-error" : nil }]
        )
        form.setModel("bad")
        XCTAssertTrue(form.isDirty)
        XCTAssertFalse(form.isValid)
        logResetNotifications(of: form, hub: hub, into: log, &cancellables)

        form.reset("good")

        XCTAssertEqual(form.model, "good", "FORM-047: the model is replaced")
        XCTAssertEqual(form.snapshot, "good", "FORM-047: the snapshot is replaced")
        XCTAssertFalse(form.isDirty, "FORM-047: the form is clean after a reset")
        XCTAssertEqual(form.errors, [:], "FORM-047: the errors are revalidated")
        XCTAssertEqual(persisted.value, 0, "FORM-047: a reset does not persist")
        XCTAssertEqual(
            log.events, ["ErrorsChanged", "CanExecuteChanged", "model message"],
            "FORM-047: the first reset publishes in the §5.6 order without FormRevertedMessage"
        )

        log.clear()
        form.reset("good")

        XCTAssertEqual(
            log.events, ["model message"],
            "FORM-047: an equal reset publishes only the model message")
        XCTAssertEqual(form.model, "good")
        XCTAssertEqual(persisted.value, 0)
    }

    // ── FORM-048 ──────────────────────────────────────────────────────────────

    /// FORM-048 — after dispose(), reset runs no callback and publishes nothing, and the
    /// model and snapshot stay as they were. Swift callbacks cannot throw, so only the
    /// disposal clause applies here.
    func testForm048_resetAfterDisposeRunsNoCallbackAndPublishesNothing() {
        let hub = MessageHub()
        let log = ResetEventLog()
        let validated = ResetCounter()
        let snapshotted = ResetCounter()
        var cancellables = Set<AnyCancellable>()
        let form = FormVM(
            initial: "initial",
            persister: { (_: String) in },
            hub: hub,
            snapshotter: { (value: String) in
                snapshotted.increment()
                return value
            },
            validators: [
                "name": { _ in
                    validated.increment()
                    return nil
                }
            ]
        )
        logResetNotifications(of: form, hub: hub, into: log, &cancellables)
        form.dispose()
        let callbacksBefore = (validated.value, snapshotted.value)
        let eventsBefore = log.events

        form.reset("v")

        XCTAssertEqual(
            validated.value, callbacksBefore.0, "FORM-048: no validator runs after disposal")
        XCTAssertEqual(
            snapshotted.value, callbacksBefore.1, "FORM-048: no snapshotter runs after disposal")
        XCTAssertEqual(
            log.events, eventsBefore, "FORM-048: a reset after disposal publishes nothing")
        XCTAssertEqual(form.model, "initial", "FORM-048: the model is unchanged after disposal")
        XCTAssertEqual(
            form.snapshot, "initial", "FORM-048: the snapshot is unchanged after disposal")
    }

    // ── FORM-049 ──────────────────────────────────────────────────────────────

    /// FORM-049 — a reset that commits while an approval is in flight supersedes the
    /// approval's post-persist commit. The approval of "a" settles once, the reset's state
    /// stands, resetOnApproved is not called, and approveCommand can run again. The
    /// scenario runs without a configured reset and with one.
    func testForm049_resetDuringAnInFlightApprovalSupersedesThePostPersistCommit() async throws {
        for resetConfigured in [false, true] {
            try await assertResetSupersedesInFlightApproval(resetConfigured: resetConfigured)
        }
    }

    private func assertResetSupersedesInFlightApproval(resetConfigured: Bool) async throws {
        let label = resetConfigured ? "with resetOnApproved" : "without resetOnApproved"
        let gate = ResetGate()
        let resetCalls = ResetCounter()
        var cancellables = Set<AnyCancellable>()
        let approved = ResetEventLog()
        let resetOnApproved: ((String) throws -> String)? =
            resetConfigured
            ? { (_: String) throws -> String in
                resetCalls.increment()
                return "resetValue"
            }
            : nil
        let form = FormVM(
            initial: "initial",
            persister: { (model: String) in await gate.persist(model) },
            resetOnApproved: resetOnApproved
        )
        form.onApproved.sink { approved.append($0) }.store(in: &cancellables)
        form.setModel("a")

        let approval = ResetRun(form, "approval of a \(label)")
        await fulfillment(of: [gate.started], timeout: hangGuard)
        XCTAssertEqual(gate.calls, ["a"], "FORM-049 \(label): the persister received a")
        XCTAssertFalse(
            form.approveCommand.canExecute(), "FORM-049 \(label): the approval is in flight")

        form.reset("b")
        XCTAssertEqual(
            form.model, "b", "FORM-049 \(label): the reset commits while the persister is parked")
        XCTAssertEqual(form.snapshot, "b")

        gate.release()
        await fulfillment(of: [approval.finished], timeout: hangGuard)

        XCTAssertNil(approval.error, "FORM-049 \(label): the approval settles without an error")
        XCTAssertEqual(form.model, "b", "FORM-049 \(label): the reset's model stands")
        XCTAssertEqual(form.snapshot, "b", "FORM-049 \(label): the reset's snapshot stands")
        XCTAssertFalse(form.isDirty, "FORM-049 \(label): the form is clean")
        XCTAssertEqual(resetCalls.value, 0, "FORM-049 \(label): resetOnApproved is not called")
        XCTAssertEqual(approved.events, ["a"], "FORM-049 \(label): onApproved delivers a once")
        XCTAssertTrue(
            form.approveCommand.canExecute(), "FORM-049 \(label): approveCommand is enabled again")
    }

    // ── FORM-050 ──────────────────────────────────────────────────────────────

    /// FORM-050 — a reset from resetOnApproved is queued: onApproved observers see the
    /// resetOnApproved state, and the queued reset commits once onApproved returns. A reset
    /// from an onApproved subscriber commits before that subscriber returns.
    func testForm050_resetFromThePostPersistCommitIsQueuedUntilOnApprovedReturns() async throws {
        let ref = ResetFormRef()
        var cancellables = Set<AnyCancellable>()
        let form = FormVM(
            initial: "initial",
            persister: { (_: String) in },
            resetOnApproved: { (_: String) throws -> String in
                ref.form?.reset("c")
                return "r"
            }
        )
        ref.form = form
        let observed = ResetEventLog()
        form.onApproved.sink { _ in
            observed.append("resetOnApproved state: \(form.model)/\(form.snapshot)")
            ref.form?.reset("d")
            observed.append("after subscriber reset: \(form.model)/\(form.snapshot)")
        }.store(in: &cancellables)

        form.setModel("saved")
        try await form.approveAsync()

        XCTAssertEqual(
            observed.events,
            ["resetOnApproved state: r/r", "after subscriber reset: d/d"],
            "FORM-050: onApproved sees the resetOnApproved state, and a subscriber's reset commits at once"
        )
        XCTAssertEqual(
            form.model, "c", "FORM-050: the queued reset commits after onApproved returns")
        XCTAssertEqual(form.snapshot, "c", "FORM-050: the queued reset replaces the snapshot too")
        XCTAssertFalse(form.isDirty)
    }
}
