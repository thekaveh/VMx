//
// NotificationVMTests.swift — NOTIF-011..016, NOTIF-018, NOTIF-019, NOTIF-021, NOTIF-025 and NOTIF-026 conformance.
//
// Claimed IDs: NOTIF-011, NOTIF-012, NOTIF-013, NOTIF-014, NOTIF-015,
//              NOTIF-016, NOTIF-018, NOTIF-019, NOTIF-021, NOTIF-025, NOTIF-026.
//
// See spec/16-notifications.md §6-7, ADR-0031, ADR-0197, ADR-0257.
//
// Virtual time is driven by `VirtualTimeScheduler` (Sources/VMx/Services):
// `scheduler.advance(toSeconds:)` moves the virtual clock and runs every
// scheduled action whose due time it crosses — deterministic, no real delays.
//
// Time unit is SECONDS throughout (lifespan / opacity / scheduler).
//
// Ordering guarantee for the post → resolve tests:
//   `post(_:_:)` attaches a `hub.pending` sink and awaits an expectation that
//   fulfills once the notification appears in a pending snapshot. Because
//   `NotificationHub.post` stores its continuation BEFORE emitting the snapshot,
//   this guarantees the waiter is registered before any later `hub.resolve`
//   (from the VM's auto-dismiss / command / external resolve) runs — preventing
//   a resolve-races-post hang.
//
// Reference-type recorders (`Poster`, `NameRecorder`, `PendingRecorder`) are
// used for every @escaping / async closure capture to avoid value-copy loss.
//
import Combine
import XCTest

@testable import VMx

// Disambiguate VMx.Notification from Foundation.Notification.
private typealias Notif = VMx.Notification

// MARK: - Reference-type recorders

/// Captures the awaited reaction value returned by `hub.post`, plus an
/// expectation fulfilled when the post resolves.
private final class Poster {
    var reaction: NotificationReaction?
    let resolved = XCTestExpectation(description: "post resolved")
}

/// Records every property name emitted on `propertyChanged`.
private final class NameRecorder {
    var names: [String] = []
}

/// Records the latest `pending` snapshot.
private final class PendingRecorder {
    var last: [Notif] = []
}

/// Counts `onExpire()` calls, the hook the lifespan timer runs, then runs the
/// base hook. A count of 0 shows that a resolution cancelled the timer.
private final class ExpireCountingNotificationVM: NotificationVM {
    private(set) var expireCalls = 0

    override func onExpire() {
        expireCalls += 1
        super.onExpire()
    }
}

// MARK: - Tests

final class NotificationVMTests: XCTestCase {

    /// Post `n` on `hub` and wait until it is registered in `pending`,
    /// returning a `Poster` whose `reaction` / `resolved` are populated once the
    /// awaitable resolves.
    private func post(_ hub: NotificationHub, _ n: Notif) async -> Poster {
        let poster = Poster()
        let registered = expectation(description: "NOTIF: pending registered")
        registered.assertForOverFulfill = false
        var cancellables = Set<AnyCancellable>()
        hub.pending
            .sink { snapshot in
                if snapshot.contains(where: { $0 === n }) { registered.fulfill() }
            }
            .store(in: &cancellables)
        Task {
            poster.reaction = await hub.post(n)
            poster.resolved.fulfill()
        }
        await fulfillment(of: [registered], timeout: hangGuard)
        cancellables.removeAll()
        return poster
    }

    // MARK: NOTIF-011

