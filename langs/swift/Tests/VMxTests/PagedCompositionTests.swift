//
// PagedCompositionTests.swift — conformance tests for PagedComposition<TVM>.
//
// Claimed IDs: COL-016, COL-017, COL-018, COL-019, COL-020, COL-021, COL-074, COL-084, COL-085, COL-086, COL-087.
//
// Ports langs/typescript/tests/conformance/col-016-to-021-paged-composition.test.ts.
// See spec/21-collections.md §5 and ADR-0023.
//
// NOTE: `swift test` cannot run on a CommandLineTools-only host (no XCTest
// module); this target is CI-verified only (`swift.yml` on macos-15).
//
import Combine
import XCTest

@testable import VMx

final class PagedCompositionTests: XCTestCase {

    private var cancellables: Set<AnyCancellable> = []

    override func tearDown() {
        cancellables.removeAll()
        super.tearDown()
    }

    // ── COL-016 ──────────────────────────────────────────────────────────────

    /// COL-016 — PagedComposition clamps currentPageIndex to [0, pageCount-1] when source shrinks via setSource.
    func testCol016CurrentPageIndexReclampedOnSourceShrink() {
        // Given: 10-item source, pageSize=3 → pageCount=4 (ceil(10/3))
        let source = (0..<10).map { "item\($0)" }
        let sut = PagedComposition<String>(source: source, pageSize: 3)
        XCTAssertEqual(sut.pageCount, 4)

        // Navigate to page index 2 (third page)
        sut.currentPageIndex = 2
        XCTAssertEqual(sut.currentPageIndex, 2)

        // Replace source with 4 items — pageCount drops to 2, index re-clamps to 1
        let smaller = (0..<4).map { "item\($0)" }
        sut.setSource(smaller)

        XCTAssertEqual(sut.pageCount, 2)  // ceil(4/3)
        XCTAssertEqual(sut.currentPageIndex, 1)  // clamped from 2 to pageCount-1=1
    }

    // ── COL-017 ──────────────────────────────────────────────────────────────

    /// COL-017 — PagedComposition pageCount equals ceil(sourceCount / pageSize) and updates via setSource.
    func testCol017PageCountDerivedFromSourceCountAndPageSize() {
        // Given: pageSize=5, empty source → pageCount=0 (spec §5.4)
        let sut = PagedComposition<Int>(source: [], pageSize: 5)
        XCTAssertEqual(sut.pageCount, 0)

        // 5 items → exactly one page
        sut.setSource(Array(0..<5))
        XCTAssertEqual(sut.pageCount, 1)

        // 6 items → 2 pages
        sut.setSource(Array(0..<6))
        XCTAssertEqual(sut.pageCount, 2)

        // Back to 5 items → 1 page
        sut.setSource(Array(0..<5))
        XCTAssertEqual(sut.pageCount, 1)
    }

    // ── COL-018 ──────────────────────────────────────────────────────────────

    /// COL-018 — PagedComposition moveToFirstPage / moveToLastPage are no-ops when already at bounds.
    func testCol018NavigationNoOpsAtBounds() {
        // Given: pageSize=3, 8 items → pageCount=3
        let sut = PagedComposition<Int>(source: Array(0..<8), pageSize: 3)
        XCTAssertEqual(sut.pageCount, 3)

        // moveToFirstPage at index 0 is a no-op
        XCTAssertEqual(sut.currentPageIndex, 0)
        sut.moveToFirstPage()
        XCTAssertEqual(sut.currentPageIndex, 0)

        // moveToPreviousPage at lower bound is a no-op
        sut.moveToPreviousPage()
        XCTAssertEqual(sut.currentPageIndex, 0)

        // Navigate to upper bound
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 2)

