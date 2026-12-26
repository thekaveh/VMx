//
// NotificationHubTests.swift — NOTIF-001..008 and NOTIF-028 conformance.
//
// Claimed IDs: NOTIF-001, NOTIF-002, NOTIF-003, NOTIF-004, NOTIF-005,
//              NOTIF-006, NOTIF-007, NOTIF-008, NOTIF-028.
//
// See spec/16-notifications.md §1-2, ADR-0013.
//
// Ordering guarantee for post → resolve tests:
//   Each test that calls resolve() after post() first awaits an
//   XCTestExpectation fulfilled when the notification appears in the `pending`
//   snapshot. Because the continuation is stored *before* `pending` emits
//   (see NotificationHub.post), this ensures the waiter is registered before
//   resolve() is invoked — preventing the resolve-races-post race.
//
// Reference-type recorders are used for all snapshot captures in @escaping
// Combine sink closures to avoid value-copy semantics on var arrays.
//
import Combine
import Foundation
import XCTest

@testable import VMx

// Disambiguate VMx.Notification from Foundation.Notification.
private typealias Notif = VMx.Notification

// MARK: - Helpers

/// Snapshot log for pending emissions — reference type for @escaping captures.
/// Combine delivers on the posting thread while the test reads from its own task,
/// so every access to the storage goes through one lock.
private final class SnapshotRecorder {
    private let lock = NSLock()
    private var storage: [[Notif]] = []

    var snapshots: [[Notif]] {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }

    func append(_ snapshot: [Notif]) {
        lock.lock()
        defer { lock.unlock() }
        storage.append(snapshot)
    }
}

/// Records the property names a VM raises, in order. Reference type for `sink` captures.
private final class NameLog {
    var names: [String] = []
}

// MARK: - Tests

final class NotificationHubTests: XCTestCase {

    // MARK: NOTIF-001

    /// NOTIF-001 — post(_:) suspends and returns the reaction value when resolved.
    func testNotif001PostThenResolveReturnsReaction() async {
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        var cancellables = Set<AnyCancellable>()

        // Wait for n to appear in pending — guarantees the continuation is stored.
        let appeared = expectation(description: "NOTIF-001: n appears in pending")
        appeared.assertForOverFulfill = false
        hub.pending.sink { snapshot in
            if snapshot.contains(where: { $0 === n }) { appeared.fulfill() }
        }.store(in: &cancellables)

        let t = Task { await hub.post(n) }
        await fulfillment(of: [appeared], timeout: hangGuard)

        hub.resolve(n, .approve)
        let reaction = await t.value

        XCTAssertEqual(
            reaction, .approve,
            "NOTIF-001: post should return the reaction passed to resolve")
    }

    // MARK: NOTIF-002

    /// NOTIF-002 — post(_:) adds the notification to the pending snapshot.
    func testNotif002PostAddsToPending() async {
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()

        let appeared = expectation(description: "NOTIF-002: n appears in pending")
        appeared.assertForOverFulfill = false
        hub.pending.sink { [recorder] snapshot in
            recorder.append(snapshot)
            if snapshot.contains(where: { $0 === n }) { appeared.fulfill() }
        }.store(in: &cancellables)

        let t = Task { await hub.post(n) }
        await fulfillment(of: [appeared], timeout: hangGuard)

        XCTAssertTrue(
            recorder.snapshots.last?.contains(where: { $0 === n }) == true,
            "NOTIF-002: n must appear in the pending snapshot after post"
        )

        // Clean up the dangling task.
        hub.resolve(n, .approve)
        _ = await t.value
    }

    // MARK: NOTIF-003

    /// NOTIF-003 — resolve(_:_:) removes the notification from the pending snapshot.
    func testNotif003ResolveRemovesFromPending() async {
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()

        let appeared = expectation(description: "NOTIF-003: n appears in pending")
        appeared.assertForOverFulfill = false
        hub.pending.sink { [recorder] snapshot in
            recorder.append(snapshot)
            if snapshot.contains(where: { $0 === n }) { appeared.fulfill() }
        }.store(in: &cancellables)

        let t = Task { await hub.post(n) }
        await fulfillment(of: [appeared], timeout: hangGuard)

        hub.resolve(n, .approve)
        _ = await t.value  // drain so pending has updated before we assert

        XCTAssertFalse(
            recorder.snapshots.last?.contains(where: { $0 === n }) == true,
            "NOTIF-003: n must be removed from the pending snapshot after resolve"
        )
    }

