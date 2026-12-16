import XCTest

@testable import VMx

/// `ManualDispatcher` queue counts (#1670): each queue reports the closures
/// waiting for its flush, and a flush drains work scheduled while it runs.
final class ManualDispatcherQueueCountTests: XCTestCase {

    func testCountsQueuedWorkPerQueueUntilFlush() {
        let dispatcher = ManualDispatcher()
        dispatcher.scheduleForeground {}
        dispatcher.scheduleForeground {}
        dispatcher.scheduleBackground {}

        XCTAssertEqual(dispatcher.foregroundQueuedCount, 2)
        XCTAssertEqual(dispatcher.backgroundQueuedCount, 1)
        XCTAssertEqual(dispatcher.queuedCount, 3)

        dispatcher.flushForeground()
        XCTAssertEqual(dispatcher.foregroundQueuedCount, 0)
        XCTAssertEqual(dispatcher.backgroundQueuedCount, 1)
        XCTAssertEqual(dispatcher.queuedCount, 1)

        dispatcher.flushBackground()
        XCTAssertEqual(dispatcher.queuedCount, 0)
    }

    func testFlushDrainsWorkScheduledWhileFlushing() {
        let dispatcher = ManualDispatcher()
        var ran = 0
        dispatcher.scheduleForeground {
            ran += 1
            dispatcher.scheduleForeground { ran += 1 }
        }

        dispatcher.flushForeground()

        XCTAssertEqual(ran, 2)
        XCTAssertEqual(dispatcher.foregroundQueuedCount, 0)
    }
}
