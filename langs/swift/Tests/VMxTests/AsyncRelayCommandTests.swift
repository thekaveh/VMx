import Combine
import Foundation
//
// AsyncRelayCommandTests — CMD-012, CMD-016, CMD-018, CMD-019, CMD-020, CMD-025, CMD-027, CMD-028.
// AsyncRelayCommandWhenIdleTests.swift holds the settlement IDs.
//
// See spec/04-commands.md §10, ADR-0056, and ADR-0195.
//
// Design notes:
// - Each test starts the command's body in an unstructured Task (`run`).
// - A reference-type `Started` box fulfills an `XCTestExpectation` from inside
//   the body so `isExecuting == true` is asserted *after* the body has actually
//   begun running (deterministic — no arbitrary sleep on the test side).
// - `await fulfillment(of:timeout:)` suspends the test until the body signals
//   readiness, then the test cancels and awaits the run Task.
//
import XCTest

@testable import VMx

private actor CancellationObservation {
    private(set) var bodyWasCancelled = false

    func recordBodyCancellation() {
        bodyWasCancelled = Task.isCancelled
    }
}

private final class AdmissionBodyReleaseGate: @unchecked Sendable {
    private let lock = NSLock()
    private var released = false
    private var continuation: CheckedContinuation<Void, Never>?

    func wait() async {
        await withCheckedContinuation { continuation in
            lock.lock()
            let resumeImmediately = released
            if !resumeImmediately {
                self.continuation = continuation
            }
            lock.unlock()

            if resumeImmediately {
                continuation.resume()
            }
        }
    }

    func release() {
        lock.lock()
        released = true
        let pending = continuation
        continuation = nil
        lock.unlock()

        pending?.resume()
    }
}

private actor CancellationRaceGate {
    private var observed = false
    private var released = false
    private var observationWaiters: [CheckedContinuation<Void, Never>] = []
    private var releaseWaiters: [CheckedContinuation<Void, Never>] = []

    func runUntilReleasedAfterCancellation() async throws {
        while !Task.isCancelled {
            await Task.yield()
        }
        observed = true
        observationWaiters.forEach { $0.resume() }
        observationWaiters.removeAll()
        if !released {
            await withCheckedContinuation { releaseWaiters.append($0) }
        }
        throw CancellationError()
    }

    func waitUntilObserved() async {
        if observed { return }
        await withCheckedContinuation { observationWaiters.append($0) }
    }

    func release() {
        released = true
        releaseWaiters.forEach { $0.resume() }
        releaseWaiters.removeAll()
    }
}

private final class ReentrantAdmissionState: @unchecked Sendable {
    private let queue = DispatchQueue(label: "VMxTests.ReentrantAdmissionState")
    private var didReenter = false
    private var calls = 0
    private var command: AsyncRelayCommand?
    private(set) var nestedFinished = false

    func install(_ command: AsyncRelayCommand) {
        queue.sync { self.command = command }
    }

    func predicate() -> Bool {
        let nestedCommand = queue.sync { () -> AsyncRelayCommand? in
            guard !didReenter else { return nil }
            didReenter = true
            return command
        }
        guard let nestedCommand else { return true }
        let finished = DispatchSemaphore(value: 0)
        Task.detached {
            try? await nestedCommand.executeAsync()
            finished.signal()
        }
        let result = finished.wait(timeout: .now() + hangGuard)
        queue.sync { nestedFinished = result == .success }
        return true
    }

    func recordCall() {
        queue.sync { calls += 1 }
    }

    func snapshot() -> (calls: Int, nestedFinished: Bool) {
        queue.sync { (calls, nestedFinished) }
    }
}

class AsyncRelayCommandTests: XCTestCase {

    // MARK: - CMD-012

    func testTasklessExecutionIsANoop() async throws {
        let command = AsyncRelayCommand.builder().build()
        var notifications = 0
        let subscription = command.canExecuteChanged.sink { notifications += 1 }

        command.execute()
        try await command.executeAsync()

        XCTAssertFalse(command.isExecuting)
        XCTAssertEqual(notifications, 0)
        subscription.cancel()
        command.dispose()
    }

    func testPredicateCannotReentrantlyAdmitSecondExecution() async throws {
        let state = ReentrantAdmissionState()
        let command = AsyncRelayCommand.builder()
            .task { state.recordCall() }
            .predicate { state.predicate() }
            .build()
        state.install(command)

        try await command.executeAsync()

        let snapshot = state.snapshot()
        XCTAssertTrue(snapshot.nestedFinished)
        XCTAssertEqual(snapshot.calls, 1)
        command.dispose()
    }

