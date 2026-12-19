import Combine
import Foundation
import XCTest

@testable import VMx

private typealias ConcurrentNotification = VMx.Notification

private final class TwoPartyBarrier: @unchecked Sendable {
    private let condition = NSCondition()
    private var arrivals = 0

    func rendezvous(timeout: TimeInterval = hangGuard) -> Bool {
        condition.lock()
        defer { condition.unlock() }
        arrivals += 1
        if arrivals == 2 {
            condition.broadcast()
            return true
        }
        let deadline = Date().addingTimeInterval(timeout)
        while arrivals < 2 {
            if !condition.wait(until: deadline) { return false }
        }
        return true
    }
}

private final class OneShotDrainGate {
    let entered = DispatchSemaphore(value: 0)
    let release = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var used = false

    func pause() {
        lock.lock()
        guard !used else {
            lock.unlock()
            return
        }
        used = true
        lock.unlock()
        entered.signal()
        release.wait()
    }
}

private final class EnqueueCounter {
    let second = DispatchSemaphore(value: 0)
    private let lock = NSLock()
    private var count = 0

    func record() {
        lock.lock()
        count += 1
        let isSecond = count == 2
        lock.unlock()
        if isSecond { second.signal() }
    }
}

private final class PendingTrace {
    private let lock = NSLock()
    private var values: [[ObjectIdentifier]] = []
    private var completionCount = 0

    func append(_ notifications: [ConcurrentNotification]) {
        lock.lock()
        values.append(notifications.map(ObjectIdentifier.init))
        lock.unlock()
    }

    func complete() {
        lock.lock()
        completionCount += 1
        lock.unlock()
    }

    func snapshot() -> ([[ObjectIdentifier]], Int) {
        lock.lock()
        defer { lock.unlock() }
        return (values, completionCount)
    }
}

private final class FailureCounter: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0

    func increment() {
        lock.lock()
        value += 1
        lock.unlock()
    }

    func snapshot() -> Int {
        lock.lock()
        defer { lock.unlock() }
        return value
    }
}

private final class CancellableStore: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [AnyCancellable] = []

    func insert(_ value: AnyCancellable) {
        lock.withLock { values.append(value) }
    }
}

final class NotificationHubConcurrencyTests: XCTestCase {
    func testOpposingInitialSubscriptionsDoNotDeadlock() async {
        let hubA = NotificationHub()
        let hubB = NotificationHub()
        let barrier = TwoPartyBarrier()
        let subscriptionsReturned = expectation(description: "both subscriptions returned")
        subscriptionsReturned.expectedFulfillmentCount = 2
        let barrierFailures = FailureCounter()
        let cancellables = CancellableStore()

        DispatchQueue.global().async {
            let outer = hubA.pending.sink { _ in
                if !barrier.rendezvous() {
                    barrierFailures.increment()
                    return
                }
                cancellables.insert(hubB.pending.sink { _ in })
            }
            cancellables.insert(outer)
            subscriptionsReturned.fulfill()
        }
        DispatchQueue.global().async {
            let outer = hubB.pending.sink { _ in
                if !barrier.rendezvous() {
                    barrierFailures.increment()
                    return
                }
                cancellables.insert(hubA.pending.sink { _ in })
            }
            cancellables.insert(outer)
            subscriptionsReturned.fulfill()
        }

        await fulfillment(of: [subscriptionsReturned], timeout: hangGuard * 2)
        XCTAssertEqual(barrierFailures.snapshot(), 0)
    }

    func testPostThenResolvePublishesInMutationOrder() async {
        let gate = OneShotDrainGate()
        let counter = EnqueueCounter()
        let hub = NotificationHub(
            beforeDeliveryDrain: gate.pause,
            afterDeliveryEnqueued: counter.record
        )
        let notification = ConcurrentNotification(type: .confirmation, message: "ordered")
        let trace = PendingTrace()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink(
            receiveCompletion: { _ in trace.complete() },
            receiveValue: trace.append
        ).store(in: &cancellables)

        let posted = Task.detached { await hub.post(notification) }
        XCTAssertEqual(gate.entered.wait(timeout: .now() + hangGuard), .success)
        let resolveReturned = expectation(description: "resolve returned")
        DispatchQueue.global().async {
            hub.resolve(notification, .approve)
            resolveReturned.fulfill()
        }
        XCTAssertEqual(counter.second.wait(timeout: .now() + hangGuard), .success)
        let lateTrace = PendingTrace()
        hub.pending.sink(
            receiveCompletion: { _ in lateTrace.complete() },
            receiveValue: lateTrace.append
        ).store(in: &cancellables)
        XCTAssertEqual(
            lateTrace.snapshot().0, [[]],
            "a subscriber must replay the current resolved state")
        gate.release.signal()

        await fulfillment(of: [resolveReturned], timeout: hangGuard)
        let reaction = await posted.value
        XCTAssertEqual(reaction, .approve)
        let (values, completions) = trace.snapshot()
        XCTAssertEqual(values, [[], [ObjectIdentifier(notification)], []])
        XCTAssertEqual(completions, 0)
        XCTAssertEqual(
            lateTrace.snapshot().0, [[]],
            "a new subscriber must not receive pre-subscription history")

        let late = expectation(description: "late snapshot")
        var replay: [ConcurrentNotification]?
        hub.pending.prefix(1).sink { value in
            replay = value
            late.fulfill()
        }.store(in: &cancellables)
        await fulfillment(of: [late], timeout: hangGuard)
        XCTAssertEqual(replay?.count, 0)
    }

