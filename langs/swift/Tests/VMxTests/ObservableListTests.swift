import Combine
//
// ObservableListTests.swift — conformance tests for ObservableList<T>.
//
// Claimed IDs: COL-005, COL-006, COL-007, COL-008, COL-009, COL-023, COL-082, COL-083.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import XCTest

@testable import VMx

final class ObservableListTests: XCTestCase {

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    // ── COL-005 ──────────────────────────────────────────────────────────────

    /// COL-005 — ObservableList ItemAdded emits (item, index) on append.
    func testCol005AppendEmitsItemAddedWithCorrectPayload() {
        let sut = ObservableList<String>()
        sut.append("a")  // pre-populate so index is predictable

        var received: [ItemAddedEvent<String>] = []
        sut.itemAdded
            .sink { received.append($0) }
            .store(in: &cancellables)

        sut.append("b")

        XCTAssertEqual(received.count, 1)
        XCTAssertEqual(received[0].item, "b")
        XCTAssertEqual(received[0].index, 1)
    }

    // ── COL-006 ──────────────────────────────────────────────────────────────

    /// COL-006 — ObservableList ItemRemoved emits (item, indexBeforeRemoval) on removeAt.
    func testCol006RemoveAtEmitsItemRemovedWithIndexBeforeRemoval() {
        let sut = ObservableList<String>()
        sut.append("x")
        sut.append("y")
        sut.append("z")

        var received: [ItemRemovedEvent<String>] = []
        sut.itemRemoved
            .sink { received.append($0) }
            .store(in: &cancellables)

        sut.removeAt(1)  // remove "y" at index 1

        XCTAssertEqual(received.count, 1)
        XCTAssertEqual(received[0].item, "y")
        XCTAssertEqual(received[0].index, 1)  // index before removal
    }

    /// remove(_:) removes the first occurrence by value (Equatable convenience,
    /// spec/21 §3.1): emits itemRemoved with the index-before-removal and returns
    /// whether the item was found.
    func testRemoveByValueEmitsAndReturnsFound() {
        let sut = ObservableList<String>()
        sut.append("x")
        sut.append("y")
        sut.append("z")

        var received: [ItemRemovedEvent<String>] = []
        sut.itemRemoved.sink { received.append($0) }.store(in: &cancellables)

        XCTAssertTrue(sut.remove("y"))
        XCTAssertEqual(sut.toArray(), ["x", "z"])
        XCTAssertEqual(received.count, 1)
        XCTAssertEqual(received[0].item, "y")
        XCTAssertEqual(received[0].index, 1)

        XCTAssertFalse(sut.remove("absent"))  // not found -> false, no further event
        XCTAssertEqual(received.count, 1)
    }

    // ── COL-007 ──────────────────────────────────────────────────────────────

    /// COL-007 — ObservableList ItemReplaced emits (newItem, oldItem, index) on replace.
    func testCol007ReplaceEmitsItemReplacedWithCorrectPayload() {
        let sut = ObservableList<String>()
        sut.append("old")
        sut.append("other")

        var received: [ItemReplacedEvent<String>] = []
        sut.itemReplaced
            .sink { received.append($0) }
            .store(in: &cancellables)
        // Replace does not change the count, so it must NOT fire "Count".
        var countChannel: [String] = []
        sut.propertyChanged
            .sink { countChannel.append($0) }
            .store(in: &cancellables)

        sut.replace(at: 0, with: "new")

        XCTAssertEqual(received.count, 1)
        XCTAssertEqual(received[0].newItem, "new")
        XCTAssertEqual(received[0].oldItem, "old")
        XCTAssertEqual(received[0].index, 0)
        XCTAssertEqual(countChannel, [], "replace must not emit propertyChanged(\"Count\")")
    }

    // ── COL-008 ──────────────────────────────────────────────────────────────