    /// Fire-and-forget `execute()` admits before it returns (spec §10.2).
    func testExecuteAdmitsBeforeReturning() async throws {
        let release = AsyncStream<Void>.makeStream()
        let command = AsyncRelayCommand.builder()
            .task { for await _ in release.stream { break } }
            .build()

        command.execute()

        XCTAssertTrue(command.isExecuting)
        XCTAssertFalse(command.canExecute())
        release.continuation.yield(())
        release.continuation.finish()
        command.dispose()
    }

    /// CMD-018 — async imperative raise while idle emits exactly once and starts no execution.
    func testCmd018ImperativeRaiseWhileIdleEmitsOnceAndStartsNoExecution() {
        // Inverted: the expectation passes only if the body never runs in the wait window.
        let started = expectation(description: "CMD-018: no execution starts")
        started.isInverted = true
        let cmd = AsyncRelayCommand.builder()
            .task {
                started.fulfill()
            }
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }

        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 1)
        wait(for: [started], timeout: 0.2)
        cancel.cancel()
        cmd.dispose()
    }

    /// CMD-019 — async imperative raise while in flight is additive with state flips.
    func testCmd019ImperativeRaiseWhileInFlightIsAdditive() async {
        let startedExp = expectation(description: "CMD-019: body is running")
        let cmd = AsyncRelayCommand.builder()
            .task {
                startedExp.fulfill()
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                try Task.checkCancellation()
            }
            .build()
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }

        let run = Task<Void, Error> { try await cmd.executeAsync() }
        await fulfillment(of: [startedExp], timeout: hangGuard)
        XCTAssertEqual(fires, 1)
        cmd.raiseCanExecuteChanged()
        XCTAssertEqual(fires, 2)
        cmd.cancel()
        _ = try? await run.value

        XCTAssertEqual(fires, 3)
        cancel.cancel()
        cmd.dispose()
    }

    /// CMD-016 — async imperative raise after disposal is a no-op.
    func testCmd016ImperativeRaiseAfterDisposalIsNoOp() {
        let cmd = AsyncRelayCommand.builder().build()
        // Disposal finishes the change subject, and a finished subject drops
        // later values. So the closed channel alone keeps a later raise from
        // reaching this subscriber, with or without the disposed check. The
        // async dispose() sends one final value before it finishes the subject
        // (CMD-025), so a raise from that value must be dropped by the disposed check.
        var fires = 0
        let cancel = cmd.canExecuteChanged.sink { fires += 1 }
        cmd.dispose()
        fires = 0

        cmd.raiseCanExecuteChanged()

        XCTAssertEqual(fires, 0)
        cancel.cancel()
    }

    /// CMD-025 — disposing an idle async command sends one `canExecuteChanged`, read as inert,
    /// and a repeated disposal sends nothing.
    func testCmd025DisposingAnIdleCommandNotifiesOnceAndReadsInert() {
        let cmd = AsyncRelayCommand.builder().build()
        var seen: [Bool] = []
        let cancel = cmd.canExecuteChanged.sink { seen.append(cmd.canExecute()) }

        cmd.dispose()
        cmd.dispose()

        XCTAssertEqual(seen, [false])
        cancel.cancel()
    }

    /// CMD-025 — disposing an in-flight async command sends one `canExecuteChanged` after its
    /// start notification, and no completion notification when the cancelled run ends.
    func testCmd025DisposingAnInFlightCommandNotifiesOnceAndNotAfterTheRunEnds() async throws {
        let startedExp = expectation(description: "CMD-025: body is running")
        let cmd = AsyncRelayCommand.builder()
            .task {
                startedExp.fulfill()
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)  // 1 ms
                }
                try Task.checkCancellation()
            }
            .build()
        var seen: [Bool] = []
        let cancel = cmd.canExecuteChanged.sink { seen.append(cmd.canExecute()) }
        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }
        await fulfillment(of: [startedExp], timeout: hangGuard)

        cmd.dispose()
        cmd.dispose()
        // The start notification, then the one disposal notification.
        XCTAssertEqual(seen, [false, false])

        try await run.value
        XCTAssertEqual(seen, [false, false])
        cancel.cancel()
    }

    /// CMD-012 — `cancel()` cancels an in-flight async task; `executeAsync()` completes
    /// normally by default (non-throwing DIA-007 alignment); `isExecuting` returns to false.
    func testCmd012CancelCompletesNormally() async {
        let startedExp = expectation(description: "CMD-012: body is running")

        let cmd = AsyncRelayCommand.builder()
            .task {
                // Signal that we are inside the body so the test can assert isExecuting.
                startedExp.fulfill()
                // Spin until Swift Task cancellation arrives, then cooperatively cancel.
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)  // 1 ms
                }
                try Task.checkCancellation()
            }
            .build()

        XCTAssertTrue(
            cmd.canExecute(),
            "command must be executable before first run")

        // Start the async body in a detached Task so we can cancel() while it runs.
        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }

        await fulfillment(of: [startedExp], timeout: hangGuard)

        // Body is now in flight — assert in-flight state.
        XCTAssertTrue(
            cmd.isExecuting,
            "isExecuting must be true while the body is running")
        XCTAssertFalse(
            cmd.canExecute(),
            "canExecute must be false while executing (double-run guard)")

        // Cancel and await — must NOT throw (non-throwing default).
        cmd.cancel()

        var threwOnCancel = false
        do {
            try await run.value
        } catch {
            threwOnCancel = true
            XCTFail("executeAsync must complete normally on cancel by default; got: \(error)")
        }

        XCTAssertFalse(threwOnCancel)
        XCTAssertFalse(
            cmd.isExecuting,
            "isExecuting must be false after cancel completes")
        XCTAssertTrue(
            cmd.canExecute(),
            "canExecute must be true again after cancel (predicate nil → true)")
        cmd.dispose()
    }

    /// CMD-012 — cancellation during the synchronous admission notification
    /// reaches the body even before its cancellation handle is installed.
    func testCmd012ImmediateCancelDuringAdmissionIsNeverLost() async {
        let admissionCancelled = expectation(
            description: "CMD-012 admission callback requested cancellation"
        )
        let bodyObservedCancellation = expectation(
            description: "CMD-012 body observed admission cancellation"
        )
        // CMD-012 requires that cancellation reaches the body at least once.
        // When cancellation races the handler's installation, the Swift 6.0
        // runtime (Xcode 16.0) can run the handler twice, which is not a VMx
        // defect (#505). Without forwarding, it still never runs.
        bodyObservedCancellation.assertForOverFulfill = false
        let runFinished = expectation(
            description: "CMD-012 admission execution finished"
        )
        let bodyGate = AdmissionBodyReleaseGate()

        let cmd = AsyncRelayCommand.builder()
            .task {
                try await withTaskCancellationHandler {
                    await bodyGate.wait()
                    try Task.checkCancellation()
                } onCancel: {
                    bodyObservedCancellation.fulfill()
                }
            }
            .build()

        // The start notification is synchronous, before bodyTask exists or
        // cancelHandle is installed. The finish notification has isExecuting
        // false and therefore cannot request a second cancellation.
        let subscription = cmd.canExecuteChanged.sink {
            guard cmd.isExecuting else { return }
            cmd.cancel()
            admissionCancelled.fulfill()
        }

        let run = Task<Result<Void, Error>, Never> {
            defer { runFinished.fulfill() }
            do {
                try await cmd.executeAsync()
                return .success(())
            } catch {
                return .failure(error)
            }
        }
        defer {
            // Cleanup must never depend on cancellation reaching the body.
            bodyGate.release()
            subscription.cancel()
            run.cancel()
            cmd.dispose()
        }

        let admissionResult = await XCTWaiter.fulfillment(
            of: [admissionCancelled], timeout: hangGuard
        )
        XCTAssertEqual(
            admissionResult, .completed,
            "CMD-012 admission setup failed: synchronous cancellation callback did not run"
        )

        if admissionResult == .completed {
            let cancellationResult = await XCTWaiter.fulfillment(
                of: [bodyObservedCancellation], timeout: hangGuard
            )
            XCTAssertEqual(
                cancellationResult, .completed,
                "CMD-012 admission regression: pending command cancellation did not reach the body"
            )
        }

        // This executes after a failed cancellation expectation as well as a
        // successful one, allowing the mutant's uncancelled body to finish.
        bodyGate.release()
        let completionResult = await XCTWaiter.fulfillment(
            of: [runFinished], timeout: hangGuard
        )
        XCTAssertEqual(
            completionResult, .completed,
            "CMD-012 admission cleanup failed: execution did not finish after body release"
        )

        // The completion acknowledgment is emitted in the task's final defer,
        // after executeAsync has produced its Result; no further async work is
        // performed in that task before this join completes.
        switch await run.value {
        case .success:
            break
        case .failure(let error):
            XCTFail("CMD-012 admission execution unexpectedly failed: \(error)")
        }
        XCTAssertFalse(cmd.isExecuting)
        XCTAssertTrue(cmd.canExecute())
    }

    /// CMD-012 — `throwOnCancel()` mode: `cancel()` surfaces `CancellationError`
    /// to the awaiter of `executeAsync()` instead of completing normally.
    func testCmd012ThrowOnCancelSurfacesCancellationError() async {
        let startedExp = expectation(description: "CMD-012 throwOnCancel: body is running")

        let cmd = AsyncRelayCommand.builder()
            .throwOnCancel()
            .task {
                startedExp.fulfill()
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                try Task.checkCancellation()
            }
            .build()

        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }

        await fulfillment(of: [startedExp], timeout: hangGuard)

        cmd.cancel()

        var caughtCancellation = false
        do {
            try await run.value
            XCTFail("throwOnCancel mode must throw CancellationError, but completed normally")
        } catch is CancellationError {
            caughtCancellation = true
        } catch {
            XCTFail("throwOnCancel mode must throw CancellationError; got: \(error)")
        }

        XCTAssertTrue(
            caughtCancellation,
            "awaiter must observe CancellationError when throwOnCancel is set")
        XCTAssertFalse(
            cmd.isExecuting,
            "isExecuting must be false after cancel, even in throwOnCancel mode")
        cmd.dispose()
    }

    /// CMD-012 — cancellation of the task awaiting `executeAsync()` propagates
    /// into the command body and remains observable by the external awaiter.
    func testCmd012ParentTaskCancellationPropagatesToBody() async {
        let startedExp = expectation(description: "CMD-012 parent cancellation: body is running")
        let observation = CancellationObservation()
        let cmd = AsyncRelayCommand.builder()
            .task {
                startedExp.fulfill()
                do {
                    while true {
                        try await Task.sleep(nanoseconds: 1_000_000)
                    }
                } catch is CancellationError {
                    await observation.recordBodyCancellation()
                    throw CancellationError()
                }
            }
            .build()

        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }
        await fulfillment(of: [startedExp], timeout: hangGuard)

        run.cancel()

        do {
            try await run.value
            XCTFail("parent-task cancellation must surface CancellationError")
        } catch is CancellationError {
            // Expected.
        } catch {
            XCTFail("parent-task cancellation must preserve CancellationError; got: \(error)")
        }

        let bodyWasCancelled = await observation.bodyWasCancelled
        XCTAssertTrue(bodyWasCancelled)
        XCTAssertFalse(cmd.isExecuting)
        cmd.dispose()
    }

    func testCmd012ExternalFirstCancellationRemainsThrowing() async {
        let startedExp = expectation(description: "external-first body is running")
        let gate = CancellationRaceGate()
        let cmd = AsyncRelayCommand.builder()
            .task {
                startedExp.fulfill()
                try await gate.runUntilReleasedAfterCancellation()
            }
            .build()
        let run = Task<Void, Error> { try await cmd.executeAsync() }
        await fulfillment(of: [startedExp], timeout: hangGuard)

        run.cancel()
        await gate.waitUntilObserved()
        cmd.cancel()
        await gate.release()

        do {
            try await run.value
            XCTFail("external-first cancellation must remain throwing")
        } catch is CancellationError {
            // Expected.
        } catch {
            XCTFail("external-first cancellation must preserve CancellationError; got: \(error)")
        }
        cmd.dispose()
    }

    func testCmd012CommandFirstCancellationRemainsNonthrowing() async {
        let startedExp = expectation(description: "command-first body is running")
        let gate = CancellationRaceGate()
        let cmd = AsyncRelayCommand.builder()
            .task {
                startedExp.fulfill()
                try await gate.runUntilReleasedAfterCancellation()
            }
            .build()
        let run = Task<Void, Error> { try await cmd.executeAsync() }
        await fulfillment(of: [startedExp], timeout: hangGuard)

        cmd.cancel()
        await gate.waitUntilObserved()
        run.cancel()
        await gate.release()

        do {
            try await run.value
        } catch {
            XCTFail("command-first cancellation must remain nonthrowing; got: \(error)")
        }
        cmd.dispose()
    }

    /// CMD-012 — fire-and-forget command cancellation is not routed to `errors`,
    /// even when `throwOnCancel()` is enabled for the awaitable path.
    func testCmd012ExecuteDoesNotRouteCancellationToErrorsWhenThrowOnCancelIsSet() async {
        let startedExp = expectation(description: "CMD-012 execute: body is running")
        let noErrorExp = expectation(description: "CMD-012 execute: no cancellation error")
        noErrorExp.isInverted = true

        let cmd = AsyncRelayCommand.builder()
            .throwOnCancel()
            .task {
                startedExp.fulfill()
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                try Task.checkCancellation()
            }
            .build()

        let cancel = cmd.errors.sink { _ in noErrorExp.fulfill() }

        cmd.execute()
        await fulfillment(of: [startedExp], timeout: hangGuard)
        cmd.cancel()
        await fulfillment(of: [noErrorExp], timeout: 0.2)

        XCTAssertFalse(cmd.isExecuting)
        cancel.cancel()
        cmd.dispose()
    }

    /// CMD-013 — disposed AsyncRelayCommand instances are inert.
    func testCmd013DisposedAsyncRelayCommandIsInert() async {
        var invoked = false
        let cmd = AsyncRelayCommand.builder()
            .task { invoked = true }
            .build()

        cmd.dispose()
        cmd.execute()
        try? await cmd.executeAsync()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertFalse(invoked)
    }

    /// CMD-020 — a fire-and-forget fault reaches `errors` after the completion
    /// `canExecuteChanged`, and the `errors` subscriber reads `isExecuting == false`.
    func testCmd020FaultReachesErrorsAfterCompletionNotification() async {
        struct Failure: Error {}
        final class Log: @unchecked Sendable {
            private let lock = NSLock()
            private var storage: [String] = []
            func append(_ entry: String) {
                lock.lock()
                storage.append(entry)
                lock.unlock()
            }
            var entries: [String] {
                lock.lock()
                defer { lock.unlock() }
                return storage
            }
        }
        let log = Log()
        let failed = expectation(description: "CMD-020: error delivered")
        let cmd = AsyncRelayCommand.builder()
            .task {
                await Task.yield()
                throw Failure()
            }
            .build()
        var cancellables = Set<AnyCancellable>()
        cmd.canExecuteChanged.sink { log.append("change") }.store(in: &cancellables)
        cmd.errors
            .sink { error in
                log.append("error(\(error is Failure), isExecuting: \(cmd.isExecuting))")
                failed.fulfill()
            }
            .store(in: &cancellables)

        cmd.execute()
        await fulfillment(of: [failed], timeout: 2.0)

        XCTAssertEqual(
            log.entries, ["change", "change", "error(true, isExecuting: false)"],
            "CMD-020: start, completion, then the fault")
        cancellables.removeAll()
        cmd.dispose()
    }

    /// CMD-023 — a failing start observer does not cancel the run.
    /// Structural: `canExecuteChanged` has the failure type `Never`, so no start observer
    /// can fail the run. The task runs once, the awaiter completes, and a second handler
    /// sees both notifications (ADR-0276).
    func testCmd023StartObserverCannotCancelTheRun() async throws {
        let probe = InFlightProbe()
        let cmd = AsyncRelayCommand.builder()
            .task { probe.recordRun() }
            .build()
        let publisher: AnyPublisher<Void, Never> = cmd.canExecuteChanged
        var notifications = 0
        let subscription = publisher.sink { notifications += 1 }

        try await cmd.executeAsync()

        XCTAssertEqual(probe.runs, 1)
        XCTAssertFalse(cmd.isExecuting)
        XCTAssertEqual(notifications, 2)
        _ = subscription
    }

    /// CMD-022 — An externally cancelled async execution stays in flight until its body ends.
    /// The awaiter receives the cancellation only after the body has ended (ADR-0267).
    func testCmd022ExternalCancellationHoldsInFlightUntilBodyEnds() async {
        let startedExp = expectation(description: "CMD-022: body is running")
        let cancelledExp = expectation(description: "CMD-022: body observed cancellation")
        let probe = InFlightProbe()

        let cmd = AsyncRelayCommand.builder()
            .task {
                probe.recordRun()
                startedExp.fulfill()
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                cancelledExp.fulfill()
                while !probe.isReleased {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                try Task.checkCancellation()
            }
            .build()

        let subscription = cmd.canExecuteChanged.sink { probe.recordFlag(cmd.isExecuting) }
        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }

        await fulfillment(of: [startedExp], timeout: hangGuard)
        run.cancel()
        await fulfillment(of: [cancelledExp], timeout: hangGuard)

        XCTAssertTrue(
            cmd.isExecuting,
            "isExecuting must stay true until the cancelled body ends")
        XCTAssertFalse(
            cmd.canExecute(),
            "canExecute must stay false until the cancelled body ends")
        try? await cmd.executeAsync()
        XCTAssertEqual(
            probe.runs, 1,
            "a second executeAsync must not start a second body")

        probe.release()
        var threwCancellation = false
        do {
            try await run.value
        } catch is CancellationError {
            threwCancellation = true
        } catch {
            XCTFail("the awaiter must receive a cancellation after the body ends; got: \(error)")
        }

        XCTAssertTrue(
            threwCancellation,
            "the awaiter must receive the external cancellation")
        XCTAssertFalse(
            cmd.isExecuting,
            "isExecuting must be false after the body has ended")
        XCTAssertTrue(
            cmd.canExecute(),
            "canExecute must be true again after the body has ended")
        XCTAssertEqual(
            probe.flags, [true, false], "one notification at start and one at completion")
        subscription.cancel()
        cmd.dispose()
    }

    /// CMD-027 — a reason function gates an async command: while it returns text, `canExecute` is
    /// false, `blockedReason` is that text, and neither `execute()` nor `executeAsync()` runs the body.
    /// Once it returns nil, the command runs.
    func testCmd027BlockedReasonGatesAsyncExecution() async throws {
        var reason: String? = "busy"
        let probe = InFlightProbe()
        let cmd = AsyncRelayCommand.builder()
            .task { probe.recordRun() }
            .blockedReason { reason }
            .build()

        XCTAssertFalse(cmd.canExecute())
        XCTAssertEqual(cmd.blockedReason(), "busy")
        cmd.execute()
        try await cmd.executeAsync()
        XCTAssertEqual(probe.runs, 0, "a non-nil reason must refuse both entry points")
        XCTAssertFalse(cmd.isExecuting)

        reason = nil
        XCTAssertTrue(cmd.canExecute())
        XCTAssertNil(cmd.blockedReason())
        try await cmd.executeAsync()
        XCTAssertEqual(probe.runs, 1)
        cmd.dispose()
    }

    /// CMD-028 — an async command reports no reason while it is in flight, even though its reason
    /// function returns text, and reports that text again once the execution completes. A non-nil
    /// reason refuses admission, so the function returns nil until the body has started.
    func testCmd028InFlightAsyncCommandReportsNoReason() async throws {
        let startedExp = expectation(description: "CMD-028: body is running")
        let probe = InFlightProbe()
        let cmd = AsyncRelayCommand.builder()
            .task {
                probe.recordRun()
                startedExp.fulfill()
                while !probe.isReleased {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
            }
            .blockedReason { probe.runs > 0 ? "busy" : nil }
            .build()

        XCTAssertNil(cmd.blockedReason(), "an idle command whose reason is nil reports no reason")
        let run = Task<Void, Error> {
            try await cmd.executeAsync()
        }
        await fulfillment(of: [startedExp], timeout: hangGuard)

        XCTAssertNil(cmd.blockedReason(), "an in-flight command reports no reason")
        XCTAssertFalse(cmd.canExecute())

        probe.release()
        try await run.value
        XCTAssertFalse(cmd.isExecuting)
        XCTAssertEqual(cmd.blockedReason(), "busy", "a completed command reports its reason again")
        XCTAssertFalse(cmd.canExecute(), "the reason still blocks the completed command")
    }

    /// CMD-028 — a disposed async command reports no reason, and its reason function is not called.
    func testCmd028DisposedAsyncCommandReportsNoReasonAndDoesNotCallFunction() {
        var reasonCalls = 0
        let cmd = AsyncRelayCommand.builder()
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
}

/// Counts body runs and carries the release signal for CMD-022 (thread-safe).
private final class InFlightProbe: @unchecked Sendable {
    private let lock = NSLock()
    private var _runs = 0
    private var _released = false
    private var _flags: [Bool] = []

    func recordRun() {
        lock.lock()
        _runs += 1
        lock.unlock()
    }

    func recordFlag(_ value: Bool) {
        lock.lock()
        _flags.append(value)
        lock.unlock()
    }

    var flags: [Bool] {
        lock.lock()
        defer { lock.unlock() }
        return _flags
    }

    func release() {
        lock.lock()
        _released = true
        lock.unlock()
    }

    var runs: Int {
        lock.lock()
        defer { lock.unlock() }
        return _runs
    }

    var isReleased: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _released
    }
}