    // MARK: NOTIF-004

    /// NOTIF-004 — NotificationType has exactly {error, notification, confirmation}.
    func testNotif004NotificationTypeCases() {
        let cases = NotificationType.allCases
        XCTAssertEqual(
            cases.count, 3,
            "NOTIF-004: NotificationType must have exactly 3 cases")
        XCTAssertTrue(cases.contains(.error), "NOTIF-004: must include .error")
        XCTAssertTrue(cases.contains(.notification), "NOTIF-004: must include .notification")
        XCTAssertTrue(cases.contains(.confirmation), "NOTIF-004: must include .confirmation")
    }

    // MARK: NOTIF-005

    /// NOTIF-005 — NotificationReaction has exactly {pending, approve, reject}.
    func testNotif005NotificationReactionCases() {
        let cases = NotificationReaction.allCases
        XCTAssertEqual(
            cases.count, 3,
            "NOTIF-005: NotificationReaction must have exactly 3 cases")
        XCTAssertTrue(cases.contains(.pending), "NOTIF-005: must include .pending")
        XCTAssertTrue(cases.contains(.approve), "NOTIF-005: must include .approve")
        XCTAssertTrue(cases.contains(.reject), "NOTIF-005: must include .reject")
    }

    // MARK: NOTIF-028

    /// Polls `condition` until it holds or `hangGuard` elapses, without
    /// blocking a Swift concurrency thread.
    private func eventually(_ condition: () -> Bool) async -> Bool {
        let deadline = Date().addingTimeInterval(hangGuard)
        while !condition() {
            if Date() >= deadline { return false }
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
        return true
    }

    /// NOTIF-028 — a duplicate post of a pending notification joins the first
    /// waiter: one entry, no second snapshot, and one resolve settles both.
    func testNotif028DuplicatePostJoinsTheFirstWaiter() async {
        let hub = NotificationHub()
        let n = Notif(type: .confirmation, message: "same")
        let recorder = SnapshotRecorder()
        let subscription = hub.pending.sink { recorder.append($0) }

        let first = Task { await hub.post(n) }
        let second = Task { await hub.post(n) }
        // The snapshot of the first post is delivered after its waiter is stored.
        let joined = await eventually {
            hub._waiterCount(for: n) == 2 && recorder.snapshots.count >= 2
        }
        XCTAssertTrue(joined, "NOTIF-028: both posts must wait for one resolution")

        XCTAssertEqual(
            recorder.snapshots.map(\.count), [0, 1],
            "NOTIF-028: the second post adds no entry and emits no snapshot")

        hub.resolve(n, .reject)
        let reactions = await [first.value, second.value]

        XCTAssertEqual(reactions, [.reject, .reject])
        XCTAssertEqual(recorder.snapshots.map(\.count), [0, 1, 0])
        subscription.cancel()
    }

    // MARK: NOTIF-006

    /// NOTIF-006 — the resolved awaitable carries the reaction value (.reject case).
    func testNotif006ResolvedAwaitableCarriesReaction() async {
        let hub = NotificationHub()
        let n = Notif(type: .confirmation, message: "delete?")
        var cancellables = Set<AnyCancellable>()

        let appeared = expectation(description: "NOTIF-006: n appears in pending")
        appeared.assertForOverFulfill = false
        hub.pending.sink { snapshot in
            if snapshot.contains(where: { $0 === n }) { appeared.fulfill() }
        }.store(in: &cancellables)

        let t = Task { await hub.post(n) }
        await fulfillment(of: [appeared], timeout: hangGuard)

        hub.resolve(n, .reject)
        let reaction = await t.value

        XCTAssertEqual(
            reaction, .reject,
            "NOTIF-006: awaitable must carry the .reject reaction value")
    }

    // MARK: NOTIF-007

    /// NOTIF-007 — two distinct Confirmation notifications resolve independently.
    func testNotif007TwoNotificationsResolveIndependently() async {
        let hub = NotificationHub()
        let nA = Notif(type: .confirmation, message: "x")
        let nR = Notif(type: .confirmation, message: "y")
        var cancellables = Set<AnyCancellable>()

        let bothAppeared = expectation(description: "NOTIF-007: both notifications in pending")
        bothAppeared.assertForOverFulfill = false
        hub.pending.sink { snapshot in
            let hasA = snapshot.contains(where: { $0 === nA })
            let hasR = snapshot.contains(where: { $0 === nR })
            if hasA && hasR { bothAppeared.fulfill() }
        }.store(in: &cancellables)

        let tA = Task { await hub.post(nA) }
        let tR = Task { await hub.post(nR) }
        await fulfillment(of: [bothAppeared], timeout: hangGuard)

        hub.resolve(nA, .approve)
        hub.resolve(nR, .reject)

        let rA = await tA.value
        let rR = await tR.value

        XCTAssertEqual(rA, .approve, "NOTIF-007: nA must resolve with .approve")
        XCTAssertEqual(rR, .reject, "NOTIF-007: nR must resolve with .reject")
    }

    // MARK: NOTIF-008

    /// NOTIF-008 — resolving a notification not in pending is a no-op (no crash, pending unchanged).
    func testNotif008ResolveAbsentIsNoOp() async {
        let hub = NotificationHub()
        let posted = Notif(type: .confirmation, message: "real")
        let orphan = Notif(type: .notification, message: "stray")
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()

        let appeared = expectation(description: "NOTIF-008: posted appears in pending")
        appeared.assertForOverFulfill = false
        hub.pending.sink { [recorder] snapshot in
            recorder.append(snapshot)
            if snapshot.contains(where: { $0 === posted }) { appeared.fulfill() }
        }.store(in: &cancellables)

        let t = Task { await hub.post(posted) }
        await fulfillment(of: [appeared], timeout: hangGuard)

        // Resolve an orphan — must not crash and must not alter pending.
        let countBefore = recorder.snapshots.count
        hub.resolve(orphan, .approve)
        let countAfter = recorder.snapshots.count

        XCTAssertEqual(
            countBefore, countAfter,
            "NOTIF-008: resolving an absent notification must not emit a new pending snapshot")
        XCTAssertTrue(
            recorder.snapshots.last?.contains(where: { $0 === posted }) == true,
            "NOTIF-008: pending must still contain the originally posted notification"
        )

        // Clean up the dangling task.
        hub.resolve(posted, .approve)
        _ = await t.value
    }

    // MARK: NOTIF-022

    /// NOTIF-022 — every Pending subscriber gets the same snapshots in order; none is dropped.
    func testNotif022PendingSnapshotsReachEverySubscriber() async {
        let hub = NotificationHub()
        let n1 = Notif(type: .notification, message: "n1")
        let n2 = Notif(type: .notification, message: "n2")
        let s0 = SnapshotRecorder()
        let s3 = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()
        let sawPair = expectation(description: "NOTIF-022: S3 sees n1 and n2")
        sawPair.assertForOverFulfill = false

        hub.pending.sink { s0.append($0) }.store(in: &cancellables)
        hub.pending.sink { snapshot in
            s3.append(snapshot)
            if snapshot.count == 2 { sawPair.fulfill() }
        }.store(in: &cancellables)

        let t1 = Task { await hub.post(n1) }
        let t2 = Task { await hub.post(n2) }
        await fulfillment(of: [sawPair], timeout: hangGuard)

        XCTAssertEqual(
            s0.snapshots.map { $0.count },
            s3.snapshots.map { $0.count },
            "NOTIF-022: both subscribers receive the same snapshots in the same order"
        )
        hub.resolve(n1, .approve)
        hub.resolve(n2, .approve)
        _ = await t1.value
        _ = await t2.value
    }

    /// Posts `n` in a task and returns once `n` is in the pending snapshot, so its
    /// waiter is registered before any later resolve or dispose.
    private func postRegistered(_ hub: NotificationHub, _ n: Notif) async -> Task<
        NotificationReaction, Never
    > {
        let registered = expectation(description: "NOTIF-023: \(n.message) is pending")
        registered.assertForOverFulfill = false
        var cancellables = Set<AnyCancellable>()
        hub.pending
            .sink { snapshot in
                if snapshot.contains(where: { $0 === n }) { registered.fulfill() }
            }
            .store(in: &cancellables)
        let task = Task { await hub.post(n) }
        await fulfillment(of: [registered], timeout: hangGuard)
        return task
    }

    // MARK: NOTIF-023

    /// NOTIF-023 — with non-failing Pending subscribers, Resolve delivers the empty list to the
    /// later subscriber and completes the Post waiter with approve; a ConfirmationVM approve
    /// raises the IsResolved change; and hub dispose completes an open waiter with pending.
    func testNotif023PendingTimelineWithNonFailingSubscribers() async {
        let hub = NotificationHub()
        let s0 = SnapshotRecorder()
        let s3 = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { s0.append($0) }.store(in: &cancellables)
        hub.pending.sink { s3.append($0) }.store(in: &cancellables)

        let n1 = Notif(type: .notification, message: "n1")
        let post1 = await postRegistered(hub, n1)
        hub.resolve(n1, .approve)
        XCTAssertEqual(
            s0.snapshots.last?.isEmpty, true,
            "NOTIF-023: the first subscriber receives the empty list")
        XCTAssertEqual(
            s3.snapshots.last?.isEmpty, true,
            "NOTIF-023: the later subscriber receives the empty list")
        let reaction1 = await post1.value
        XCTAssertEqual(
            reaction1, .approve,
            "NOTIF-023: the Post waiter completes with approve")

        let nC = Notif(type: .confirmation, message: "confirm")
        let postC = await postRegistered(hub, nC)
        let names = NameLog()
        let confirmation = ConfirmationVM(
            notification: nC, hub: hub, scheduler: VirtualTimeScheduler())
        confirmation.propertyChanged
            .sink { names.names.append($0) }
            .store(in: &cancellables)
        confirmation.approveCommand.execute()
        XCTAssertTrue(confirmation.isResolved)
        XCTAssertTrue(
            names.names.contains("isResolved"),
            "NOTIF-023: the ConfirmationVM approve raises the IsResolved change")
        let reactionC = await postC.value
        XCTAssertEqual(
            reactionC, .approve,
            "NOTIF-023: the confirmation's waiter completes with approve")
        confirmation.dispose()

        let nOpen = Notif(type: .notification, message: "open")
        let postOpen = await postRegistered(hub, nOpen)
        hub.dispose()
        let reactionOpen = await postOpen.value
        XCTAssertEqual(
            reactionOpen, .pending,
            "NOTIF-023: hub dispose completes the open waiter with pending")
        cancellables.removeAll()
    }

    // MARK: postWithoutWaiting (ADR-0300)

    /// NOTIF-027 — a post from synchronous code needs no async context
    func testNotif027PostWithoutWaitingEnqueuesBeforeReturn() {
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { recorder.append($0) }.store(in: &cancellables)

        hub.postWithoutWaiting(n)
        XCTAssertTrue(
            recorder.snapshots.last?.contains(where: { $0 === n }) ?? false,
            "postWithoutWaiting: n is pending before the call returns")
        NullNotificationHub().postWithoutWaiting(n)

        hub.resolve(n, .approve)
        XCTAssertEqual(
            recorder.snapshots.last?.count, 0,
            "resolve removes a notification posted without waiting")
        cancellables.removeAll()
    }

    func testPostWithoutWaitingTwiceKeepsOneEntry() {
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { recorder.append($0) }.store(in: &cancellables)

        hub.postWithoutWaiting(n)
        hub.postWithoutWaiting(n)
        XCTAssertEqual(
            recorder.snapshots.last?.count, 1,
            "a second post of a pending notification keeps one entry")
        cancellables.removeAll()
    }

    func testPostWithoutWaitingAfterDisposeEnqueuesNothing() {
        let counter = WithoutWaitingCounter()
        let hub = NotificationHub(
            beforeDeliveryDrain: {},
            afterDeliveryEnqueued: { counter.value += 1 })
        hub.dispose()
        let before = counter.value

        hub.postWithoutWaiting(Notif(type: .notification, message: "late"))
        XCTAssertEqual(
            counter.value, before,
            "a call after dispose enqueues nothing")
    }

    func testNullHubPostWithoutWaitingEmitsNothing() {
        let hub = NullNotificationHub()
        let recorder = SnapshotRecorder()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { recorder.append($0) }.store(in: &cancellables)

        hub.postWithoutWaiting(Notif(type: .notification, message: "info"))
        XCTAssertTrue(
            recorder.snapshots.allSatisfy { $0.isEmpty },
            "the null hub never has pending notifications")
        cancellables.removeAll()
    }
}

/// Counts delivery enqueues for the post-after-dispose test.
private final class WithoutWaitingCounter {
    var value = 0
}