    /// COL-008 — ItemAdded fires before propertyChanged("Count") on every add.
    func testCol008GranularEventFiresBeforePropertyChangedCount() {
        let sut = ObservableList<Int>()
        var callOrder: [String] = []
        var countsAtCountNotification: [Int] = []

        sut.itemAdded
            .sink { _ in callOrder.append("item_added") }
            .store(in: &cancellables)
        sut.propertyChanged
            .sink { name in
                callOrder.append("property_changed:\(name)")
                if name == "Count" { countsAtCountNotification.append(sut.count) }
            }
            .store(in: &cancellables)

        sut.append(42)

        XCTAssertEqual(callOrder, ["item_added", "property_changed:Count"])
        // Count already reflects the new value when propertyChanged("Count") fires
        XCTAssertEqual(countsAtCountNotification, [1])
    }

    // ── COL-009 ──────────────────────────────────────────────────────────────

    /// COL-009 — Inside withBatch only a single reset fires; granular events are suppressed.
    func testCol009InsideBatchOnlyResetFiresGranularEventsSuppressed() {
        let sut = ObservableList<Int>()

        var granularEvents: [String] = []
        var resets = 0

        sut.itemAdded.sink { _ in granularEvents.append("added") }.store(in: &cancellables)
        sut.itemRemoved.sink { _ in granularEvents.append("removed") }.store(in: &cancellables)
        sut.itemReplaced.sink { _ in granularEvents.append("replaced") }.store(in: &cancellables)
        sut.reset.sink { resets += 1 }.store(in: &cancellables)

        sut.withBatch {
            sut.append(1)
            sut.append(2)
            sut.removeAt(0)
            sut.replace(at: 0, with: 99)
        }

        XCTAssertEqual(granularEvents, [])
        XCTAssertEqual(resets, 1)
    }

    // ── COL-023 ──────────────────────────────────────────────────────────────

    /// COL-023 — Batch with count-changing mutations emits reset then propertyChanged("Count").
    func testCol023CountChangingBatchEmitsResetThenPropertyChangedCount() {
        let sut = ObservableList<Int>()
        sut.append(10)  // pre-populate: count = 1

        var callOrder: [String] = []
        var countAtReset = -1
        var countAtPropertyChanged = -1

        sut.reset
            .sink {
                countAtReset = sut.count
                callOrder.append("reset")
            }
            .store(in: &cancellables)
        sut.propertyChanged
            .sink { name in
                if name == "Count" {
                    countAtPropertyChanged = sut.count
                    callOrder.append("property_changed:Count")
                }
            }
            .store(in: &cancellables)

        // Add two items — count goes from 1 to 3
        sut.withBatch {
            sut.append(20)
            sut.append(30)
        }

        // reset fires before propertyChanged("Count") — ordering is normative
        XCTAssertEqual(callOrder, ["reset", "property_changed:Count"])
        // Count is already updated when both events fire
        XCTAssertEqual(countAtReset, 3)
        XCTAssertEqual(countAtPropertyChanged, 3)
    }

    /// COL-023 — Empty batch emits neither reset nor propertyChanged("Count").
    func testCol023EmptyBatchEmitsNothing() {
        let sut = ObservableList<Int>()
        sut.append(1)

        var events: [String] = []
        sut.reset.sink { events.append("reset") }.store(in: &cancellables)
        sut.propertyChanged.sink { name in events.append("pc:\(name)") }.store(in: &cancellables)

        sut.withBatch {
            // nothing
        }

        XCTAssertEqual(events, [])
    }

    /// Clearing an already-empty list emits neither reset nor
    /// propertyChanged("Count") — ADR-0037 §2.2, mirroring the empty-batch case.
    func testClearOnEmptyListEmitsNothing() {
        let sut = ObservableList<Int>()

        var events: [String] = []
        sut.reset.sink { events.append("reset") }.store(in: &cancellables)
        sut.propertyChanged.sink { name in events.append("pc:\(name)") }.store(in: &cancellables)

        sut.clear()

        XCTAssertEqual(events, [])
    }

