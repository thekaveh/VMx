//
// DelayedTaskCancelReleaseTests.swift — a cancelled delayed action releases its
// captures before its due time (SW-3, issue #2324).
//
// See spec/11-threading.md §6.3 and ADR-0219. Cancelling changes when captures
// are released, never whether the action runs.
//
import Combine
import XCTest

@testable import VMx

private final class CaptureBox {}

/// Observes a captured object through a weak reference, so a test can see
/// whether the scheduler still keeps it alive.
private final class CaptureProbe {
    weak var box: CaptureBox?
}

private final class FiredFlag {
    private let lock = NSLock()
    private var storage = false

    func set() {
        lock.lock()
        storage = true
        lock.unlock()
    }

    var value: Bool {
        lock.lock()
        defer { lock.unlock() }
        return storage
    }
}

final class DelayedTaskCancelReleaseTests: XCTestCase {

    /// Arms an action on `scheduler` that captures a fresh box. The action is
    /// the box's only strong owner, so the probe sees the box go away when the
    /// scheduler drops the action.
    private func armVirtual(
        _ scheduler: VirtualTimeScheduler,
        probe: CaptureProbe,
        delay: Double,
        fired: FiredFlag
    ) -> AnyCancellable {
        let box = CaptureBox()
        probe.box = box
        return scheduler.schedule(at: scheduler.now.advanced(by: .seconds(delay))) {
            _ = box
            fired.set()
        }
    }

    func testCancelledVirtualActionReleasesCapturesBeforeDueTime() {
        let scheduler = VirtualTimeScheduler()
        let probe = CaptureProbe()
        let token = armVirtual(scheduler, probe: probe, delay: 3600, fired: FiredFlag())

        token.cancel()

        XCTAssertNil(probe.box, "a cancelled action must not keep its captures alive")
    }

    func testCancelledVirtualActionDoesNotRunAfterDueTime() {
        let scheduler = VirtualTimeScheduler()
        let probe = CaptureProbe()
        let fired = FiredFlag()
        let token = armVirtual(scheduler, probe: probe, delay: 3600, fired: fired)

        token.cancel()
        scheduler.advance(to: scheduler.now.advanced(by: .seconds(7200)))

        XCTAssertFalse(fired.value)
    }

    func testUncancelledVirtualActionRunsAtDueTime() {
        let scheduler = VirtualTimeScheduler()
        let probe = CaptureProbe()
        let fired = FiredFlag()
        // Releasing the token cancels the action, so keep it until the end.
        let token = armVirtual(scheduler, probe: probe, delay: 5, fired: fired)

        scheduler.advance(to: scheduler.now.advanced(by: .seconds(4)))
        XCTAssertFalse(fired.value)

        scheduler.advance(to: scheduler.now.advanced(by: .seconds(2)))
        XCTAssertTrue(fired.value)
        withExtendedLifetime(token) {}
    }

    /// Schedules an action on `task` that captures a fresh box, as
    /// `armVirtual` does for a scheduler token.
    private func armTask(_ task: DelayedTask, probe: CaptureProbe, fired: FiredFlag) {
        let box = CaptureBox()
        probe.box = box
        task.schedule(after: 3600) {
            _ = box
            fired.set()
        }
    }

    func testDelayedTaskCancelOverVirtualSchedulerReleasesCaptures() {
        let scheduler = VirtualTimeScheduler()
        let task = DelayedTask(scheduler: scheduler)
        let probe = CaptureProbe()
        let fired = FiredFlag()
        armTask(task, probe: probe, fired: fired)

        task.cancel()
        XCTAssertNil(probe.box, "a cancelled action must not keep its captures alive")

        scheduler.advance(to: scheduler.now.advanced(by: .seconds(7200)))
        XCTAssertFalse(fired.value)
    }

    func testDelayedTaskCancelOverMainQueueReleasesCaptures() {
        // The main run loop does not reach the one-hour due time during the
        // test, so the only question is whether cancel releases the captures.
        let task = DelayedTask(scheduler: DispatchQueue.main)
        let probe = CaptureProbe()
        armTask(task, probe: probe, fired: FiredFlag())

        task.cancel()

        XCTAssertNil(probe.box, "a cancelled main-queue action must not keep its captures alive")
    }
}
