import Combine
import Foundation
//
// AsyncRelayCommandWhenIdleTests — CMD-029, CMD-030.
//
// `AsyncRelayCommand.whenIdle()`, spec/04-commands.md §10.7, ADR-0468.
//
import XCTest

@testable import VMx

private struct BodyFault: Error {}

/// A thread-safe value that a body, a subscriber and the test share.
private final class Shared<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: Value

    init(_ value: Value) { stored = value }

    var value: Value {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }

    func update(_ change: (inout Value) -> Void) {
        lock.lock()
        change(&stored)
        lock.unlock()
    }

    func set(_ value: Value) { update { $0 = value } }
}

class AsyncRelayCommandWhenIdleTests: XCTestCase {
    /// Holds a body until `flag` is true, also when the body's task is cancelled.
    private func hold(until flag: Shared<Bool>) async {
        while !flag.value {
            await Task.detached { try? await Task.sleep(nanoseconds: 1_000_000) }.value
        }
    }

    /// A command whose body ignores cancellation until the returned flag is true.
    private func gatedCommand() -> (command: AsyncRelayCommand, release: Shared<Bool>) {
        let release = Shared(false)
        let command = AsyncRelayCommand.builder()
            .task { [self] in await hold(until: release) }
            .build()
        return (command, release)
    }

    /// Starts one wait in its own task. The expectation is fulfilled when the wait has ended.
    private func startWaiting(
        _ command: AsyncRelayCommand, _ label: String, ended: Shared<Bool> = Shared(false)
    ) -> (task: Task<Void, Never>, done: XCTestExpectation, ended: Shared<Bool>) {
        let done = expectation(description: label)
        let waiting = UncheckedSendableBox(command)
        let task = Task {
            await waiting.value.whenIdle()
            ended.set(true)
            done.fulfill()
        }
        return (task, done, ended)
    }

    /// Makes 10,000 waits within the hang guard. A wait that sleeps or polls, even for 10 ms,
    /// takes longer than the guard, and a loaded machine does not make a correct one fail.
    private func assertCompletesAtOnce(_ command: AsyncRelayCommand, _ label: String) async {
        let done = expectation(description: label)
        let waiting = UncheckedSendableBox(command)
        let task = Task {
            for _ in 0..<10_000 where !Task.isCancelled { await waiting.value.whenIdle() }
            done.fulfill()
        }
        await fulfillment(of: [done], timeout: hangGuard)
        task.cancel()
    }

    /// Waits until `count` callers wait for the run in flight, so the test does not depend on
    /// when their tasks start.
    private func waitersRegistered(_ command: AsyncRelayCommand, _ count: Int) async {
        let deadline = Date().addingTimeInterval(hangGuard)
        while command.idleWaiterCount != count {
            guard Date() < deadline else {
                return XCTFail("\(command.idleWaiterCount) of \(count) waiters registered")
            }
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
    }

    /// Lets a wait that must not end do so if it is going to.
    private func shortWindow() async {
        try? await Task.sleep(nanoseconds: 20_000_000)
    }

    /// CMD-029 — after `cancel()`, the wait completes once the cancellation handler has finished,
    /// `isExecuting` is false and the completion `canExecuteChanged` was sent.
    func testCmd029WaitCompletesAfterTheCancelledRunHasSettled() async {
        let inHandler = expectation(description: "CMD-029: body handles the cancellation")
        let release = Shared(false)
        let handlerFinished = Shared(false)
        let command = AsyncRelayCommand.builder()
            .task { [self] in
                while !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 1_000_000)
                }
                inHandler.fulfill()
                await hold(until: release)
                handlerFinished.set(true)
                throw CancellationError()
            }
            .build()
        let waitEnded = Shared(false)
        let completions = Shared<[[Bool]]>([])
        let subscription = command.canExecuteChanged.sink { [weak command] in
            guard command?.isExecuting == false else { return }
            // Long enough for a wait that settled too early to end.
            Thread.sleep(forTimeInterval: 0.02)
            completions.update { $0.append([handlerFinished.value, waitEnded.value]) }
        }

        command.execute()
        command.cancel()
        let wait = startWaiting(command, "CMD-029: wait", ended: waitEnded)
        await fulfillment(of: [inHandler], timeout: hangGuard)
        await waitersRegistered(command, 1)
        XCTAssertTrue(command.isExecuting)
        XCTAssertFalse(waitEnded.value, "the wait must not complete while the handler runs")