        // moveToLastPage when already last is a no-op
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 2)

        // moveToNextPage at upper bound is a no-op
        sut.moveToNextPage()
        XCTAssertEqual(sut.currentPageIndex, 2)
    }

    // ── COL-074 ──────────────────────────────────────────────────────────────

    /// COL-074 — PagedComposition page moves stay in range after the stored copy shrinks via setSource.
    func testCol074PageMovesStayInRangeAfterSourceShrink() {
        let moves: [(String, (PagedComposition<Int>) -> Void, Int)] = [
            ("moveToFirstPage", { $0.moveToFirstPage() }, 0),
            ("moveToPreviousPage", { $0.moveToPreviousPage() }, 0),
            ("moveToNextPage", { $0.moveToNextPage() }, 1),
            ("moveToLastPage", { $0.moveToLastPage() }, 1),
        ]
        for (name, move, expectedIndex) in moves {
            // Given: pageSize=3 over 10 items, on the last page (index 3)
            let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
            sut.moveToLastPage()
            XCTAssertEqual(sut.currentPageIndex, 3, name)

            // When: the stored copy shrinks to 5 items, and then the move runs
            sut.setSource(Array(0..<5))
            move(sut)

            // Then: the index is in range and the page shows its items
            XCTAssertEqual(sut.currentPageIndex, expectedIndex, name)
            XCTAssertLessThan(sut.currentPageIndex, sut.pageCount, name)
        }
    }

    // ── COL-019 ──────────────────────────────────────────────────────────────

    /// COL-019 — PagedComposition pageSize==0 disables paging and items yields the full source.
    func testCol019PageSizeZeroDisablesPagingAndYieldsAllItems() {
        // Given: 7-item source with pageSize=0
        let sut = PagedComposition<Int>(source: Array(0..<7), pageSize: 0)

        XCTAssertFalse(sut.isPagingEnabled)
        XCTAssertEqual(sut.pageCount, 1)
        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertEqual(sut.items, [0, 1, 2, 3, 4, 5, 6])
    }

    // ── COL-020 ──────────────────────────────────────────────────────────────

    /// COL-020 — PagedComposition on empty source: pageCount==0, items empty, navigation is a no-op.
    func testCol020EmptySourceYieldsZeroPageCountAndNoNavigation() {
        // Given: empty source with pageSize=5
        let sut = PagedComposition<String>(source: [], pageSize: 5)

        XCTAssertEqual(sut.pageCount, 0)
        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertEqual(sut.items, [])

        // All navigation verbs must not move the index
        sut.moveToFirstPage()
        sut.moveToPreviousPage()
        sut.moveToNextPage()
        sut.moveToLastPage()

        XCTAssertEqual(sut.currentPageIndex, 0)
    }

    // ── COL-021 ──────────────────────────────────────────────────────────────

    /// COL-021 — PagedComposition wrapping SearchableState filtered view pages the filtered count.
    func testCol021FilterThenPageComposition() {
        // Source: 10 items — 4 Alpha items, 6 Zeta items
        let allItems: [String] =
            (0..<4).map { "Alpha\($0)" } + (0..<6).map { "Zeta\($0)" }

        // SearchableState: empty term → all pass; "Alpha" → only Alpha items pass
        let searchable = SearchableState<String>(
            items: { allItems },
            predicate: { item, term in
                term.isEmpty || item.lowercased().hasPrefix(term.lowercased())
            }
        )

        // Track the current filtered snapshot (CurrentValueSubject delivers current value synchronously)
        var filteredSnapshot: [String] = []
        searchable.filtered
            .sink { filteredSnapshot = $0 }
            .store(in: &cancellables)

        // Force immediate recompute so filteredSnapshot reflects all 10 items
        searchable.search()

        // PagedComposition wraps the current filtered snapshot, pageSize=3
        let sut = PagedComposition<String>(source: filteredSnapshot, pageSize: 3)

        // With empty search term all 10 items pass → ceil(10/3) = 4 pages
        XCTAssertEqual(sut.pageCount, 4)

        // Apply search term → forces synchronous recompute → filteredSnapshot has 4 Alpha items
        searchable.searchTerm = "Alpha"
        searchable.search()

        // Update the paged composition source to the filtered result
        sut.setSource(filteredSnapshot)

        XCTAssertEqual(sut.pageCount, 2)  // ceil(4/3)

        // Page 0 should yield the first 3 filtered items
        sut.currentPageIndex = 0
        XCTAssertEqual(sut.items, ["Alpha0", "Alpha1", "Alpha2"])

        // Items on page 0 must NOT include any Zeta items
        XCTAssertFalse(sut.items.contains { $0.hasPrefix("Zeta") })

        searchable.dispose()
    }

    /// Disposal detaches the convenience initializer's source subscription and
    /// completes the binding publisher exactly once.
    func testDisposeDetachesCompositeSourceAndCompletesOnce() throws {
        let first = try ComponentVM.builder().name("first").withNullServices().build()
        let composite = try CompositeVM<ComponentVM>.builder()
            .name("source").withNullServices().children { [] }.build()
        composite.add(first)
        let sut = PagedComposition<ComponentVM>(sourceComposite: composite, pageSize: 2)
        var completions = 0
        sut.propertyChanged
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { _ in }
            )
            .store(in: &cancellables)

        sut.dispose()
        sut.dispose()
        let second = try ComponentVM.builder().name("second").withNullServices().build()
        composite.add(second)

        XCTAssertEqual(sut.count, 1)
        XCTAssertEqual(completions, 1)
    }

    // ── Page-size domain (#354) ──────────────────────────────────────────────

    /// Every accepted page size, including Int.max, yields the spec page count
    /// and slices for empty, one-item, and two-item sources without trapping.
    func testPageCountAndItemsForEveryAcceptedPageSize() {
        struct Case {
            let source: [Int]
            let pageSize: Int
            let pageCount: Int
            let pages: [[Int]]
        }
        let cases = [
            Case(source: [], pageSize: 0, pageCount: 1, pages: [[]]),
            Case(source: [], pageSize: 1, pageCount: 0, pages: [[]]),
            Case(source: [], pageSize: 5, pageCount: 0, pages: [[]]),
            Case(source: [], pageSize: .max, pageCount: 0, pages: [[]]),
            Case(source: [7], pageSize: 0, pageCount: 1, pages: [[7]]),
            Case(source: [7], pageSize: 1, pageCount: 1, pages: [[7]]),
            Case(source: [7], pageSize: 5, pageCount: 1, pages: [[7]]),
            Case(source: [7], pageSize: .max, pageCount: 1, pages: [[7]]),
            Case(source: [7, 8], pageSize: 0, pageCount: 1, pages: [[7, 8]]),
            Case(source: [7, 8], pageSize: 1, pageCount: 2, pages: [[7], [8]]),
            Case(source: [7, 8], pageSize: 5, pageCount: 1, pages: [[7, 8]]),
            Case(source: [7, 8], pageSize: .max, pageCount: 1, pages: [[7, 8]]),
        ]
        for c in cases {
            let sut = PagedComposition<Int>(source: c.source, pageSize: c.pageSize)
            let label = "source \(c.source), pageSize \(c.pageSize)"
            XCTAssertEqual(sut.pageCount, c.pageCount, label)
            for (index, page) in c.pages.enumerated() {
                sut.currentPageIndex = index
                XCTAssertEqual(sut.currentPageIndex, index, label)
                XCTAssertEqual(sut.items, page, label)
                XCTAssertEqual(sut.count, page.count, label)
            }
        }
    }

    /// Page-size changes and the navigation verbs clamp at the bounds with an
    /// Int.max page size, including an oversized index assignment.
    func testNavigationAndPageSizeChangesClampWithIntMaxPageSize() {
        let sut = PagedComposition<Int>(source: [1, 2, 3], pageSize: 1)
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 2)

        sut.pageSize = .max
        XCTAssertEqual(sut.pageCount, 1)
        XCTAssertEqual(sut.currentPageIndex, 0, "re-clamped when the page count shrinks")
        XCTAssertEqual(sut.items, [1, 2, 3])

        sut.currentPageIndex = .max
        XCTAssertEqual(sut.currentPageIndex, 0)
        sut.moveToNextPage()
        XCTAssertEqual(sut.currentPageIndex, 0)
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 0)
        sut.moveToPreviousPage()
        XCTAssertEqual(sut.currentPageIndex, 0)
        sut.moveToFirstPage()
        XCTAssertEqual(sut.currentPageIndex, 0)

        sut.setSource([])
        XCTAssertEqual(sut.pageCount, 0)
        XCTAssertEqual(sut.items, [])
        sut.setSource([4, 5])
        XCTAssertEqual(sut.items, [4, 5])

        sut.pageSize = 1
        sut.currentPageIndex = .max
        XCTAssertEqual(sut.currentPageIndex, 1, "clamped to pageCount - 1")
        XCTAssertEqual(sut.items, [5])
    }

    /// Paging a large page size neither constructs nor disposes items.
    func testLargePageSizeLeavesItemsUntouched() throws {
        let item = try ComponentVM.builder().name("item").withNullServices().build()
        let status = item.status
        let sut = PagedComposition<ComponentVM>(source: [item], pageSize: .max)

        XCTAssertTrue(sut.items.first === item)
        sut.dispose()
        XCTAssertEqual(item.status, status)
        XCTAssertNotEqual(item.status, .disposed)
    }

    /// Paging calls and `setSource(_:)` after `dispose()` change no state and emit nothing (ADR-0214, #1299).
    func testPagingCallsAfterDisposeAreInert() {
        let sut = PagedComposition(source: [1, 2, 3, 4], pageSize: 2)
        var events: [String] = []
        sut.propertyChanged.sink { events.append($0) }.store(in: &cancellables)
        sut.dispose()

        sut.moveToNextPage()
        sut.pageSize = 1
        sut.currentPageIndex = 1
        sut.moveToLastPage()
        sut.moveToPreviousPage()
        sut.moveToFirstPage()
        sut.setSource([9])

        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertEqual(sut.pageSize, 2)
        XCTAssertEqual(sut.items, [1, 2])
        XCTAssertEqual(events, [])
    }

    /// COL-076 — each paging trigger publishes its sequence in order
    func testCol076EachTriggerPublishesItsSequence() {
        let sut = PagedComposition(source: Array(0..<6), pageSize: 2)
        var names: [String] = []
        var cancellables = Set<AnyCancellable>()
        sut.propertyChanged.sink { names.append($0) }.store(in: &cancellables)

        sut.pageSize = 2
        sut.moveToPreviousPage()
        XCTAssertEqual(names, [])

        sut.pageSize = 3
        XCTAssertEqual(
            names, ["pageSize", "isPagingEnabled", "pageCount", "currentPageIndex", "items"])
        names.removeAll()

        sut.moveToNextPage()
        XCTAssertEqual(names, ["currentPageIndex", "items"])
        names.removeAll()

        sut.setSource(Array(10..<16))
        XCTAssertEqual(names, ["pageCount", "items"], "same page count")
        names.removeAll()

        sut.setSource([0, 1, 2])
        XCTAssertEqual(names, ["pageCount", "currentPageIndex", "items"])
    }

    // ── Filtered view as a paging source (ADR-0305) ──────────────────────────

    private func makeChild(_ name: String) throws -> ComponentVM {
        try ComponentVM.builder().name(name).withNullServices().build()
    }

    private func makeSource(_ names: [String]) throws -> CompositeVM<ComponentVM> {
        let vm = try CompositeVM<ComponentVM>.builder()
            .name("source").withNullServices().children { [] }.build()
        for name in names { vm.add(try makeChild(name)) }
        return vm
    }

    /// COL-084 — a filtered view publishes one collection Reset after each recompute, before Changed; a Current change alone publishes none; Dispose completes the Reset stream.
    func testCol084FilteredViewPublishesOneResetPerRecompute() throws {
        let src = try makeSource(["alpha", "bee"])
        let sut = FilteredCompositeVM(src) { $0.name.contains("a") }
        var events: [String] = []
        var completions = 0
        sut.collectionChanged
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { _ in events.append("reset") }
            )
            .store(in: &cancellables)
        sut.changed.sink { events.append("changed") }.store(in: &cancellables)

        // A predicate change: one Reset, published before Changed.
        sut.setPredicate { $0.name.contains("e") }
        XCTAssertEqual(events, ["reset", "changed"], "predicate change")

        // A source add: one Reset, published before Changed.
        let eel = try makeChild("eel")
        src.add(eel)
        XCTAssertEqual(events, ["reset", "changed", "reset", "changed"], "source add")

        // A Current change alone: Changed only, no Reset.
        sut.setCurrent(sut.visible[1])
        XCTAssertEqual(
            events, ["reset", "changed", "reset", "changed", "changed"], "Current change")

        // A scored RefreshScores: one Reset, before Changed.
        let scored = ScoredFilteredCompositeVM(src) { Double($0.name.count) }
        var scoredEvents: [String] = []
        scored.collectionChanged.sink { _ in scoredEvents.append("reset") }.store(in: &cancellables)
        scored.changed.sink { scoredEvents.append("changed") }.store(in: &cancellables)
        scored.refreshScores()
        XCTAssertEqual(scoredEvents, ["reset", "changed"], "scored RefreshScores")

        // After Dispose: SetPredicate publishes nothing, and the Reset stream has completed.
        sut.dispose()
        let beforeDispose = events
        sut.setPredicate { _ in true }
        XCTAssertEqual(events, beforeDispose, "a disposed view publishes no Reset")
        XCTAssertEqual(completions, 1, "the Reset stream completes once at Dispose")
    }

    /// COL-085 — a pager over a filtered view pages Visible, clamps on each Reset, never moves Current, and keeps its last Visible after the view is disposed.
    func testCol085PagerOverFilteredViewFollowsVisible() throws {
        // Given: 10 items (4 "keep", then 6 "drop"), page size 3, on page index 3
        let src = try makeSource((0..<4).map { "keep\($0)" } + (0..<6).map { "drop\($0)" })
        let view = FilteredCompositeVM(src) { _ in true }
        let sut = PagedComposition<ComponentVM>(sourceFiltered: view, pageSize: 3)
        XCTAssertEqual(sut.pageCount, 4)
        sut.currentPageIndex = 3
        XCTAssertEqual(sut.items.map(\.name), ["drop5"])

        // The source Current is set before the change, on an item that stays visible
        let sourceCurrent = src.at(1)
        try src.setCurrent(sourceCurrent)

        // A predicate that leaves 4 items: PageCount 2, the index clamps to 1, Items is the last visible item
        view.setPredicate { $0.name.hasPrefix("keep") }
        XCTAssertEqual(sut.pageCount, 2)
        XCTAssertEqual(sut.currentPageIndex, 1)
        XCTAssertEqual(sut.items.map(\.name), ["keep3"])
        XCTAssertTrue(src.current === sourceCurrent, "the pager never changes the source Current")

        // After the view is disposed, a source add leaves the pager on its last Visible
        view.dispose()
        src.add(try makeChild("keep9"))
        XCTAssertEqual(sut.pageCount, 2)
        XCTAssertEqual(sut.items.map(\.name), ["keep3"])
    }

    // ── Page commands (COL-086) ──────────────────────────────────────────────

    /// COL-086 — each page command is cached, its canExecute follows its predicate after a move and a pageSize change, and its task runs the matching move.
    func testCol086CommandPredicatesFollowPageIndexAndPageCount() {
        // Given: 10 items, pageSize 3 → pageCount 4, index 0
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        let first = sut.moveToFirstPageCommand
        let previous = sut.moveToPreviousPageCommand
        let next = sut.moveToNextPageCommand
        let last = sut.moveToLastPageCommand

        // Cached: a second read returns the same command
        XCTAssertTrue(sut.moveToFirstPageCommand === first)
        XCTAssertTrue(sut.moveToLastPageCommand === last)

        // At index 0: first and previous are disabled, next and last are enabled
        XCTAssertFalse(first.canExecute())
        XCTAssertFalse(previous.canExecute())
        XCTAssertTrue(next.canExecute())
        XCTAssertTrue(last.canExecute())

        // Each task runs the matching move
        next.execute()
        XCTAssertEqual(sut.currentPageIndex, 1)
        XCTAssertTrue(first.canExecute())
        XCTAssertTrue(previous.canExecute())

        last.execute()
        XCTAssertEqual(sut.currentPageIndex, 3)
        XCTAssertFalse(next.canExecute())
        XCTAssertFalse(last.canExecute())

        previous.execute()
        XCTAssertEqual(sut.currentPageIndex, 2)
        XCTAssertTrue(next.canExecute())
        XCTAssertTrue(last.canExecute())

        first.execute()
        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertFalse(first.canExecute())
        XCTAssertFalse(previous.canExecute())

        // A pageSize change to 10 leaves one page: next and last are disabled
        last.execute()
        sut.pageSize = 10
        XCTAssertEqual(sut.pageCount, 1)
        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertFalse(next.canExecute())
        XCTAssertFalse(last.canExecute())
        XCTAssertFalse(first.canExecute())
        XCTAssertFalse(previous.canExecute())
    }

    /// COL-086 — canExecuteChanged fires after a move, a pageSize change and a source change that alter the index or page count, and not after a no-op.
    func testCol086CanExecuteChangedFollowsPageIndexAndPageCount() {
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        let first = sut.moveToFirstPageCommand
        let next = sut.moveToNextPageCommand
        var firstRaised = 0
        var nextRaised = 0
        first.canExecuteChanged.sink { firstRaised += 1 }.store(in: &cancellables)
        next.canExecuteChanged.sink { nextRaised += 1 }.store(in: &cancellables)

        // A no-op move at index 0 raises nothing
        sut.moveToFirstPage()
        XCTAssertEqual(firstRaised, 0)
        XCTAssertEqual(nextRaised, 0)

        // A move that changes the index raises once on each command
        sut.moveToNextPage()
        XCTAssertEqual(firstRaised, 1)
        XCTAssertEqual(nextRaised, 1)

        // A pageSize change alters pageCount and the index, so both raise
        sut.pageSize = 5
        XCTAssertGreaterThan(firstRaised, 1)
        XCTAssertGreaterThan(nextRaised, 1)

        // A pageSize write that changes nothing raises nothing
        let nextBeforeNoOp = nextRaised
        sut.pageSize = 5
        XCTAssertEqual(nextRaised, nextBeforeNoOp)

        // A source change that shrinks pageCount raises
        let firstBeforeShrink = firstRaised
        sut.setSource(Array(0..<3))
        XCTAssertEqual(sut.pageCount, 1)
        XCTAssertGreaterThan(firstRaised, firstBeforeShrink)
    }

    /// COL-086 — an observed source change (a filtered view's reset) re-evaluates the page commands after the pager clamps its index.
    func testCol086ObservedSourceChangeReevaluatesCommands() throws {
        // Given: 10 items (4 keep, 6 drop), pageSize 3, on the last page (index 3)
        let src = try makeSource((0..<4).map { "keep\($0)" } + (0..<6).map { "drop\($0)" })
        let view = FilteredCompositeVM(src) { _ in true }
        let sut = PagedComposition<ComponentVM>(sourceFiltered: view, pageSize: 3)
        let previous = sut.moveToPreviousPageCommand
        let next = sut.moveToNextPageCommand
        let last = sut.moveToLastPageCommand
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 3)
        XCTAssertFalse(next.canExecute())
        XCTAssertFalse(last.canExecute())
        XCTAssertTrue(previous.canExecute())
        var raised = 0
        last.canExecuteChanged.sink { raised += 1 }.store(in: &cancellables)

        // A predicate that leaves 4 items: pageCount 2, the index clamps to 1
        view.setPredicate { $0.name.hasPrefix("keep") }
        XCTAssertEqual(sut.pageCount, 2)
        XCTAssertEqual(sut.currentPageIndex, 1)
        XCTAssertGreaterThan(raised, 0)
        XCTAssertFalse(next.canExecute())
        XCTAssertFalse(last.canExecute())
        XCTAssertTrue(previous.canExecute())
    }

    /// COL-086 — after dispose every page command is inert: canExecute is false, execute moves nothing, a command built before dispose completes its canExecuteChanged, and a command read after dispose is inert too.
    func testCol086CommandsAreInertAfterDispose() {
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        let next = sut.moveToNextPageCommand
        next.execute()
        XCTAssertEqual(sut.currentPageIndex, 1)
        var completions = 0
        next.canExecuteChanged
            .sink(
                receiveCompletion: { _ in completions += 1 },
                receiveValue: { _ in }
            )
            .store(in: &cancellables)

        sut.dispose()
        XCTAssertEqual(completions, 1)
        XCTAssertFalse(next.canExecute())
        next.execute()
        XCTAssertEqual(sut.currentPageIndex, 1)

        // A command first read after dispose is disposed too
        let previous = sut.moveToPreviousPageCommand
        XCTAssertFalse(previous.canExecute())
        previous.execute()
        XCTAssertEqual(sut.currentPageIndex, 1)
    }

    // ── Refresh by source change (COL-087) ───────────────────────────────────

    /// COL-087 — after the stored copy shrinks through setSource, the pager clamps the index and publishes pageCount, currentPageIndex and items, in that order.
    func testCol087SetSourceShrinkClampsAndPublishesPageCountIndexAndItems() {
        // Given: 10 items, pageSize 3, on the last page (index 3)
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        sut.moveToLastPage()
        XCTAssertEqual(sut.currentPageIndex, 3)
        var names: [String] = []
        sut.propertyChanged.sink { names.append($0) }.store(in: &cancellables)

        // When: the stored copy shrinks to 4 items
        sut.setSource(Array(0..<4))

        // Then: pageCount 2, the index clamps to 1, and items is the last page
        XCTAssertEqual(sut.pageCount, 2)
        XCTAssertEqual(sut.currentPageIndex, 1)
        XCTAssertEqual(sut.items, [3])
        XCTAssertEqual(names, ["pageCount", "currentPageIndex", "items"])
    }

    /// COL-087 — a source shrink that leaves the index in range publishes pageCount and items, but not currentPageIndex.
    func testCol087ShrinkWithinRangePublishesNoIndex() {
        // Given: 10 items, pageSize 3, on the first page
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        var names: [String] = []
        sut.propertyChanged.sink { names.append($0) }.store(in: &cancellables)

        // When: the stored copy shrinks to 5 items; the index 0 stays in range
        sut.setSource(Array(0..<5))

        XCTAssertEqual(sut.pageCount, 2)
        XCTAssertEqual(sut.currentPageIndex, 0)
        XCTAssertEqual(names, ["pageCount", "items"])
    }

    /// COL-087 — after dispose, setSource changes no state and publishes nothing; the propertyChanged stream completes.
    func testCol087SetSourceAfterDisposeChangesNothing() {
        let sut = PagedComposition<Int>(source: Array(0..<10), pageSize: 3)
        sut.moveToLastPage()
        var events: [String] = []
        sut.propertyChanged
            .sink(
                receiveCompletion: { _ in events.append("completed") },
                receiveValue: { events.append($0) }
            )
            .store(in: &cancellables)

        sut.dispose()
        sut.setSource(Array(0..<4))

        XCTAssertEqual(sut.pageCount, 4)
        XCTAssertEqual(sut.currentPageIndex, 3)
        XCTAssertEqual(events, ["completed"])
    }
}
