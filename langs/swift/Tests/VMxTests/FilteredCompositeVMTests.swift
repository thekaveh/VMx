//
// FilteredCompositeVMTests.swift — COMP-028..037, COMP-059..061.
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
    func testCOMP028FilteredVisibleProjection() throws {
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "gamma"])
        XCTAssertTrue(sut.visible[0] === src.at(0))
        XCTAssertTrue(sut.visible[1] === src.at(2))
    }

    /// COMP-029 — visible count.
    func testCOMP029VisibleCount() throws {
        let sut = try FilteredCompositeVM(source("alpha", "bee")) { $0.name.contains("a") }
        XCTAssertEqual(sut.visibleCount, 1)
    }

    /// COMP-030 — current maps to visible domain.
    func testCOMP030CurrentMapsToVisibleDomain() throws {
        // A non-first visible item whose visible index (1) differs from its
        // source index (2) — the mapping cannot pass by index coincidence.
        let src = try source("alpha", "bee", "gamma")
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        sut.current = sut.visible[1]
        XCTAssertTrue(sut.current === src.at(2))
    }

    /// COMP-031 — predicate change recomputes projection.
    func testCOMP031PredicateChangeRecomputesProjection() throws {
        let sut = try FilteredCompositeVM(source("alpha", "bee")) { $0.name.contains("a") }
        sut.setPredicate { $0.name.contains("e") }
        XCTAssertEqual(sut.visible.map(\.name), ["bee"])
    }

    /// COMP-032 — source mutation reconciles projection.
    func testCOMP032SourceMutationReconcilesProjection() throws {
        let src = try source("alpha")
        let sut = FilteredCompositeVM(src) { $0.name.contains("z") }
        src.add(try child("zulu"))
        XCTAssertEqual(sut.visible.map(\.name), ["zulu"])
    }

    /// COMP-033 — cursor policies.
    func testCOMP033CursorPolicies() throws {
        let src = try source("alpha", "bee")
        let snap = FilteredCompositeVM(src) { _ in true }
        snap.current = src.at(1)
        snap.setPredicate { $0.name == "alpha" }
        XCTAssertTrue(snap.current === src.at(0))

        let clear = FilteredCompositeVM(src, cursorPolicy: .clear) { _ in true }
        clear.current = src.at(1)
        clear.setPredicate { $0.name == "alpha" }
        XCTAssertNil(clear.current)
    }

    /// COMP-034 — visible navigation.
    func testCOMP034VisibleNavigation() throws {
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
    func testCOMP035DisposeStopsSourceSubscription() throws {
        let src = try source("alpha")
        let sut = FilteredCompositeVM(src) { _ in true }
        sut.dispose()
        src.add(try child("bee"))
        XCTAssertEqual(sut.visible.map(\.name), ["alpha"])
    }

    /// COMP-035 — a disposed projection ignores its mutators.
    func testCOMP035DisposedProjectionIgnoresItsMutators() throws {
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

        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "bee", "cat"])
        XCTAssertEqual(sut.current?.name, "alpha")
        XCTAssertEqual(changes, 0)
        subscription.cancel()
    }

    /// COMP-036 — scored filter sorts by score with stable ties.
    func testCOMP036ScoredFilterSortsByScoreWithStableTies() throws {
        // Distinct scores test descending order; "c1"/"c2" tie to test stable
        // source order; "bee" has a nil score and is excluded.
        let scores: [String: Double] = ["low": 1, "c1": 2, "high": 3, "c2": 2]
        let sut = try ScoredFilteredCompositeVM(source("low", "c1", "bee", "high", "c2")) {
            scores[$0.name]
        }
        XCTAssertEqual(sut.visible.map(\.name), ["high", "c1", "c2", "low"])
    }

    /// COMP-037 — scored filter recomputes order when scores change.
    func testCOMP037ScoredFilterRecomputesOrderWhenScoresChange() throws {
        var weights: [String: Double] = ["alpha": 1, "bee": 2]
        let sut = try ScoredFilteredCompositeVM(source("alpha", "bee")) { weights[$0.name] }
        XCTAssertEqual(sut.visible.map(\.name), ["bee", "alpha"])
        weights["alpha"] = 3
        sut.refreshScores()
        XCTAssertEqual(sut.visible.map(\.name), ["alpha", "bee"])
    }

    /// COMP-059 — a comparer orders Visible with stable ties.
    func testCOMP059ComparerOrdersVisibleWithStableTies() throws {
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
    func testCOMP059SetAndClearOrderRecomputeOnceAndKeepCurrent() throws {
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
    func testCOMP060ComparerBreaksScoreTiesOnScoredView() throws {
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
    func testCOMP061RefreshRerunsPredicateAndPublishesOnce() throws {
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
}
