//
// ReadOnlyListConstructionTests.swift — COL-093 coverage.
//
// Claimed IDs: COL-093.
//
// A consumer constructs a `ReadOnlyObservableList` over a list it owns through
// the public initializer (spec/21-collections.md §3.7, ADR-0313, #1861). This
// file imports VMx without `@testable`, so it compiles only if the initializer
// and the members it uses are public.
//
import Combine
import XCTest
import VMx

final class ReadOnlyListConstructionTests: XCTestCase {

    /// COL-093 — a consumer wraps its own list in a read-only facade
    func testCOL093ConsumerWrapsItsOwnList() {
        let list = ObservableList<String>()
        list.append("a")
        let view = ReadOnlyObservableList(list)
        var seen: [(String, Int)] = []
        let sub = view.itemAdded.sink { seen.append(($0.item, $0.index)) }

        list.append("b")
        sub.cancel()

        XCTAssertEqual(seen.count, 1)
        XCTAssertEqual(seen[0].0, "b")
        XCTAssertEqual(seen[0].1, 1)
        XCTAssertEqual(view.count, 2)
    }
}