    func testPostThenDisposePublishesSnapshotBeforeCompletion() async {
        let gate = OneShotDrainGate()
        let counter = EnqueueCounter()
        let hub = NotificationHub(
            beforeDeliveryDrain: gate.pause,
            afterDeliveryEnqueued: counter.record
        )
        let notification = ConcurrentNotification(type: .notification, message: "dispose")
        let trace = PendingTrace()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink(
            receiveCompletion: { _ in trace.complete() },
            receiveValue: trace.append
        ).store(in: &cancellables)

        let posted = Task.detached { await hub.post(notification) }
        XCTAssertEqual(gate.entered.wait(timeout: .now() + hangGuard), .success)
        let disposeReturned = expectation(description: "dispose returned")
        DispatchQueue.global().async {
            hub.dispose()
            disposeReturned.fulfill()
        }
        XCTAssertEqual(counter.second.wait(timeout: .now() + hangGuard), .success)
        gate.release.signal()

        await fulfillment(of: [disposeReturned], timeout: hangGuard)
        let reaction = await posted.value
        XCTAssertEqual(reaction, .pending)
        let (values, completions) = trace.snapshot()
        XCTAssertEqual(values, [[], [ObjectIdentifier(notification)]])
        XCTAssertEqual(completions, 1)
    }

    func testReentrantResolveDrainsAfterCurrentSnapshot() async {
        let hub = NotificationHub()
        let notification = ConcurrentNotification(type: .confirmation, message: "reentrant")
        let trace = PendingTrace()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { snapshot in
            trace.append(snapshot)
            if snapshot.contains(where: { $0 === notification }) {
                hub.resolve(notification, .reject)
            }
        }.store(in: &cancellables)

        let reaction = await hub.post(notification)
        XCTAssertEqual(reaction, .reject)
        let (values, completions) = trace.snapshot()
        XCTAssertEqual(values, [[], [ObjectIdentifier(notification)], []])
        XCTAssertEqual(completions, 0)
    }

    func testOpposingHubCallbacksResolveWithoutDeadlock() async {
        let hubA = NotificationHub()
        let hubB = NotificationHub()
        let notificationA = ConcurrentNotification(type: .confirmation, message: "a")
        let notificationB = ConcurrentNotification(type: .confirmation, message: "b")
        let barrier = TwoPartyBarrier()
        let callbacksEntered = expectation(description: "both pending callbacks entered")
        callbacksEntered.expectedFulfillmentCount = 2
        let reactionsCompleted = expectation(description: "both posts resolved")
        let barrierFailures = FailureCounter()
        var cancellables = Set<AnyCancellable>()

        hubA.pending.sink { snapshot in
            guard snapshot.contains(where: { $0 === notificationA }) else { return }
            callbacksEntered.fulfill()
            if !barrier.rendezvous() {
                barrierFailures.increment()
                return
            }
            hubB.resolve(notificationB, .reject)
        }.store(in: &cancellables)
        hubB.pending.sink { snapshot in
            guard snapshot.contains(where: { $0 === notificationB }) else { return }
            callbacksEntered.fulfill()
            if !barrier.rendezvous() {
                barrierFailures.increment()
                return
            }
            hubA.resolve(notificationA, .approve)
        }.store(in: &cancellables)

        let postA = Task.detached { await hubA.post(notificationA) }
        let postB = Task.detached { await hubB.post(notificationB) }
        Task {
            let reactionA = await postA.value
            let reactionB = await postB.value
            XCTAssertEqual(reactionA, .approve)
            XCTAssertEqual(reactionB, .reject)
            reactionsCompleted.fulfill()
        }

        await fulfillment(of: [callbacksEntered, reactionsCompleted], timeout: hangGuard * 2)
        XCTAssertEqual(barrierFailures.snapshot(), 0)
    }