        release.set(true)
        await fulfillment(of: [wait.done], timeout: hangGuard)
        XCTAssertFalse(command.isExecuting)
        XCTAssertEqual(
            completions.value, [[true, false]],
            "the completion notification comes before the wait completes")
        subscription.cancel()
        command.dispose()
    }

    /// CMD-030 — the wait completes at once on an idle command, also after `dispose()`, and sends
    /// no notification.
    func testCmd030WaitCompletesAtOnceOnAnIdleCommand() async throws {
        let fresh = AsyncRelayCommand.builder().task {}.build()
        let used = AsyncRelayCommand.builder().task {}.build()
        try await used.executeAsync()
        for command in [fresh, used] {
            let notifications = Shared(0)
            let subscription = command.canExecuteChanged.sink { notifications.update { $0 += 1 } }

            await assertCompletesAtOnce(command, "CMD-030: idle")
            XCTAssertEqual(notifications.value, 0)

            command.dispose()
            XCTAssertEqual(notifications.value, 1, "the one disposal notification")
            await assertCompletesAtOnce(command, "CMD-030: disposed")
            XCTAssertEqual(notifications.value, 1)
            subscription.cancel()
        }
    }

    /// A body fault keeps its route; the wait completes without it.
    func testWaitCompletesAfterAFaultingRun() async {
        let faulted = expectation(description: "the fault reaches errors")
        let command = AsyncRelayCommand.builder().task { throw BodyFault() }.throwOnCancel().build()
        let subscription = command.errors.sink { error in
            XCTAssertTrue(error is BodyFault)
            faulted.fulfill()
        }
        command.execute()
        let wait = startWaiting(command, "faulting run")
        await fulfillment(of: [wait.done, faulted], timeout: hangGuard)
        XCTAssertFalse(command.isExecuting)

        let run = Task { try await command.executeAsync() }
        let result = await run.result
        let secondWait = startWaiting(command, "awaited faulting run")
        await fulfillment(of: [secondWait.done], timeout: hangGuard)
        XCTAssertThrowsError(try result.get()) { XCTAssertTrue($0 is BodyFault) }
        subscription.cancel()
        command.dispose()
    }

    /// A run that a subscriber of the completion notification starts is not waited for.
    func testRunStartedByTheCompletionNotificationIsNotWaitedFor() async {
        let releases = [Shared(false), Shared(false)]
        let admitted = Shared(0)
        let bodies = Shared(0)
        let command = AsyncRelayCommand.builder()
            .task { [self] in
                var index = 0
                bodies.update {
                    index = $0
                    $0 += 1
                }
                await hold(until: releases[index])
            }
            .build()
        let subscription = command.canExecuteChanged.sink { [weak command] in
            guard let command else { return }
            if command.isExecuting {
                admitted.update { $0 += 1 }
            } else if admitted.value == 1 {
                command.execute()
            }
        }
        command.execute()
        let first = startWaiting(command, "first run")
        await waitersRegistered(command, 1)
        XCTAssertFalse(first.ended.value)

        releases[0].set(true)
        await fulfillment(of: [first.done], timeout: hangGuard)
        XCTAssertTrue(command.isExecuting, "the second run is still in flight")

        let second = startWaiting(command, "second run")
        await waitersRegistered(command, 1)
        XCTAssertFalse(second.ended.value, "a wait that starts now covers the second run")
        releases[1].set(true)
        await fulfillment(of: [second.done], timeout: hangGuard)
        XCTAssertFalse(command.isExecuting)
        subscription.cancel()
        command.dispose()
    }

    /// A wait that starts inside the completion notification covers the rest of that notification.
    func testWaitFromTheCompletionNotificationCoversTheRestOfIt() async {
        let (command, release) = gatedCommand()
        let ended = Shared(false)
        let endedEarly = Shared<[Bool]>([])
        let done = expectation(description: "the wait of the subscriber")
        let subscription = command.canExecuteChanged.sink { [weak command] in
            guard let command, !command.isExecuting else { return }
            let waiting = UncheckedSendableBox(command)
            Task.detached {
                await waiting.value.whenIdle()
                ended.set(true)
                done.fulfill()
            }
            Thread.sleep(forTimeInterval: 0.05)
            endedEarly.update { $0.append(ended.value) }
        }
        command.execute()
        release.set(true)
        await fulfillment(of: [done], timeout: hangGuard)
        XCTAssertEqual(endedEarly.value, [false])
        subscription.cancel()
        command.dispose()
    }

    /// After `dispose()`, the wait covers the run that ignores the cancellation. A cancelled
    /// waiting task keeps waiting, as `Task.value` does.
    func testWaitAfterDisposeCoversTheRunAndIgnoresTheCancellationOfTheWaiter() async {
        let (command, release) = gatedCommand()
        let notifications = Shared(0)
        let subscription = command.canExecuteChanged.sink { notifications.update { $0 += 1 } }
        command.execute()
        let before = startWaiting(command, "before dispose")
        let cancelled = startWaiting(command, "cancelled waiter")
        await waitersRegistered(command, 2)
        cancelled.task.cancel()
        command.dispose()
        let after = startWaiting(command, "after dispose")
        await waitersRegistered(command, 3)

        await shortWindow()
        XCTAssertTrue(command.isExecuting)
        for wait in [before, cancelled, after] {
            XCTAssertFalse(wait.ended.value)
        }

        release.set(true)
        await fulfillment(of: [before.done, cancelled.done, after.done], timeout: hangGuard)
        XCTAssertFalse(command.isExecuting)
        XCTAssertEqual(notifications.value, 2, "the start and the one disposal notification")
        subscription.cancel()
    }
}
