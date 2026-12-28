import Combine
import XCTest

@testable import VMx

final class DerivedPropertyNestedOrderTests: XCTestCase {
    /// DPROP-021 — `valueChanged` delivers the values in order to every subscriber.
    func testDprop021ValueChangedDeliversTheValuesInOrderToEverySubscriber() throws {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 }
        var first: [Int] = []
        var second: [Int] = []
        let a = dp.valueChanged.sink {
            first.append($0)
            if $0 == 2 { source.send(3) }
        }
        let b = dp.valueChanged.sink { second.append($0) }

        source.send(2)

        XCTAssertEqual(first, [2, 3])
        XCTAssertEqual(second, [2, 3])
        XCTAssertEqual(try dp.value, 3)
        withExtendedLifetime((a, b)) {}
    }

    /// DPROP-021 — disposal inside a delivery drops the waiting change.
    func testDprop021DisposalInsideADeliveryDropsTheWaitingChange() {
        let source = CurrentValueSubject<Int, Never>(1)
        let dp = DerivedProperty<Int>.from(source.eraseToAnyPublisher()) { $0 }
        var second: [Int] = []
        var completions = 0
        let a = dp.valueChanged.sink {
            if $0 == 2 {
                source.send(3)
                dp.dispose()
            }
        }
        let b = dp.valueChanged.sink(
            receiveCompletion: { _ in completions += 1 },
            receiveValue: { second.append($0) })

        source.send(2)

        // Disposal completes the stream at once, so the current value does not reach the
        // later subscriber, and the waiting change 3 is dropped (ADR-0474 §2).
        XCTAssertFalse(second.contains(3))
        XCTAssertEqual(completions, 1)
        withExtendedLifetime((a, b)) {}
    }
}
