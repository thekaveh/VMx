import Combine
import XCTest

@testable import VMx

final class DiscriminatorVMNestedOrderTests: XCTestCase {
    /// DISC-011 — `activeChanged` delivers the keys in order to every subscriber.
    func testDisc011ActiveChangedDeliversTheKeysInOrderToEverySubscriber() {
        let sut = DiscriminatorVM(initial: "a")
        var first: [String] = []
        var second: [String] = []
        let a = sut.activeChanged.sink { key in
            first.append(key)
            if key == "b" { sut.setActiveKey("c") }
        }
        let b = sut.activeChanged.sink { second.append($0) }

        sut.setActiveKey("b")

        XCTAssertEqual(first, ["b", "c"])
        XCTAssertEqual(second, ["b", "c"])
        XCTAssertEqual(sut.activeKey, "c")
        withExtendedLifetime((a, b)) {}
    }

    /// DISC-011 — disposal inside a delivery drops the waiting key.
    func testDisc011DisposalInsideADeliveryDropsTheWaitingKey() {
        let sut = DiscriminatorVM(initial: "a")
        var second: [String] = []
        var completions = 0
        let a = sut.activeChanged.sink { key in
            if key == "b" {
                sut.setActiveKey("c")
                sut.dispose()
            }
        }
        let b = sut.activeChanged.sink(
            receiveCompletion: { _ in completions += 1 },
            receiveValue: { second.append($0) })

        sut.setActiveKey("b")

        // Disposal completes the stream at once, so the current key does not reach the
        // later subscriber, and the waiting key "c" is dropped (ADR-0474 §2).
        XCTAssertFalse(second.contains("c"))
        XCTAssertEqual(completions, 1)
        withExtendedLifetime((a, b)) {}
    }
}
