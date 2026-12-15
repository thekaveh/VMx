import Combine
//
// Null-object service variants — NULL-001..003 (spec/03-messages.md §6,
// spec/11-threading.md §5). Ports langs/typescript/tests/conformance/nullServices.test.ts.
//
import XCTest

@testable import VMx

final class NullServicesTests: XCTestCase {

    /// NULL-001 — NullMessageHub.send is a no-op and `messages` is an empty
    /// stream that completes immediately on subscribe, emitting zero values.
    func testNull001NullMessageHubIsInert() {
        let hub = NullMessageHub.shared
        var values = 0
        var completed = false
        let c = hub.messages.sink(
            receiveCompletion: { _ in completed = true },
            receiveValue: { _ in values += 1 })
        hub.send(PropertyChangedMessage(sender: NSObject(), senderName: "x", propertyName: "y"))
        var bodyRan = false
        XCTAssertNoThrow(
            try hub.batch {
                bodyRan = true
                hub.send(
                    PropertyChangedMessage(sender: NSObject(), senderName: "x", propertyName: "z"))
            })
        XCTAssertEqual(values, 0)
        XCTAssertTrue(completed, "empty stream completes immediately on subscribe")
        XCTAssertTrue(bodyRan, "a null transaction still executes its body")
        c.cancel()
    }

    /// NULL-002 — NullDispatcher schedules both foreground and background work
    /// synchronously on the calling thread; work runs inline before schedule returns.
    func testNull002NullDispatcherRunsInline() {
        let d = NullDispatcher.shared
        var order: [String] = []
        d.scheduleForeground { order.append("fg") }
        order.append("after-fg")
        d.scheduleBackground { order.append("bg") }
        order.append("after-bg")
        XCTAssertEqual(order, ["fg", "after-fg", "bg", "after-bg"])
    }

    /// NULL-003 — null variants satisfy their contracts (operations total, never
    /// raise) and are reachable as singletons typed by their protocols.
    func testNull003NullVariantsSatisfyContracts() {
        let hub: any MessageHubProtocol = NullMessageHub.shared
        let disp: any Dispatcher = NullDispatcher.shared
        // `shared` is a singleton: two independent reads are identical.
        XCTAssertTrue(hub as AnyObject === NullMessageHub.shared)
        XCTAssertTrue(disp as AnyObject === NullDispatcher.shared)
        hub.send(PropertyChangedMessage(sender: NSObject(), senderName: "a", propertyName: "b"))
        disp.scheduleForeground {}
        disp.scheduleBackground {}
        // reaching here without trap/throw is the contract
    }

    /// The deprecated INSTANCE alias returns the shared instance (#1948).
    func testInstanceAliasIsShared() {
        XCTAssertTrue(NullMessageHub.shared === NullMessageHub.INSTANCE)
        XCTAssertTrue(NullDispatcher.shared === NullDispatcher.INSTANCE)
        XCTAssertTrue(ImmediateDispatcher.shared === ImmediateDispatcher.INSTANCE)
        XCTAssertTrue(NullDialogService.shared === NullDialogService.INSTANCE)
        XCTAssertTrue(NullLocalizer.shared === NullLocalizer.INSTANCE)
        XCTAssertTrue(NullNotificationHub.shared === NullNotificationHub.INSTANCE)
    }
}