    /// NOTIF-024 — A Resolve on a second thread that waits for the hub's drainer records its wait
    /// in the wait-for graph, so a cycle through a message hub batch is refused: the Resolve
    /// returns, both threads finish, and the snapshots are delivered in order.
    func testNotif024ResolveWaitingOnDrainerThroughMessageBatchCycleIsRefused() async {
        let outcome = await runDrainerBatchCycle { hub, second in
            hub.resolve(second, .approve)
        }

        let second = ObjectIdentifier(outcome.second)
        XCTAssertEqual(
            outcome.values,
            [[ObjectIdentifier(outcome.first), second], [second], []],
            "NOTIF-024: the snapshots are delivered in order"
        )
        XCTAssertEqual(outcome.completions, 0)
    }

    /// NOTIF-024 — A Dispose on a second thread that waits for the hub's drainer records its wait,
    /// so a cycle through a message hub batch is refused: the Dispose returns, and the queued
    /// terminal completes the stream after the snapshot already being delivered.
    func testNotif024DisposeWaitingOnDrainerThroughMessageBatchCycleIsRefused() async {
        let outcome = await runDrainerBatchCycle { hub, _ in
            hub.dispose()
        }

        let second = ObjectIdentifier(outcome.second)
        XCTAssertEqual(
            outcome.values,
            [[ObjectIdentifier(outcome.first), second], [second]],
            "NOTIF-024: dispose publishes no snapshot, so only the delivered snapshots appear"
        )
        XCTAssertEqual(
            outcome.completions, 1, "NOTIF-024: the queued terminal completes the stream")
    }

    /// Runs the NOTIF-024 cycle. Thread A resolves `first`, so the hub's drainer delivers
    /// `[second]`, and its subscriber sends on a message hub. Thread B holds that hub's batch,
    /// runs `onSecond` inside it, and so would wait for the drainer. Every wait is bounded.
    private func runDrainerBatchCycle(
        _ onSecond: @escaping (NotificationHub, ConcurrentNotification) -> Void
    ) async -> CycleOutcome {
        let bound: TimeInterval = 5
        let hub = NotificationHub()
        let messages = MessageHub()
        let first = ConcurrentNotification(type: .notification, message: "n1")
        let second = ConcurrentNotification(type: .notification, message: "n2")
        _ = Task.detached { await hub.post(first) }
        XCTAssertTrue(awaitPendingCount(hub, 1, timeout: bound), "the first post is pending")
        _ = Task.detached { await hub.post(second) }
        XCTAssertTrue(awaitPendingCount(hub, 2, timeout: bound), "the second post is pending")

        let trace = PendingTrace()
        let deliveringSecond = DispatchSemaphore(value: 0)
        let batchOpened = DispatchSemaphore(value: 0)
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink(
            receiveCompletion: { _ in trace.complete() },
            receiveValue: { snapshot in
                trace.append(snapshot)
                if snapshot.count == 1, snapshot[0] === second {
                    deliveringSecond.signal()
                    messages.send(CycleProbeMessage(senderObject: hub))
                }
            }
        ).store(in: &cancellables)

        // Thread A's send registers its wait on the batch before thread B's Resolve or Dispose.
        let aWaits = DispatchSemaphore(value: 0)
        messages.onWaitRegisteredForTesting = { aWaits.signal() }
        let threadA = expectation(description: "NOTIF-024: thread A returned")
        let threadB = expectation(description: "NOTIF-024: thread B returned")
        DispatchQueue.global().async {
            _ = batchOpened.wait(timeout: .now() + bound)
            hub.resolve(first, .approve)
            threadA.fulfill()
        }
        DispatchQueue.global().async {
            do {
                try messages.batch {
                    batchOpened.signal()
                    _ = deliveringSecond.wait(timeout: .now() + bound)
                    XCTAssertEqual(
                        aWaits.wait(timeout: .now() + bound), .success,
                        "thread A waits on the batch")
                    onSecond(hub, second)
                }
            } catch {
                XCTFail("NOTIF-024: the batch raised \(error)")
            }
            threadB.fulfill()
        }

        // A cycle that is not refused leaves a thread blocked; this wait then fails the test.
        await fulfillment(of: [threadA, threadB], timeout: bound)
        messages.onWaitRegisteredForTesting = nil
        let (values, completions) = trace.snapshot()
        return CycleOutcome(
            first: first,
            second: second,
            values: values,
            completions: completions
        )
    }

    /// Waits until `hub` publishes a snapshot of `count` notifications, and reports whether it did.
    private func awaitPendingCount(
        _ hub: NotificationHub,
        _ count: Int,
        timeout: TimeInterval
    ) -> Bool {
        let reached = DispatchSemaphore(value: 0)
        let probe = hub.pending.sink { snapshot in
            if snapshot.count == count { reached.signal() }
        }
        let didReach = reached.wait(timeout: .now() + timeout) == .success
        probe.cancel()
        return didReach
    }
}

private struct CycleOutcome {
    let first: ConcurrentNotification
    let second: ConcurrentNotification
    let values: [[ObjectIdentifier]]
    let completions: Int
}

private struct CycleProbeMessage: Message {
    let senderObject: AnyObject
    var senderName: String { "NotificationCycle" }
}
