//
// FilteredCompositeVMTests.swift — COMP-028..037, COMP-059..065.
//
import XCTest

@testable import VMx

final class FilteredCompositeVMTests: XCTestCase {
    private func child(_ name: String) throws -> ComponentVM {
        try ComponentVM.builder().name(name).withNullServices().build()
    }

    private func source(_ names: String...) throws -> CompositeVM<ComponentVM> {
        let vm = try CompositeVM<ComponentVM>.builder()
            .name("source")
            .withNullServices()
            .children { [] }
            .build()
        for name in names { vm.add(try child(name)) }
        return vm
    }

    /// COMP-028 — filtered visible projection.
    ///
    /// The source includes an excluded item ("bee") between accepted ones so
    /// the test proves both filtering and source-order preservation.
    func testComp028FilteredVisibleProjection() throws {
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "gamma"])
        XCTAssertTrue(sut.visible[0] === src.at(0))
        XCTAssertTrue(sut.visible[1] === src.at(2))
    }

    /// COMP-029 — visible count.
    func testComp029VisibleCount() throws {
        let sut = try FilteredCompositeVM(source("alpha", "bee")) { $0.name.contains("a") }
        XCTAssertEqual(sut.visibleCount, 1)
    }

    /// COMP-030 — current maps to visible domain.
    func testComp030CurrentMapsToVisibleDomain() throws {
        // A non-first visible item whose visible index (1) differs from its
        // source index (2) — the mapping cannot pass by index coincidence.
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        sut.current = sut.visible[1]
        XCTAssertTrue(sut.current === src.at(2))
    }

    /// COMP-031 — predicate change recomputes projection.
    func testComp031PredicateChangeRecomputesProjection() throws {
        let sut = try FilteredCompositeVM(source("alpha", "bee")) { $0.name.contains("a") }
        sut.setPredicate { $0.name.contains("e") }
        XCTAssertEqual(sut.visible.map(\.name), ["bee"])
    }

    /// COMP-032 — source mutation reconciles projection.
    func testComp032SourceMutationReconcilesProjection() throws {
        let src = try source("alpha")
        let sut = FilteredCompositeVM(src) { $0.name.contains("z") }
        src.add(try child("zulu"))
        XCTAssertEqual(sut.visible.map(\.name), ["zulu"])
    }

    /// COMP-033 — cursor policies; preserveIfVisible is a deprecated alias of clear.
    func testComp033CursorPolicies() throws {
        let src = try source("alpha", "bee")
        let snap = FilteredCompositeVM(src) { _ in true }
        snap.current = src.at(1)
        snap.setPredicate { _ in true }
        XCTAssertTrue(snap.current === src.at(1))
        snap.setPredicate { $0.name == "alpha" }
        XCTAssertTrue(snap.current === src.at(0))

        let clear = FilteredCompositeVM(src, cursorPolicy: .clear) { _ in true }
        clear.current = src.at(1)
        clear.setPredicate { _ in true }
        XCTAssertTrue(clear.current === src.at(1))
        clear.setPredicate { $0.name == "alpha" }
        XCTAssertNil(clear.current)

        let preserve = FilteredCompositeVM(src, cursorPolicy: .preserveIfVisible) { _ in true }
        preserve.current = src.at(1)
        preserve.setPredicate { _ in true }
        XCTAssertTrue(preserve.current === src.at(1))
        preserve.setPredicate { $0.name == "alpha" }
        XCTAssertNil(preserve.current)

        snap.setPredicate { _ in true }
        snap.current = nil
        snap.setPredicate { _ in true }
        XCTAssertTrue(snap.current === src.at(0))
    }

    /// COMP-034 — visible navigation.
    func testComp034VisibleNavigation() throws {
        let src = try source("alpha", "bee", "gamma", "delta")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        sut.current = sut.visible[0]
        sut.moveToPreviousVisible()
        XCTAssertTrue(sut.current === src.at(0), "previous clamps at the first visible item")
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(2), "next skips the hidden source item")
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(3))
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(3), "next clamps at the last visible item")
        sut.moveToPreviousVisible()
        XCTAssertTrue(sut.current === src.at(2))
    }

    /// COMP-035 — dispose stops source subscription.
    func testComp035DisposeStopsSourceSubscription() throws {
        let src = try source("alpha")
        let sut = FilteredCompositeVM(src) { _ in true }
        sut.dispose()
        src.add(try child("bee"))
        XCTAssertEqual(sut.visible.map(\.name), ["alpha"])
    }

    /// COMP-035 — a disposed projection ignores its mutators.
    func testComp035DisposedProjectionIgnoresItsMutators() throws {
        let src = try source("alpha", "bee", "cat")
        let sut = FilteredCompositeVM(src) { _ in true }
        sut.setCurrent(sut.visible[0])
        sut.dispose()
        var changes = 0
        let subscription = sut.changed.sink { changes += 1 }

        sut.setPredicate { $0.name == "cat" }
        sut.setCurrent(nil)
        sut.moveToNextVisible()
        sut.moveToPreviousVisible()
        sut.moveToLastVisible()
        sut.moveToFirstVisible()
        sut.wrap = true
        sut.moveToPreviousVisible()

        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "bee", "cat"])
        XCTAssertEqual(sut.current?.name, "alpha")
        XCTAssertEqual(changes, 0)
        subscription.cancel()
    }

    /// COMP-036 — scored filter sorts by score with stable ties.
    func testComp036ScoredFilterSortsByScoreWithStableTies() throws {
        // Distinct scores test descending order; "c1"/"c2" tie to test stable
        // source order; "bee" has a nil score and is excluded.
        let scores: [String: Double] = ["low": 1, "c1": 2, "high": 3, "c2": 2]
        let sut = try ScoredFilteredCompositeVM(source("low", "c1", "bee", "high", "c2")) {
            scores[$0.name]
        }
        XCTAssertEqual(sut.visible.map(\.name), ["high", "c1", "c2", "low"])
    }

    /// COMP-037 — scored filter recomputes order when scores change.
    func testComp037ScoredFilterRecomputesOrderWhenScoresChange() throws {
        var weights: [String: Double] = ["alpha": 1, "bee": 2]
        let sut = try ScoredFilteredCompositeVM(source("alpha", "bee")) { weights[$0.name] }
        XCTAssertEqual(sut.visible.map(\.name), ["bee", "alpha"])
        weights["alpha"] = 3
        sut.refreshScores()
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "bee"])
    }

    /// COMP-059 — a comparer orders Visible with stable ties.
    func testComp059ComparerOrdersVisibleWithStableTies() throws {
        // Both "b" items compare equal, so they keep their source order.
        let src = try source("b", "a", "b", "c")
        let firstB = src.at(0)
        let secondB = src.at(2)
        let sut = FilteredCompositeVM(src) { _ in true }

        sut.setOrder { $0.name < $1.name }
        XCTAssertEqual(sut.visible.map(\.name), ["a", "b", "b", "c"])
        XCTAssertTrue(sut.visible[1] === firstB)
        XCTAssertTrue(sut.visible[2] === secondB)

        sut.setOrder(nil)
        XCTAssertEqual(sut.visible.map(\.name), ["b", "a", "b", "c"])
        XCTAssertTrue(sut.visible[0] === firstB)
        XCTAssertTrue(sut.visible[2] === secondB)

        let constructed = FilteredCompositeVM(src, areInIncreasingOrder: { $0.name < $1.name })
        XCTAssertEqual(constructed.visible.map(\.name), ["a", "b", "b", "c"])
        XCTAssertTrue(constructed.visible[1] === firstB)
    }

    /// COMP-059 — setting or clearing the comparer is one recompute that keeps
    /// Current, publishes one reset and fires one change. After dispose it
    /// changes nothing.
    func testComp059SetAndClearOrderRecomputeOnceAndKeepCurrent() throws {
        let src = try source("b", "a", "b", "c")
        let sut = FilteredCompositeVM(src) { _ in true }
        sut.setCurrent(src.at(2))
        var changes = 0
        var resets = 0
        let changeSubscription = sut.changed.sink { changes += 1 }
        let resetSubscription = sut.collectionChanged.sink { event in
            if event.action == .reset { resets += 1 }
        }

        sut.setOrder { $0.name < $1.name }
        XCTAssertEqual(changes, 1)
        XCTAssertEqual(resets, 1)
        XCTAssertTrue(sut.current === src.at(2))

        sut.setOrder(nil)
        XCTAssertEqual(changes, 2)
        XCTAssertEqual(resets, 2)
        XCTAssertTrue(sut.current === src.at(2))

        sut.dispose()
        sut.setOrder { $0.name < $1.name }
        XCTAssertEqual(changes, 2)
        XCTAssertEqual(resets, 2)
        XCTAssertEqual(sut.visible.map(\.name), ["b", "a", "b", "c"])
        changeSubscription.cancel()
        resetSubscription.cancel()
    }

    /// COMP-060 — a comparer breaks score ties on a scored view.
    func testComp060ComparerBreaksScoreTiesOnScoredView() throws {
        // "c" and "a" tie at score 2; "d" and "b" tie at score 1. Source order
        // is d, c, a, b.
        let scores: [String: Double] = ["d": 1, "c": 2, "a": 2, "b": 1]
        let sut = try ScoredFilteredCompositeVM(source("d", "c", "a", "b")) {
            scores[$0.name]
        }
        XCTAssertEqual(sut.visible.map(\.name), ["c", "a", "d", "b"])

        sut.setOrder { $0.name < $1.name }
        XCTAssertEqual(sut.visible.map(\.name), ["a", "c", "b", "d"])
    }

    /// COMP-061 — refresh reruns the predicate, reconciles Current by the
    /// cursor policy and fires Changed once. A disposed view changes nothing.
    func testComp061RefreshRerunsPredicateAndPublishesOnce() throws {
        // The predicate reads `term`, which is outside the source, so changing
        // it mutates nothing the view observes until refresh() runs.
        var term = "a"
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { $0.name.contains(term) }
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "gamma"])
        sut.setCurrent(src.at(2))
        var changes = 0
        let subscription = sut.changed.sink { changes += 1 }

        term = "be"
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "gamma"])
        XCTAssertEqual(changes, 0)

        sut.refresh()
        XCTAssertEqual(sut.visible.map(\.name), ["bee"])
        XCTAssertTrue(sut.current === src.at(1), "a hidden Current snaps to the first visible item")
        XCTAssertEqual(changes, 1)

        sut.dispose()
        term = "alpha"
        sut.refresh()
        XCTAssertEqual(sut.visible.map(\.name), ["bee"])
        XCTAssertTrue(sut.current === src.at(1))
        subscription.cancel()
    }

    /// COMP-062 — a visible move with no current item starts at the first item.
    /// On an empty projection each move leaves Current null.
    func testComp062VisibleMoveWithoutCurrentStartsAtFirstItem() throws {
        let src = try source("alpha", "bee", "gamma")
        let next = FilteredCompositeVM(src, cursorPolicy: .clear) { _ in true }
        XCTAssertNil(next.current)
        next.moveToNextVisible()
        XCTAssertTrue(next.current === src.at(0), "next starts at the first visible item")

        let previous = FilteredCompositeVM(src, cursorPolicy: .clear) { _ in true }
        previous.moveToPreviousVisible()
        XCTAssertTrue(previous.current === src.at(0), "previous starts at the first visible item")

        let empty = FilteredCompositeVM(src, cursorPolicy: .clear) { _ in false }
        XCTAssertTrue(empty.visible.isEmpty)
        empty.moveToNextVisible()
        XCTAssertNil(empty.current)
        empty.moveToPreviousVisible()
        XCTAssertNil(empty.current)
        empty.moveToFirstVisible()
        XCTAssertNil(empty.current)
        empty.moveToLastVisible()
        XCTAssertNil(empty.current)
    }

    /// COMP-063 — first and last visible moves select the first and last
    /// visible item from any current item, in the order of `visible`.
    func testComp063FirstAndLastVisibleMoves() throws {
        // Visible items are alpha, gamma and delta. gamma is visible index 1
        // and source index 2, so the moves cannot pass by index coincidence.
        let src = try source("alpha", "bee", "gamma", "delta")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        sut.current = sut.visible[1]
        sut.moveToFirstVisible()
        XCTAssertTrue(sut.current === src.at(0), "first selects index 0")
        sut.moveToLastVisible()
        XCTAssertTrue(sut.current === src.at(3), "last selects the last index")
        sut.moveToFirstVisible()
        XCTAssertTrue(sut.current === src.at(0))

        // Descending by name: gamma, delta, alpha.
        sut.setOrder { $0.name > $1.name }
        sut.moveToFirstVisible()
        XCTAssertTrue(sut.current === src.at(2), "first follows the comparer order")
        sut.moveToLastVisible()
        XCTAssertTrue(sut.current === src.at(0), "last follows the comparer order")
    }

    /// COMP-064 — wrap at the ends. Without wrap, next on the last item and
    /// previous on the first leave Current unchanged. With wrap, they select
    /// the first and the last. With one visible item that is current, both
    /// moves change nothing with wrap. Setting wrap never moves Current.
    func testComp064WrapAtTheEnds() throws {
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { _ in true }
        XCTAssertFalse(sut.wrap, "wrap defaults to false")

        sut.current = src.at(2)
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(2), "without wrap, next clamps at the last item")
        sut.current = src.at(0)
        sut.moveToPreviousVisible()
        XCTAssertTrue(sut.current === src.at(0), "without wrap, previous clamps at the first item")

        sut.wrap = true
        XCTAssertTrue(sut.current === src.at(0), "setting wrap does not move current")
        sut.moveToPreviousVisible()
        XCTAssertTrue(sut.current === src.at(2), "with wrap, previous selects the last item")
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(0), "with wrap, next selects the first item")
        sut.current = src.at(1)
        sut.moveToNextVisible()
        XCTAssertTrue(sut.current === src.at(2), "with wrap, next still steps inside the list")

        let single = try FilteredCompositeVM(source("alpha", "bee")) { $0.name == "bee" }
        single.wrap = true
        single.moveToNextVisible()
        XCTAssertTrue(single.current === single.visible[0])
        single.moveToPreviousVisible()
        XCTAssertTrue(
            single.current === single.visible[0], "one visible item: previous changes nothing")
    }

    /// COMP-065 — a move fires Changed once per effective change. A move that
    /// leaves Current where it is, and setting Wrap, fire nothing.
    func testComp065MoveFiresChangedOncePerEffectiveChange() throws {
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { _ in true }
        sut.setCurrent(src.at(0))
        var changes = 0
        let subscription = sut.changed.sink { changes += 1 }

        sut.moveToNextVisible()
        XCTAssertEqual(changes, 1, "next from the first item fires once")
        sut.moveToLastVisible()
        XCTAssertEqual(changes, 2)
        sut.moveToNextVisible()
        XCTAssertEqual(changes, 2, "next on the last item without wrap fires nothing")
        sut.moveToFirstVisible()
        XCTAssertEqual(changes, 3)
        sut.moveToFirstVisible()
        XCTAssertEqual(changes, 3, "first when the first is current fires nothing")
        sut.moveToPreviousVisible()
        XCTAssertEqual(changes, 3, "previous on the first item without wrap fires nothing")
        sut.wrap = true
        XCTAssertEqual(changes, 3, "setting wrap fires nothing")
        subscription.cancel()
    }
}