    /// COL-023 — Count-preserving batch (replace only) emits reset but NOT propertyChanged("Count").
    func testCol023CountPreservingBatchEmitsResetButNotCount() {
        let sut = ObservableList<Int>()
        sut.append(1)
        sut.append(2)

        var events: [String] = []
        sut.reset.sink { events.append("reset") }.store(in: &cancellables)
        sut.propertyChanged.sink { name in events.append("pc:\(name)") }.store(in: &cancellables)

        sut.withBatch {
            sut.replace(at: 0, with: 99)
        }

        // reset fires because there was a mutation, but no Count notification
        XCTAssertEqual(events, ["reset"])
    }

    // ── COL-082 ──────────────────────────────────────────────────────────────

    /// COL-082 — An append and an insert each emit one collectionChanged reset event, after itemAdded and before Count.
    func testCol082AppendAndInsertEmitOneCollectionChangedBetweenItemAddedAndCount() {
        let sut = ObservableList<String>()
        var log: [String] = []
        var received: [CollectionChangedEvent] = []
        sut.itemAdded.sink { _ in log.append("item_added") }.store(in: &cancellables)
        sut.collectionChanged.sink {
            received.append($0)
            log.append("collection_changed")
        }.store(in: &cancellables)
        sut.propertyChanged.sink { log.append("property_changed:\($0)") }.store(in: &cancellables)

        sut.append("a")
        XCTAssertEqual(log, ["item_added", "collection_changed", "property_changed:Count"])
        XCTAssertEqual(received.count, 1)
        XCTAssertEqual(received[0].action, .reset)
        XCTAssertTrue(received[0].newItems.isEmpty)
        XCTAssertTrue(received[0].oldItems.isEmpty)
        XCTAssertEqual(received[0].newIndex, -1)
        XCTAssertEqual(received[0].oldIndex, -1)

        log = []
        sut.insert("b", at: 0)
        XCTAssertEqual(log, ["item_added", "collection_changed", "property_changed:Count"])
        XCTAssertEqual(received.count, 2)
    }

    /// COL-082 — A removal emits one collectionChanged after itemRemoved and before Count.
    func testCol082RemoveEmitsOneCollectionChangedBetweenItemRemovedAndCount() {
        let sut = ObservableList<String>()
        sut.append("x")
        sut.append("y")
        var log: [String] = []
        var received = 0
        sut.itemRemoved.sink { _ in log.append("item_removed") }.store(in: &cancellables)
        sut.collectionChanged.sink { _ in
            received += 1
            log.append("collection_changed")
        }.store(in: &cancellables)
        sut.propertyChanged.sink { log.append("property_changed:\($0)") }.store(in: &cancellables)

        sut.removeAt(0)

        XCTAssertEqual(log, ["item_removed", "collection_changed", "property_changed:Count"])
        XCTAssertEqual(received, 1)
    }

    /// COL-082 — A replace emits one collectionChanged after itemReplaced and no Count, since the count is unchanged.
    func testCol082ReplaceEmitsOneCollectionChangedAfterItemReplacedWithoutCount() {
        let sut = ObservableList<String>()
        sut.append("old")
        var log: [String] = []
        sut.itemReplaced.sink { _ in log.append("item_replaced") }.store(in: &cancellables)
        sut.collectionChanged.sink { _ in log.append("collection_changed") }.store(
            in: &cancellables)
        sut.propertyChanged.sink { log.append("property_changed:\($0)") }.store(in: &cancellables)

        sut.replace(at: 0, with: "new")

        XCTAssertEqual(log, ["item_replaced", "collection_changed"])
    }