    /// NOTIF-011 — opacity decays linearly 1.0 → 0.5 → 0.0 over the lifespan as
    /// the VirtualTimeScheduler advances.
    func testNotif011OpacityDecaysLinearly() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "hi")
        _ = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)

        XCTAssertEqual(
            sut.opacity, 1.0, accuracy: 0.001,
            "NOTIF-011: opacity is 1.0 at t0")

        scheduler.advance(toSeconds: 5)
        XCTAssertEqual(
            sut.opacity, 0.5, accuracy: 0.01,
            "NOTIF-011: opacity is ~0.5 at lifespan/2")

        scheduler.advance(toSeconds: 10)
        XCTAssertEqual(
            sut.opacity, 0.0, accuracy: 0.01,
            "NOTIF-011: opacity is ~0.0 at lifespan")

        sut.dispose()
    }

    // MARK: NOTIF-012

    /// NOTIF-012 — auto-dismiss: at lifespan expiry the VM resolves the hub
    /// notification with `.approve`.
    func testNotif012AutoDismissResolvesApprove() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "auto")
        let poster = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)

        XCTAssertFalse(sut.isResolved, "NOTIF-012: not resolved before expiry")

        scheduler.advance(toSeconds: 10)

        XCTAssertTrue(sut.isResolved, "NOTIF-012: resolved at lifespan")
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(
            poster.reaction, .approve,
            "NOTIF-012: auto-dismiss resolves with .approve")

        sut.dispose()
    }

    /// Supplementary disposal check (not NOTIF-012 auto-dismiss): a disposed
    /// VM's expiry hook no longer resolves the hub.
    func testNotif012ExpiryAfterDisposeIsInert() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "late")
        _ = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)
        sut.dispose()

        sut.onExpire()

        XCTAssertFalse(sut.isResolved)
    }

    // MARK: NOTIF-013

    /// NOTIF-013 — ConfirmationVM exposes approve/reject commands resolving the
    /// matching reaction, and does NOT auto-resolve at lifespan expiry.
    func testNotif013ConfirmationCommandsAndNoAutoResolve() async {
        // Approve path — also proves no auto-resolve past the 300 s default.
        let schedulerA = VirtualTimeScheduler()
        let hubA = NotificationHub()
        let nA = Notif(type: .confirmation, message: "approve me")
        let posterA = await post(hubA, nA)
        let sutA = ConfirmationVM(notification: nA, hub: hubA, scheduler: schedulerA)

        schedulerA.advance(toSeconds: 1000)  // well past the 300 s default lifespan
        XCTAssertFalse(
            sutA.isResolved,
            "NOTIF-013: ConfirmationVM must NOT auto-resolve at lifespan")

        sutA.approveCommand.execute()
        XCTAssertTrue(sutA.isResolved)
        await fulfillment(of: [posterA.resolved], timeout: hangGuard)
        XCTAssertEqual(
            posterA.reaction, .approve,
            "NOTIF-013: approveCommand resolves with .approve")
        sutA.dispose()

        // Reject path.
        let schedulerR = VirtualTimeScheduler()
        let hubR = NotificationHub()
        let nR = Notif(type: .confirmation, message: "reject me")
        let posterR = await post(hubR, nR)
        let sutR = ConfirmationVM(notification: nR, hub: hubR, scheduler: schedulerR)

        sutR.rejectCommand.execute()
        XCTAssertTrue(sutR.isResolved)
        await fulfillment(of: [posterR.resolved], timeout: hangGuard)
        XCTAssertEqual(
            posterR.reaction, .reject,
            "NOTIF-013: rejectCommand resolves with .reject")
        sutR.dispose()
    }

    // MARK: NOTIF-014

    /// NOTIF-014 — a manual `dismissCommand` cancels the lifespan timer:
    /// advancing past expiry does NOT re-resolve (resolves exactly once).
    func testNotif014DismissCancelsTimer() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "dismiss")
        let poster = await post(hub, n)
        let sut = ExpireCountingNotificationVM(
            notification: n, hub: hub, scheduler: scheduler, lifespan: 10)

        let names = NameRecorder()
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.names.append($0) }.store(in: &cancellables)

        sut.dismissCommand.execute()
        XCTAssertTrue(sut.isResolved, "NOTIF-014: dismissed manually")
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(poster.reaction, .approve)

        // Advance past lifespan — the cancelled timer must not fire again.
        scheduler.advance(toSeconds: 20)
        XCTAssertTrue(sut.isResolved)
        XCTAssertEqual(
            sut.expireCalls, 0,
            "NOTIF-014: the cancelled lifespan timer never runs the expire hook")
        XCTAssertEqual(
            names.names.filter { $0 == "isResolved" }.count, 1,
            "NOTIF-014: resolves exactly once; timer cancelled")

        // The notification is gone from pending (resolved once, not twice).
        let pending = PendingRecorder()
        hub.pending.sink { pending.last = $0 }.store(in: &cancellables)
        XCTAssertFalse(
            pending.last.contains { $0 === n },
            "NOTIF-014: notification removed from pending")

        cancellables.removeAll()
        sut.dispose()
    }

    // MARK: NOTIF-015

    /// NOTIF-015 — an external `hub.resolve(...)` propagates to `isResolved` and
    /// cancels the timer (advancing past lifespan does not re-fire).
    func testNotif015ExternalResolvePropagates() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "hub resolves")
        let poster = await post(hub, n)
        let sut = ExpireCountingNotificationVM(
            notification: n, hub: hub, scheduler: scheduler, lifespan: 60)

        XCTAssertFalse(sut.isResolved, "NOTIF-015: not resolved initially")

        hub.resolve(n, .approve)  // external resolution
        XCTAssertTrue(sut.isResolved, "NOTIF-015: external resolve propagates")
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(poster.reaction, .approve)

        // The timer was cancelled — no further resolution emissions.
        let names = NameRecorder()
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.names.append($0) }.store(in: &cancellables)
        scheduler.advance(toSeconds: 60)
        XCTAssertTrue(sut.isResolved)
        XCTAssertEqual(
            sut.expireCalls, 0,
            "NOTIF-015: an external resolve cancels the lifespan timer")
        XCTAssertEqual(
            names.names.filter { $0 == "isResolved" }.count, 0,
            "NOTIF-015: timer cancelled — no re-fire after external resolve")

        cancellables.removeAll()
        sut.dispose()
    }

    // MARK: NOTIF-016

    /// NOTIF-016 — deterministic under the injected scheduler: opacity tracks
    /// virtual time, auto-dismiss fires exactly once, and advancing far past
    /// the lifespan never double-resolves.
    func testNotif016DeterministicSingleResolution() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "tick")
        let poster = await post(hub, n)
        let sut = ExpireCountingNotificationVM(
            notification: n, hub: hub, scheduler: scheduler, lifespan: 10)

        let names = NameRecorder()
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.names.append($0) }.store(in: &cancellables)

        XCTAssertEqual(sut.opacity, 1.0, accuracy: 0.001)
        XCTAssertFalse(sut.isResolved)

        scheduler.advance(toSeconds: 5)
        XCTAssertEqual(sut.opacity, 0.5, accuracy: 0.01)
        XCTAssertFalse(sut.isResolved)

        scheduler.advance(toSeconds: 10)
        XCTAssertTrue(sut.isResolved, "NOTIF-016: auto-dismissed at lifespan")
        XCTAssertEqual(
            sut.remaining, 0, accuracy: 0.001,
            "NOTIF-016: remaining is 0 at the lifespan")
        XCTAssertEqual(
            sut.expireCalls, 1,
            "NOTIF-016: the expire hook runs exactly once at the lifespan")
        XCTAssertEqual(sut.opacity, 0.0, accuracy: 0.01)
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(poster.reaction, .approve)

        // No double-resolve: advancing far past lifespan is inert.
        scheduler.advance(toSeconds: 110)
        XCTAssertTrue(sut.isResolved)
        XCTAssertEqual(
            names.names.filter { $0 == "isResolved" }.count, 1,
            "NOTIF-016: auto-dismiss fires exactly once")
        XCTAssertEqual(
            sut.expireCalls, 1,
            "NOTIF-016: still one expire-hook call after advancing past the lifespan")

        cancellables.removeAll()
        sut.dispose()
    }

    // MARK: NOTIF-019

    /// NOTIF-019 — `remaining` and `opacity` keep their values from the first
    /// resolution or disposal (ADR-0197).
    func testNotif019RenderStateStopsAtResolutionOrDisposal() async {
        // Dismissed at 0 s, then 10 s pass.
        let schedulerA = VirtualTimeScheduler()
        let hubA = NotificationHub()
        let nA = Notif(type: .notification, message: "dismissed")
        _ = await post(hubA, nA)
        let sutA = NotificationVM(notification: nA, hub: hubA, scheduler: schedulerA, lifespan: 10)
        sutA.dismissCommand.execute()
        schedulerA.advance(by: .seconds(10))
        XCTAssertEqual(
            sutA.remaining, 10, accuracy: 0.001,
            "NOTIF-019: remaining keeps its value from dismissal")
        XCTAssertEqual(
            sutA.opacity, 1.0, accuracy: 0.001,
            "NOTIF-019: opacity keeps its value from dismissal")
        sutA.dispose()

        // Disposed at 0 s, then 10 s pass.
        let schedulerB = VirtualTimeScheduler()
        let hubB = NotificationHub()
        let nB = Notif(type: .notification, message: "disposed")
        _ = await post(hubB, nB)
        let sutB = NotificationVM(notification: nB, hub: hubB, scheduler: schedulerB, lifespan: 10)
        sutB.dispose()
        schedulerB.advance(by: .seconds(10))
        XCTAssertEqual(
            sutB.remaining, 10, accuracy: 0.001,
            "NOTIF-019: remaining keeps its value from disposal")
        XCTAssertEqual(
            sutB.opacity, 1.0, accuracy: 0.001,
            "NOTIF-019: opacity keeps its value from disposal")
        hubB.dispose()

        // 4 s pass, dismissed, then 6 s more pass.
        let schedulerC = VirtualTimeScheduler()
        let hubC = NotificationHub()
        let nC = Notif(type: .notification, message: "late dismiss")
        _ = await post(hubC, nC)
        let sutC = NotificationVM(notification: nC, hub: hubC, scheduler: schedulerC, lifespan: 10)
        schedulerC.advance(by: .seconds(4))
        sutC.dismissCommand.execute()
        schedulerC.advance(by: .seconds(6))
        XCTAssertEqual(
            sutC.remaining, 6, accuracy: 0.001,
            "NOTIF-019: remaining keeps its value from a later dismissal")
        XCTAssertEqual(
            sutC.opacity, 0.6, accuracy: 0.01,
            "NOTIF-019: opacity keeps its value from a later dismissal")
        sutC.dispose()
    }

    // MARK: NOTIF-021

    /// NOTIF-021 — at lifespan expiry the timer resolves the notification, raises
    /// `isResolved`, and completes the awaitable returned by `Post`. Swift's
    /// subscribers cannot throw, so the timeline is asserted with no failing
    /// subscriber (spec/16 §6, ADR-0257).
    func testNotif021ExpiryResolvesAndCompletesPost() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "expiry")
        let poster = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)
        let names = NameRecorder()
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.names.append($0) }.store(in: &cancellables)

        scheduler.advance(by: .seconds(10))

        XCTAssertTrue(sut.isResolved, "NOTIF-021: expiry resolves the notification")
        XCTAssertTrue(
            names.names.contains("isResolved"),
            "NOTIF-021: the isResolved change is raised at expiry")
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(
            poster.reaction, .approve,
            "NOTIF-021: the awaitable returned by Post completes with .approve")

        cancellables.removeAll()
        sut.dispose()
    }

    /// NOTIF-021 — a decay tick raises `remaining` and reschedules while
    /// `remaining` is positive, so the decay keeps running and the notification
    /// stays unresolved. The timeline has no failing handler (spec/16 §6).
    func testNotif021DecayTickKeepsRaisingRemaining() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "decay")
        _ = await post(hub, n)
        let sut = NotificationVM(
            notification: n, hub: hub, scheduler: scheduler,
            lifespan: 10, tickInterval: 1)
        let names = NameRecorder()
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.names.append($0) }.store(in: &cancellables)

        scheduler.advance(by: .seconds(1))
        XCTAssertEqual(
            names.names.filter { $0 == "remaining" }.count, 1,
            "NOTIF-021: the first decay tick raises remaining")

        scheduler.advance(by: .seconds(1))
        XCTAssertEqual(
            names.names.filter { $0 == "remaining" }.count, 2,
            "NOTIF-021: the second decay tick raises remaining")
        XCTAssertFalse(
            sut.isResolved,
            "NOTIF-021: the decay does not resolve the notification")
        XCTAssertEqual(
            sut.remaining, 8, accuracy: 0.001,
            "NOTIF-021: remaining is 8 after two seconds of a 10 s lifespan")

        cancellables.removeAll()
        sut.dispose()
    }

    /// NOTIF-021 — `dismissCommand` commits the resolved state, then raises
    /// `isResolved`, then `remaining` and `opacity`. Swift's hub resolve cannot
    /// throw, so only the order is asserted (spec/16 §6).
    func testNotif021DismissRaisesIsResolvedThenTheOtherChanges() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "dismiss order")
        let poster = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)
        let names = NameRecorder()
        var resolvedWhenRaised: [Bool] = []
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged
            .sink { name in
                names.names.append(name)
                if name == "isResolved" { resolvedWhenRaised.append(sut.isResolved) }
            }
            .store(in: &cancellables)

        sut.dismissCommand.execute()

        XCTAssertEqual(
            names.names, ["isResolved", "remaining", "opacity"],
            "NOTIF-021: IsResolved is raised first, then remaining and opacity")
        XCTAssertEqual(
            resolvedWhenRaised, [true],
            "NOTIF-021: the resolved state is committed before IsResolved is raised")
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(
            poster.reaction, .approve,
            "NOTIF-021: dismiss resolves the hub with .approve")

        cancellables.removeAll()
        sut.dispose()
    }

    // MARK: NOTIF-025

    /// NOTIF-025 — `propertyChanged` sends `isResolved`, `remaining`, `opacity` on the first
    /// resolution and `remaining`, `opacity` on each decay tick; no tick interval sends no tick
    /// change; a VM built after the hub resolved its notification reports `isResolved` false and
    /// resolves at expiry.
    func testNotif025ChangeStreamTickIntervalAndLateConstruction() async {
        var sinks = Set<AnyCancellable>()

        // First resolution: the names come in this order.
        let resolveHub = NotificationHub()
        let resolving = Notif(type: .notification, message: "resolve")
        let resolvePoster = await post(resolveHub, resolving)
        let resolveVM = NotificationVM(
            notification: resolving, hub: resolveHub,
            scheduler: VirtualTimeScheduler(), lifespan: 10)
        let resolveNames = NameRecorder()
        resolveVM.propertyChanged.sink { resolveNames.names.append($0) }.store(in: &sinks)

        resolveVM.dismissCommand.execute()

        XCTAssertEqual(
            resolveNames.names, ["isResolved", "remaining", "opacity"],
            "NOTIF-025: the first resolution sends isResolved, remaining, opacity")
        await fulfillment(of: [resolvePoster.resolved], timeout: hangGuard)
        XCTAssertEqual(
            resolvePoster.reaction, .approve,
            "NOTIF-025: the dismissal resolved the hub with .approve")
        resolveVM.dispose()

        // Each decay tick: remaining, then opacity.
        let tickScheduler = VirtualTimeScheduler()
        let tickHub = NotificationHub()
        let ticking = Notif(type: .notification, message: "tick")
        _ = await post(tickHub, ticking)
        let tickVM = NotificationVM(
            notification: ticking, hub: tickHub,
            scheduler: tickScheduler, lifespan: 10, tickInterval: 1)
        let tickNames = NameRecorder()
        tickVM.propertyChanged.sink { tickNames.names.append($0) }.store(in: &sinks)

        tickScheduler.advance(by: .seconds(1))
        XCTAssertEqual(
            tickNames.names, ["remaining", "opacity"],
            "NOTIF-025: the first decay tick sends remaining, then opacity")
        tickScheduler.advance(by: .seconds(1))
        tickScheduler.advance(by: .seconds(1))
        XCTAssertEqual(
            tickNames.names,
            ["remaining", "opacity", "remaining", "opacity", "remaining", "opacity"],
            "NOTIF-025: each later decay tick sends remaining, then opacity")
        tickVM.dispose()

        // No tick interval (the default): no change before the resolution.
        let pollScheduler = VirtualTimeScheduler()
        let pollHub = NotificationHub()
        let polling = Notif(type: .notification, message: "poll")
        _ = await post(pollHub, polling)
        let pollVM = NotificationVM(
            notification: polling, hub: pollHub,
            scheduler: pollScheduler, lifespan: 10)
        let pollNames = NameRecorder()
        pollVM.propertyChanged.sink { pollNames.names.append($0) }.store(in: &sinks)

        pollScheduler.advance(toSeconds: 3)
        XCTAssertEqual(
            pollNames.names, [],
            "NOTIF-025: no tick interval sends no tick change")
        pollVM.dispose()

        // Late construction: the hub resolved the notification before the VM was built.
        let lateHub = NotificationHub()
        let late = Notif(type: .notification, message: "late")
        let latePoster = await post(lateHub, late)
        lateHub.resolve(late, .approve)
        await fulfillment(of: [latePoster.resolved], timeout: hangGuard)
        let lateScheduler = VirtualTimeScheduler()
        let lateVM = NotificationVM(
            notification: late, hub: lateHub,
            scheduler: lateScheduler, lifespan: 10)

        XCTAssertFalse(
            lateVM.isResolved,
            "NOTIF-025: a VM built after the hub resolved reports isResolved false")
        lateScheduler.advance(toSeconds: 10)
        XCTAssertTrue(
            lateVM.isResolved,
            "NOTIF-025: the late VM resolves at expiry")
        lateVM.dispose()

        sinks.removeAll()
    }

    // MARK: NOTIF-026

    /// NOTIF-026 — a no-expiry NotificationVM never auto-dismisses and keeps full opacity.
    func testNotif026NoExpiryNeverAutoDismissesAndKeepsFullOpacity() async {
        // Dismissed: still pending at 120 s, then resolved with the lifespan kept.
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "sticky")
        let poster = await post(hub, n)
        let sut = NotificationVM.withoutExpiry(notification: n, hub: hub, scheduler: scheduler)

        scheduler.advance(toSeconds: 120)
        XCTAssertNil(poster.reaction, "NOTIF-026: the notification is still pending at 120 s")
        XCTAssertFalse(sut.isResolved, "NOTIF-026: not resolved at 120 s")
        XCTAssertEqual(
            sut.remaining, 60, accuracy: 0.001,
            "NOTIF-026: remaining equals the 60 s lifespan at 120 s")
        XCTAssertEqual(
            sut.opacity, 1.0, accuracy: 0.001,
            "NOTIF-026: opacity is 1.0 at 120 s")

        sut.dismissCommand.execute()
        await fulfillment(of: [poster.resolved], timeout: hangGuard)
        XCTAssertEqual(
            poster.reaction, .approve,
            "NOTIF-026: the dismissal resolved the hub with .approve")
        XCTAssertTrue(sut.isResolved, "NOTIF-026: resolved after DismissCommand")
        XCTAssertEqual(
            sut.remaining, 60, accuracy: 0.001,
            "NOTIF-026: remaining keeps the lifespan after resolution")
        XCTAssertEqual(
            sut.opacity, 1.0, accuracy: 0.001,
            "NOTIF-026: opacity keeps 1.0 after resolution")
        sut.dispose()

        // Disposed: pending at 120 s, and opacity stays 1.0 after disposal.
        let disposedScheduler = VirtualTimeScheduler()
        let disposedHub = NotificationHub()
        let disposedNotification = Notif(type: .notification, message: "sticky disposed")
        let disposedPoster = await post(disposedHub, disposedNotification)
        let disposedVM = NotificationVM.withoutExpiry(
            notification: disposedNotification, hub: disposedHub, scheduler: disposedScheduler)
        disposedVM.dispose()
        disposedScheduler.advance(toSeconds: 120)
        XCTAssertNil(
            disposedPoster.reaction,
            "NOTIF-026: disposal leaves the notification pending")
        XCTAssertEqual(
            disposedVM.remaining, 60, accuracy: 0.001,
            "NOTIF-026: remaining equals the lifespan after disposal")
        XCTAssertEqual(
            disposedVM.opacity, 1.0, accuracy: 0.001,
            "NOTIF-026: opacity is 1.0 after disposal")
        disposedHub.dispose()
    }

    /// An approved `ConfirmationVM` keeps the opacity it had at approval.
    func testConfirmationApprovalKeepsOpacity() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .confirmation, message: "confirm?")
        _ = await post(hub, n)
        let sut = ConfirmationVM(notification: n, hub: hub, scheduler: scheduler)

        scheduler.advance(by: .seconds(60))
        sut.approveCommand.execute()
        scheduler.advance(by: .seconds(240))

        XCTAssertEqual(sut.remaining, 240, accuracy: 0.001)
        XCTAssertEqual(sut.opacity, 0.8, accuracy: 0.001)
        sut.dispose()
    }

    /// An observed hub resolution keeps the remaining time it had then.
    func testExternalResolveKeepsRemaining() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "hub resolves")
        _ = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)

        scheduler.advance(by: .seconds(3))
        hub.resolve(n, .approve)
        XCTAssertTrue(sut.isResolved)
        scheduler.advance(by: .seconds(5))

        XCTAssertEqual(sut.remaining, 7, accuracy: 0.001)
        XCTAssertEqual(sut.opacity, 0.7, accuracy: 0.001)
        sut.dispose()
    }

    /// Auto-dismiss keeps exactly 0 even when the clock at expiry reads a
    /// little before `start + lifespan`. Here `(0.7 + 0.1) - 0.7` rounds
    /// below 0.1 in `Double` (ADR-0197).
    func testAutoDismissKeepsZeroWhenTheClockReadsBeforeExpiry() async {
        let scheduler = VirtualTimeScheduler(now: 0.7)
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "early")
        _ = await post(hub, n)
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 0.1)

        scheduler.advance(by: .seconds(0.1))

        XCTAssertTrue(sut.isResolved)
        XCTAssertEqual(sut.remaining, 0)
        XCTAssertEqual(sut.opacity, 0)
        sut.dispose()
    }

    /// A `NotificationVM` over a disposed hub constructs normally, and
    /// `dismiss` resolves the VM without changing the hub (ADR-0197).
    func testVMOverDisposedHubConstructsAndDismisses() {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        hub.dispose()
        let n = Notif(type: .notification, message: "after dispose")

        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler, lifespan: 10)
        XCTAssertFalse(sut.isResolved)

        sut.dismissCommand.execute()
        XCTAssertTrue(sut.isResolved)

        var values: [[Notif]] = []
        var completions = 0
        let cancellable = hub.pending.sink(
            receiveCompletion: { _ in completions += 1 },
            receiveValue: { values.append($0) }
        )
        XCTAssertTrue(values.isEmpty, "a disposed hub sends no pending value")
        XCTAssertEqual(completions, 1)
        cancellable.cancel()
        sut.dispose()
    }

    // MARK: Dispose order (#753)

    /// A command observer that runs while `dispose()` disposes the commands
    /// cannot resolve the hub: the VM is marked disposed first.
    func testConfirmationCommandObserverCannotResolveDuringDispose() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .confirmation, message: "confirm?")
        let poster = await post(hub, n)
        let sut = ConfirmationVM(notification: n, hub: hub, scheduler: scheduler)
        var approveChanges = 0
        var approveCompletions = 0
        var rejectCompletions = 0
        var cancellables = Set<AnyCancellable>()
        sut.approveCommand.canExecuteChanged
            .sink(
                receiveCompletion: { _ in approveCompletions += 1 },
                receiveValue: {
                    approveChanges += 1
                    sut.rejectCommand.execute()
                }
            )
            .store(in: &cancellables)
        sut.rejectCommand.canExecuteChanged
            .sink(receiveCompletion: { _ in rejectCompletions += 1 }, receiveValue: {})
            .store(in: &cancellables)

        poster.resolved.isInverted = true
        sut.dispose()
        sut.dispose()

        XCTAssertFalse(sut.isResolved, "a disposed ConfirmationVM must not resolve")
        await fulfillment(of: [poster.resolved], timeout: 0.3)
        XCTAssertNil(poster.reaction)
        XCTAssertEqual(approveChanges, 1)
        XCTAssertEqual(approveCompletions, 1)
        XCTAssertEqual(rejectCompletions, 1)
        hub.dispose()
    }

    // MARK: NOTIF-018

    /// NOTIF-018 — every command of a disposing ConfirmationVM reports
    /// `canExecute() == false` inside the disposal notifications, and a
    /// handler that executes `rejectCommand` there cannot resolve the hub.
    func testNotif018ConfirmationCommandsReportFalseDuringDispose() async {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .confirmation, message: "confirm?")
        let poster = await post(hub, n)
        let pending = PendingRecorder()
        var cancellables = Set<AnyCancellable>()
        hub.pending.sink { pending.last = $0 }.store(in: &cancellables)
        let sut = ConfirmationVM(notification: n, hub: hub, scheduler: scheduler)

        var handlerRuns = 0
        var reads: [Bool] = []
        let commands = [sut.dismissCommand, sut.approveCommand, sut.rejectCommand]
        for command in commands {
            command.canExecuteChanged
                .sink {
                    handlerRuns += 1
                    reads.append(contentsOf: commands.map { $0.canExecute() })
                    sut.rejectCommand.execute()
                }
                .store(in: &cancellables)
        }

        poster.resolved.isInverted = true
        sut.dispose()

        XCTAssertGreaterThanOrEqual(handlerRuns, 1, "NOTIF-018: the handlers ran")
        XCTAssertFalse(reads.isEmpty)
        XCTAssertEqual(reads.filter { $0 }, [], "NOTIF-018: every read returned false")
        XCTAssertFalse(sut.isResolved)
        XCTAssertTrue(pending.last.contains { $0 === n }, "NOTIF-018: still pending")

        let runsAfterFirstDispose = handlerRuns
        sut.dispose()
        XCTAssertEqual(handlerRuns, runsAfterFirstDispose, "NOTIF-018: no handler runs again")
        XCTAssertTrue(pending.last.contains { $0 === n })

        await fulfillment(of: [poster.resolved], timeout: 0.3)
        XCTAssertNil(poster.reaction, "NOTIF-018: the posted awaitable has not resolved")
        cancellables.removeAll()
        hub.dispose()
    }

    /// NOTIF-018 — a disposing NotificationVM's `dismissCommand` reports
    /// `canExecute() == false` inside its disposal notification.
    func testNotif018DismissCommandReportsFalseDuringDispose() {
        let scheduler = VirtualTimeScheduler()
        let hub = NotificationHub()
        let n = Notif(type: .notification, message: "info")
        let sut = NotificationVM(notification: n, hub: hub, scheduler: scheduler)
        var reads: [Bool] = []
        var cancellables = Set<AnyCancellable>()
        sut.dismissCommand.canExecuteChanged
            .sink { reads.append(sut.dismissCommand.canExecute()) }
            .store(in: &cancellables)

        sut.dispose()

        XCTAssertFalse(reads.isEmpty, "NOTIF-018: the handler ran")
        XCTAssertEqual(reads.filter { $0 }, [], "NOTIF-018: every read returned false")
        cancellables.removeAll()
        hub.dispose()
    }
}
