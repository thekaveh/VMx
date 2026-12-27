//
// SelectionSetTests.swift — COL-095..COL-097.
//
// See spec/21-collections.md §11, spec/12-conformance.md and ADR-0324.
//
import Combine
import XCTest

@testable import VMx

final class SelectionSetTests: XCTestCase {

    /// COL-095 — each selection-set operation emits once, and nothing when unchanged
    func testCol095EachOperationEmitsOnceAndNothingWhenUnchanged() {
        let set = SelectionSet<String>()
        var cancellables = Set<AnyCancellable>()
        var received: [[String]] = []
        set.changed
            .sink { received.append($0) }
            .store(in: &cancellables)

        let firstAdd = set.add("a")
        let repeatedAdd = set.add("a")
        let toggledOn = set.toggle("b")
        let toggledOff = set.toggle("a")
        set.addRange(["c", "b", "d"])
        set.addRange(["c"])
        set.replace(["d", "c", "d"])
        set.replace(["d", "c"])
        set.retain { $0 != "c" }
        set.retain { _ in true }
        set.clear()
        set.clear()

        XCTAssertEqual(
            received,
            [["a"], ["a", "b"], ["b"], ["b", "c", "d"], ["d", "c"], ["d"], []]
        )
        XCTAssertEqual([firstAdd, repeatedAdd], [true, false])
        XCTAssertEqual([toggledOn, toggledOff], [true, false])
        XCTAssertEqual(set.items, [])
        XCTAssertEqual(set.count, 0)
        for key in ["a", "b", "c", "d"] {
            XCTAssertFalse(set.contains(key))
        }
    }

    /// COL-096 — a change made during delivery reaches every subscriber in order
    func testCol096ChangeMadeDuringDeliveryReachesEverySubscriberInOrder() {
        let set = SelectionSet<Int>()
        var cancellables = Set<AnyCancellable>()
        var first: [[Int]] = []
        var second: [[Int]] = []
        set.changed
            .sink { items in
                first.append(items)
                if items == [1] {
                    set.add(2)
                }
            }
            .store(in: &cancellables)
        set.changed
            .sink { second.append($0) }
            .store(in: &cancellables)

        set.add(1)

        XCTAssertEqual(first, [[1], [1, 2]])
        XCTAssertEqual(second, [[1], [1, 2]])
    }

    /// COL-097 — disposal empties the set and completes `changed`
    func testCol097DisposalEmptiesSetAndCompletesChanged() {
        let set = SelectionSet<Int>()
        var cancellables = Set<AnyCancellable>()
        var values: [[Int]] = []
        var completions = 0
        set.changed
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { values.append($0) }
            )
            .store(in: &cancellables)

        XCTAssertTrue(set.add(1))
        set.dispose()
        set.dispose()
        let addAfterDispose = set.add(2)

        XCTAssertEqual(completions, 1)
        XCTAssertEqual(values, [[1]])
        XCTAssertFalse(addAfterDispose)
        XCTAssertEqual(set.items, [])
        XCTAssertEqual(set.count, 0)
        XCTAssertFalse(set.contains(1))
    }
}