    /// COL-082 — An effective clear and an effective replaceAll each emit one collectionChanged after reset and before Count when the count changes.
    func testCol082EffectiveClearAndReplaceAllEmitOneCollectionChangedAfterReset() {
        let sut = ObservableList<Int>()
        sut.append(1)
        sut.append(2)
        var log: [String] = []
        sut.reset.sink { log.append("reset") }.store(in: &cancellables)
        sut.collectionChanged.sink { _ in log.append("collection_changed") }.store(
            in: &cancellables)
        sut.propertyChanged.sink { log.append("property_changed:\($0)") }.store(in: &cancellables)

        // Same-length replaceAll: a reset and one collectionChanged, no Count.
        sut.replaceAll([3, 4])
        XCTAssertEqual(log, ["reset", "collection_changed"])

        log = []
        sut.replaceAll([5])
        XCTAssertEqual(log, ["reset", "collection_changed", "property_changed:Count"])

        log = []
        sut.clear()
        XCTAssertEqual(log, ["reset", "collection_changed", "property_changed:Count"])
    }

    /// COL-082 — Clearing an empty list and replacing an empty list with nothing emit no collectionChanged.
    func testCol082NoOpClearAndEmptyReplaceAllEmitNothing() {
        let sut = ObservableList<Int>()
        var received = 0
        sut.collectionChanged.sink { _ in received += 1 }.store(in: &cancellables)

        sut.clear()
        sut.replaceAll([Int]())

        XCTAssertEqual(received, 0)
    }

    /// COL-082 — ReadOnlyObservableList delivers the same collectionChanged emissions as its backing list.
    func testCol082ReadOnlyViewDeliversSameCollectionChangedEmissions() {
        let sut = ObservableList<Int>()
        let view = ReadOnlyObservableList(sut)
        var sourceCount = 0
        var viewCount = 0
        sut.collectionChanged.sink { _ in sourceCount += 1 }.store(in: &cancellables)
        view.collectionChanged.sink { _ in viewCount += 1 }.store(in: &cancellables)

        sut.append(1)
        sut.replace(at: 0, with: 2)
        sut.clear()
        sut.clear()  // no-op: the list is already empty

        XCTAssertEqual(sourceCount, 3)
        XCTAssertEqual(viewCount, sourceCount)
    }

    // ── COL-083 ──────────────────────────────────────────────────────────────

    /// COL-083 — A batch with three mutations emits one collectionChanged at the outermost exit, after the batch reset and before Count.
    ///
    /// In Swift a subscriber cannot fail (spec/03 §3.6), so this test covers the
    /// batch half of COL-083 only; the failing-subscriber half has no Swift form.
    func testCol083BatchWithThreeMutationsEmitsOneCollectionChangedAtOuterExit() {
        let sut = ObservableList<Int>()
        sut.append(1)
        var log: [String] = []
        sut.itemAdded.sink { _ in log.append("item_added") }.store(in: &cancellables)
        sut.itemRemoved.sink { _ in log.append("item_removed") }.store(in: &cancellables)
        sut.reset.sink { log.append("reset") }.store(in: &cancellables)
        sut.collectionChanged.sink { _ in log.append("collection_changed") }.store(
            in: &cancellables)
        sut.propertyChanged.sink { log.append("property_changed:\($0)") }.store(in: &cancellables)

        sut.withBatch {
            sut.append(2)
            sut.append(3)
            sut.removeAt(0)
        }

        XCTAssertEqual(log, ["reset", "collection_changed", "property_changed:Count"])
    }

    /// COL-083 — A nested batch emits nothing at its own exit and one collectionChanged at the outermost exit.
    ///
    /// As with the test above, a Swift subscriber cannot fail (spec/03 §3.6), so
    /// only the batch half of COL-083 is covered here.
    func testCol083NestedBatchEmitsOneCollectionChangedAtOutermostExit() {
        let sut = ObservableList<Int>()
        var received = 0
        sut.collectionChanged.sink { _ in received += 1 }.store(in: &cancellables)

        sut.withBatch {
            sut.withBatch {
                sut.append(1)
            }
            XCTAssertEqual(received, 0, "an inner batch exit must not emit")
            sut.append(2)
        }

        XCTAssertEqual(received, 1)
    }
}
