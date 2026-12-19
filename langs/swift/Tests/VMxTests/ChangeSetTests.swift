import Combine
//
// ChangeSetTests.swift — COL-088..COL-092.
//
// See spec/21-collections.md §10, spec/12-conformance.md and ADR-0309.
//
import XCTest

@testable import VMx

final class ChangeSetTests: XCTestCase {

    /// COL-088 — change-set marks coalesce per key
    func testCol088MarksCoalescePerKey() {
        let set = ChangeSet<String>()
        set.markAdded("a")
        set.markChanged("a")
        set.markAdded("b")
        set.markRemoved("b")
        set.markRemoved("c")
        set.markAdded("c")
        set.markChanged("d")
        set.markRemoved("d")
        set.markRemoved("e")
        set.markChanged("e")
        set.markChanged("f")
        set.markAdded("f")
        set.markAdded("b")

        XCTAssertEqual(set.count, 6)
        XCTAssertEqual(
            set.take(),
            ChangeSetDiff(added: ["a", "b"], changed: ["c", "f"], removed: ["d", "e"])
        )
    }

    /// COL-089 — `Take` returns the set's order and empties the set
    func testCol089TakeReturnsSetOrderAndEmptiesTheSet() {
        let set = ChangeSet<String>()
        set.markChanged("x")
        set.markChanged("y")
        set.markChanged("z")
        set.markRemoved("x")

        let first = set.take()
        XCTAssertEqual(first, ChangeSetDiff(added: [], changed: ["y", "z"], removed: ["x"]))
        XCTAssertTrue(set.isEmpty)

        XCTAssertEqual(set.take(), ChangeSetDiff(added: [], changed: [], removed: []))
    }

    /// COL-090 — `Pending` emits once per empty-to-non-empty mark
    func testCol090PendingEmitsOncePerEmptyToNonEmptyMark() {
        let set = ChangeSet<Int>()
        var cancellables = Set<AnyCancellable>()
        var emissions = 0
        set.pending
            .sink { emissions += 1 }
            .store(in: &cancellables)

        set.markChanged(1)
        set.markChanged(2)
        set.markChanged(1)
        _ = set.take()
        set.markChanged(3)
        XCTAssertEqual(emissions, 2)

        var lateEmissions = 0
        set.pending
            .sink { lateEmissions += 1 }
            .store(in: &cancellables)
        XCTAssertEqual(lateEmissions, 0)
    }

    /// COL-091 — a mark made during a flush belongs to the next take
    func testCol091MarkMadeDuringFlushBelongsToNextTake() {
        let set = ChangeSet<String>()
        var cancellables = Set<AnyCancellable>()
        var takes: [ChangeSetDiff<String>] = []
        var marked = false
        set.pending
            .sink {
                takes.append(set.take())
                if !marked {
                    marked = true
                    set.markChanged("b")
                }
            }
            .store(in: &cancellables)

        set.markChanged("a")

        XCTAssertEqual(
            takes,
            [
                ChangeSetDiff(added: [], changed: ["a"], removed: []),
                ChangeSetDiff(added: [], changed: ["b"], removed: []),
            ]
        )
    }

    /// COL-092 — disposal clears the set and completes `Pending`
    func testCol092DisposalClearsSetAndCompletesPending() {
        let set = ChangeSet<String>()
        var cancellables = Set<AnyCancellable>()
        var values = 0
        var completions = 0
        set.pending
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { values += 1 }
            )
            .store(in: &cancellables)

        set.markChanged("a")
        XCTAssertEqual(values, 1)

        set.dispose()
        set.dispose()
        set.markChanged("b")

        XCTAssertEqual(completions, 1)
        XCTAssertEqual(values, 1)
        XCTAssertEqual(set.count, 0)
        XCTAssertEqual(set.take(), ChangeSetDiff(added: [], changed: [], removed: []))
    }

    // Unit test for the ticket's threading rule. It is not a conformance ID.
    func testFourThreadsMarkingOneThousandKeysEachReachOneTake() {
        let set = ChangeSet<Int>()
        DispatchQueue.concurrentPerform(iterations: 4) { thread in
            for index in 0..<1000 {
                set.markChanged(thread * 1000 + index)
            }
        }

        XCTAssertEqual(set.count, 4000)
        let diff = set.take()
        XCTAssertEqual(diff.changed.count, 4000)
        XCTAssertEqual(Set(diff.changed).count, 4000)
        XCTAssertTrue(set.isEmpty)
    }

    /// COL-098 — a ChangeSet or SelectionSet subscriber does not stop the others. Swift
    /// subscribers cannot fail, so every subscriber receives each signal and value.
    func testCol098EverySubscriberReceivesEachSignalAndValue() {
        let changes = ChangeSet<Int>()
        var a = 0
        var b = 0
        let subscriptionA = changes.pending.sink { a += 1 }
        let subscriptionB = changes.pending.sink { b += 1 }
        changes.markAdded(1)
        _ = changes.take()
        changes.markAdded(2)
        XCTAssertEqual(a, 2)
        XCTAssertEqual(b, 2)

        let selection = SelectionSet<Int>()
        var c = 0
        var d = 0
        let subscriptionC = selection.changed.sink { _ in c += 1 }
        let subscriptionD = selection.changed.sink { _ in d += 1 }
        _ = selection.add(1)
        _ = selection.add(2)
        XCTAssertEqual(c, 2)
        XCTAssertEqual(d, 2)
        for subscription in [subscriptionA, subscriptionB, subscriptionC, subscriptionD] {
            subscription.cancel()
        }
    }
}
