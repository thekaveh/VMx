import Combine
import VMx
//
// NotesViewVMTests — scenario tests for NotesViewVM.
//
// Ports NotesShowcase.Tests/ViewModels/NotesViewVMTests.cs (C# Avalonia flavor).
// No conformance-ID markers (scenario IDs live in THEME-00x only).
//
// Search determinism: SearchableState debounce is bypassed by calling `search()`
// after setting `searchTerm`; this triggers the `forceSearchSubject` path, which
// fires the `filtered` sink synchronously (no scheduler involvement).
//
import XCTest

@testable import NotesShowcaseCore

// MARK: - Helpers

private func makeRepo(
    loadNotesDelay: TimeInterval = 0,
    saveNoteDelay: TimeInterval = 0,
    deleteNoteDelay: TimeInterval = 0
) -> InMemoryNoteRepository {
    InMemoryNoteRepository(
        seed: SeedData.build(),
        loadAllDelay: 0,
        loadNotesDelay: loadNotesDelay,
        saveNoteDelay: saveNoteDelay,
        deleteNoteDelay: deleteNoteDelay
    )
}

private func buildVM(
    repo: any NoteRepository,
    pageSize: Int = 5
) throws -> NotesViewVM {
    let hub = MessageHub()
    let dispatcher = ImmediateDispatcher.shared
    return try NotesViewVM.builder()
        .name("notes")
        .services(hub: hub, dispatcher: dispatcher)
        .repository(repo)
        .pageSize(pageSize)
        // Tests drive search through the immediate `vm.search()` path. Keep the
        // debounced path idle for the test's lifetime: the search scheduler
        // defaults to `DispatchQueue.main`, and Combine re-emits the initial
        // term after the debounce, which would re-run the view on the main
        // thread while the async test body mutates the VM off-main.
        .searchDebounce(.seconds(3600))
        .build()
}

private actor ControlledLoadRepository: NoteRepository {
    private let seed = SeedData.build()
    private var firstLoadStarted = false
    private var startWaiters: [CheckedContinuation<Void, Never>] = []
    private var firstLoadGate: CheckedContinuation<Void, Never>?

    func waitForFirstLoad() async {
        if firstLoadStarted { return }
        await withCheckedContinuation { startWaiters.append($0) }
    }

    func releaseFirstLoad() {
        firstLoadGate?.resume()
        firstLoadGate = nil
    }

    func loadNotes(notebookId: String) async throws -> [NoteModel] {
        if notebookId == "nb-reviews" && !firstLoadStarted {
            firstLoadStarted = true
            let waiters = startWaiters
            startWaiters.removeAll()
            waiters.forEach { $0.resume() }
            await withCheckedContinuation { firstLoadGate = $0 }
        }
        return seed.notes.filter { $0.notebookId == notebookId }
    }

    func loadAll() async throws -> (notebooks: [NotebookModel], notes: [NoteModel]) {
        seed
    }

    func searchNotes(
        term: String,
        token: String?,
        pageSize: Int
    ) async throws -> (items: [NoteModel], nextToken: String?) {
        fatalError("not used")
    }

    func saveNote(_ note: NoteModel) async throws { fatalError("not used") }
    func deleteNote(id: String) async throws { fatalError("not used") }
    func addNotebook(_ notebook: NotebookModel) async throws { fatalError("not used") }
    func export(
        notebooks: [NotebookModel],
        notes: [NoteModel],
        path: String
    ) async throws { fatalError("not used") }
}

/// Loads every notebook from the in-memory seed, except that loading
/// `failingNotebookId` throws.
private struct LoadFailingRepository: NoteRepository {
    private struct LoadFailure: Error {}
    private let inner = makeRepo()
    let failingNotebookId: String

    func loadAll() async throws -> (notebooks: [NotebookModel], notes: [NoteModel]) {
        try await inner.loadAll()
    }

    func loadNotes(notebookId: String) async throws -> [NoteModel] {
        if notebookId == failingNotebookId { throw LoadFailure() }
        return try await inner.loadNotes(notebookId: notebookId)
    }

    func searchNotes(
        term: String,
        token: String?,
        pageSize: Int
    ) async throws -> (items: [NoteModel], nextToken: String?) {
        try await inner.searchNotes(term: term, token: token, pageSize: pageSize)
    }

    func saveNote(_ note: NoteModel) async throws { try await inner.saveNote(note) }
    func deleteNote(id: String) async throws { try await inner.deleteNote(id: id) }
    func addNotebook(_ notebook: NotebookModel) async throws {
        try await inner.addNotebook(notebook)
    }
    func export(
        notebooks: [NotebookModel],
        notes: [NoteModel],
        path: String
    ) async throws {
        try await inner.export(notebooks: notebooks, notes: notes, path: path)
    }
}

private func buildAndBind(
    notebookId: String = "nb-reviews",
    pageSize: Int = 5
) async throws -> (NotesViewVM, InMemoryNoteRepository) {
    let repo = makeRepo()
    let vm = try buildVM(repo: repo, pageSize: pageSize)
    try vm.construct()
    await vm.bindTo(notebookId: notebookId)
    return (vm, repo)
}

/// The two notes of the cross-flavor search-rule tests (#1330): note A is
/// "Auth migration plan" (tags security, q2) and note B is "Standup notes"
/// (no tags), with their seed bodies, both in "nb-reviews".
func searchRuleRepository() -> InMemoryNoteRepository {
    let seed = SeedData.build()
    let picked = seed.notes
        .filter { $0.id == "note-02" || $0.id == "note-08" }
        .map { $0.with(notebookId: "nb-reviews") }
    return InMemoryNoteRepository(
        seed: (seed.notebooks, picked),
        loadAllDelay: 0,
        loadNotesDelay: 0
    )
}

/// Each query of the search-rule tests and the titles it matches. The term is
/// trimmed, an empty term matches every note, and a note matches when its
/// title, its body or one tag contains the term, ignoring case.
let searchRuleCases: [(query: String, titles: [String])] = [
    ("plan ", ["Auth migration plan"]),
    ("  ", ["Auth migration plan", "Standup notes"]),
    ("notes (seed", []),
]

// MARK: - NotesViewVMTests

final class NotesViewVMTests: XCTestCase {

    // MARK: - bindTo

    func testBindTo_loads_notes_for_the_notebook() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        XCTAssertFalse(vm.visibleItems.isEmpty, "Expected non-empty visible items after bindTo")
        XCTAssertTrue(
            vm.filteredItems.allSatisfy { $0.model.notebookId == "nb-reviews" },
            "All filtered items should belong to nb-reviews"
        )
        XCTAssertEqual("nb-reviews", vm.boundNotebookId)
    }

    // MARK: - Paging

    func testPageSize5_yields_two_pages_for_seven_reviews_notes() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews", pageSize: 5)
        // nb-reviews has 7 notes → ceil(7/5) = 2 pages.
        XCTAssertEqual(2, vm.pageCount, "Expected 2 pages for 7 notes with page size 5")
        XCTAssertEqual(5, vm.visibleItems.count, "First page should have 5 items")
        vm.moveToNextPageCommand.execute()
        XCTAssertEqual(2, vm.visibleItems.count, "Second page should have the remaining 2 items")
    }

    func testPagination_no_op_at_boundaries() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let first = vm.currentPageIndex
        XCTAssertFalse(vm.moveToFirstPageCommand.canExecute())
        XCTAssertFalse(vm.moveToPreviousPageCommand.canExecute())
        XCTAssertTrue(vm.moveToNextPageCommand.canExecute())
        XCTAssertTrue(vm.moveToLastPageCommand.canExecute())
        vm.moveToFirstPageCommand.execute()  // already at page 0
        XCTAssertEqual(first, vm.currentPageIndex)

        vm.moveToLastPageCommand.execute()
        let last = vm.currentPageIndex
        XCTAssertTrue(vm.moveToFirstPageCommand.canExecute())
        XCTAssertTrue(vm.moveToPreviousPageCommand.canExecute())
        XCTAssertFalse(vm.moveToNextPageCommand.canExecute())
        XCTAssertFalse(vm.moveToLastPageCommand.canExecute())
        vm.moveToNextPageCommand.execute()  // already at last page
        XCTAssertEqual(last, vm.currentPageIndex)
    }

    func testMoveToNextPage_and_back_works() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews", pageSize: 5)
        XCTAssertEqual(0, vm.currentPageIndex)
        vm.moveToNextPageCommand.execute()
        XCTAssertEqual(1, vm.currentPageIndex)
        vm.moveToPreviousPageCommand.execute()
        XCTAssertEqual(0, vm.currentPageIndex)
    }

    func testPageLabel_reflects_current_page_and_count() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews", pageSize: 5)
        XCTAssertEqual("Page 1 of 2", vm.pageLabel)
        XCTAssertEqual("Page 1 of 2", try vm.pageLabelDerived.value)
        vm.moveToNextPageCommand.execute()
        XCTAssertEqual("Page 2 of 2", vm.pageLabel)
        XCTAssertEqual("Page 2 of 2", try vm.pageLabelDerived.value)
    }

    // MARK: - Starred filter

    func testShowStarredOnly_restricts_to_starred_notes() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        vm.showStarredOnly = true
        XCTAssertTrue(
            vm.filteredItems.allSatisfy { $0.starred },
            "Only starred notes should be visible"
        )
        // nb-reviews has 2 starred notes per SeedData.
        XCTAssertFalse(vm.filteredItems.isEmpty, "Expected at least one starred note")
    }

    func testShowStarredOnly_false_restores_all_notes() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        vm.showStarredOnly = true
        let starredCount = vm.filteredItems.count
        vm.showStarredOnly = false
        XCTAssertTrue(
            vm.filteredItems.count > starredCount,
            "Disabling starred filter should show more notes"
        )
    }

    // MARK: - Custom filter predicate

    func testFilter_predicate_restricts_visible_items() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        vm.filter = { $0.title.contains("Q1") }
        XCTAssertEqual(1, vm.filteredItems.count)
        XCTAssertTrue(vm.filteredItems[0].title.contains("Q1"))
        vm.filter = nil
        XCTAssertTrue(vm.filteredItems.count > 1, "Clearing filter should restore all notes")
    }

    func testIsEmpty_true_when_filter_excludes_everything() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        XCTAssertFalse(try vm.isEmptyDerived.value)
        vm.filter = { _ in false }
        XCTAssertTrue(vm.isEmpty)
        XCTAssertTrue(try vm.isEmptyDerived.value)
        XCTAssertTrue(vm.visibleItems.isEmpty)
    }

    // MARK: - Search

    func testSearch_filters_by_title_match() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let before = vm.filteredItems.count
        XCTAssertTrue(before > 1, "Precondition: multiple notes loaded")

        vm.searchTerm = "Q1"
        vm.search()  // force-flush past the debounce

        XCTAssertEqual(1, vm.filteredItems.count)
        XCTAssertTrue(vm.filteredItems[0].title.contains("Q1"))
    }

    func testSearch_usesTheSharedRule() async throws {
        let vm = try buildVM(repo: searchRuleRepository())
        try vm.construct()
        await vm.bindTo(notebookId: "nb-reviews")
        defer { vm.dispose() }

        for (query, titles) in searchRuleCases {
            vm.searchTerm = query
            vm.search()
            XCTAssertEqual(titles, vm.filteredItems.map(\.title), "query \(query.debugDescription)")
        }
    }

    func testSearch_empty_term_restores_all() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let before = vm.filteredItems.count
        vm.searchTerm = "Q1"
        vm.search()
        XCTAssertEqual(1, vm.filteredItems.count)

        vm.searchTerm = ""
        vm.search()
        XCTAssertEqual(before, vm.filteredItems.count)
    }

    // MARK: - ADR-0201 §2.1 selection after a refilter or a page change

    /// ADR-0201 §2.1 — a search, the starred filter and a page change never
    /// change `current`; the note is visible again once the filter clears.
    func testSearchStarredFilterAndPageChange_keepCurrent() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews", pageSize: 5)
        let note = try XCTUnwrap(vm.visibleItems.first { $0.title == "Vendor shortlist" })
        vm.current = note

        vm.searchTerm = "Q1"
        vm.search()
        XCTAssertFalse(vm.visibleItems.contains { $0 === note })
        XCTAssertTrue(vm.current === note)
        vm.searchTerm = ""
        vm.search()
        XCTAssertTrue(vm.current === note)
        XCTAssertTrue(vm.visibleItems.contains { $0 === note })

        vm.showStarredOnly = true
        XCTAssertFalse(vm.visibleItems.contains { $0 === note })
        XCTAssertTrue(vm.current === note)
        vm.showStarredOnly = false
        XCTAssertTrue(vm.current === note)
        XCTAssertTrue(vm.visibleItems.contains { $0 === note })

        vm.moveToNextPageCommand.execute()
        XCTAssertFalse(vm.visibleItems.contains { $0 === note })
        XCTAssertTrue(vm.current === note)
        vm.moveToPreviousPageCommand.execute()
        XCTAssertTrue(vm.current === note)
        XCTAssertTrue(vm.visibleItems.contains { $0 === note })
    }

    // MARK: - bindTo to a different notebook

    func testBindTo_different_notebook_swaps_items() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let beforeIds = vm.filteredItems.map { $0.noteId }
        await vm.bindTo(notebookId: "nb-work")
        let afterIds = vm.filteredItems.map { $0.noteId }
        XCTAssertNotEqual(beforeIds, afterIds)
        XCTAssertTrue(
            vm.filteredItems.allSatisfy { $0.model.notebookId == "nb-work" },
            "All filtered items should belong to nb-work after rebind"
        )
    }

    func testBindTo_different_notebook_disposes_the_replaced_notes() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let replaced = vm.inner.snapshot()
        XCTAssertFalse(replaced.isEmpty, "Precondition: notes loaded")

        await vm.bindTo(notebookId: "nb-work")

        XCTAssertTrue(
            replaced.allSatisfy { $0.status == .disposed },
            "Notes of the replaced notebook are disposed"
        )
    }

    func testOverlappingBindTo_onlyLatestRequestCanCommit() async throws {
        let repo = ControlledLoadRepository()
        let vm = try buildVM(repo: repo)
        try vm.construct()
        let transferableVM = FlagshipTransferBox(vm)

        let first = Task { [transferableVM] in
            await transferableVM.value.bindTo(notebookId: "nb-reviews")
        }
        await repo.waitForFirstLoad()
        let second = Task { [transferableVM] in
            await transferableVM.value.bindTo(notebookId: "nb-work")
        }
        await second.value
        await repo.releaseFirstLoad()
        await first.value

        XCTAssertEqual("nb-work", vm.boundNotebookId)
        XCTAssertTrue(
            vm.filteredItems.allSatisfy {
                $0.model.notebookId == "nb-work"
            })
    }

    func testSelectingABA_withTheFirstLoadResolvedLast_keepsTheLatestSelection() async throws {
        let repo = ControlledLoadRepository()
        let vm = try buildVM(repo: repo)
        try vm.construct()
        let transferableVM = FlagshipTransferBox(vm)

        let first = Task { [transferableVM] in
            await transferableVM.value.bindTo(notebookId: "nb-reviews")
        }
        await repo.waitForFirstLoad()
        await vm.bindTo(notebookId: "nb-work")
        await vm.bindTo(notebookId: "nb-reviews")
        let applied = vm.inner.snapshot().map { ObjectIdentifier($0) }
        await repo.releaseFirstLoad()
        await first.value

        XCTAssertEqual("nb-reviews", vm.boundNotebookId)
        XCTAssertEqual(.ready, vm.notesLoadStatus)
        XCTAssertFalse(vm.filteredItems.isEmpty)
        XCTAssertTrue(
            vm.filteredItems.allSatisfy {
                $0.model.notebookId == "nb-reviews"
            })
        XCTAssertEqual(
            applied, vm.inner.snapshot().map { ObjectIdentifier($0) },
            "The late first load must not reinstall the notes")
    }

    // MARK: - Notes load status

    func testPendingNotesLoad_showsLoadingStatusAndText_untilItEnds() async throws {
        let repo = ControlledLoadRepository()
        let vm = try buildVM(repo: repo)
        try vm.construct()
        let transferableVM = FlagshipTransferBox(vm)

        let load = Task { [transferableVM] in
            await transferableVM.value.bindTo(notebookId: "nb-reviews")
        }
        await repo.waitForFirstLoad()
        XCTAssertEqual(.loading, vm.notesLoadStatus)
        XCTAssertEqual("Loading notes…", vm.notesStatusText)

        await repo.releaseFirstLoad()
        await load.value
        XCTAssertEqual(.ready, vm.notesLoadStatus)
        XCTAssertEqual("", vm.notesStatusText)
    }

    func testFailedNotesLoad_endsInErrorWithText_andKeepsTheItems() async throws {
        let vm = try buildVM(repo: LoadFailingRepository(failingNotebookId: "nb-work"))
        try vm.construct()
        await vm.bindTo(notebookId: "nb-reviews")
        let before = vm.inner.snapshot().map { ObjectIdentifier($0) }

        await vm.bindTo(notebookId: "nb-work")

        XCTAssertEqual(.error, vm.notesLoadStatus)
        XCTAssertEqual("Could not load notes.", vm.notesStatusText)
        XCTAssertEqual(
            "nb-reviews", vm.boundNotebookId,
            "A failed load installs nothing and keeps the bound notebook")
        XCTAssertEqual(before, vm.inner.snapshot().map { ObjectIdentifier($0) })

        await vm.bindTo(notebookId: "nb-personal")

        XCTAssertEqual(.ready, vm.notesLoadStatus)
        XCTAssertEqual("", vm.notesStatusText)
        XCTAssertEqual("nb-personal", vm.boundNotebookId)
    }

    // MARK: - Current selection

    func testCurrent_setter_is_idempotent() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let first = vm.visibleItems[0]
        vm.current = first
        XCTAssertTrue(vm.current === first)
        vm.current = first  // idempotent
        XCTAssertTrue(vm.current === first)
        vm.current = nil
        XCTAssertNil(vm.current)
    }

    // MARK: - refreshNote

    func testRefreshNote_re_seats_model_and_recomputes_filter() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        // Grab the first note and apply a title filter that matches its current title.
        let original = vm.filteredItems[0].model
        vm.filter = { $0.title == original.title }
        XCTAssertEqual(1, vm.filteredItems.count)

        // Refresh with a new title — should now fall outside the filter.
        let updated = original.with(title: "RENAMED_\(original.title)")
        vm.refreshNote(updated)

        // The re-seated vm's title no longer matches the filter.
        XCTAssertTrue(
            vm.filteredItems.isEmpty,
            "Updated note should not pass the old title filter")
    }

    // MARK: - Delete

    func testDeleteNote_removes_from_inner_and_clears_current() async throws {
        let repo = makeRepo(deleteNoteDelay: 0)
        let vm = try buildVM(repo: repo, pageSize: 5)
        try vm.construct()
        await vm.bindTo(notebookId: "nb-personal")

        let before = vm.inner.count
        XCTAssertTrue(before > 0, "Precondition: notes loaded")
        let target = vm.inner.at(0)
        vm.current = target

        // Await the same async relay the UI invokes through the synchronous
        // Command surface. Foreground removal completes before this returns.
        let deleteCommand = try XCTUnwrap(target.deleteCommand as? AsyncRelayCommand)
        try await deleteCommand.executeAsync()

        XCTAssertEqual(
            before - 1, vm.inner.count,
            "Inner count should decrement by 1 after delete")
        XCTAssertNil(vm.current, "Current should be cleared when the selected note is deleted")
    }

    func testDeleteNote_disposes_the_removed_note() async throws {
        let repo = makeRepo(deleteNoteDelay: 0)
        let vm = try buildVM(repo: repo, pageSize: 5)
        try vm.construct()
        await vm.bindTo(notebookId: "nb-personal")

        let target = vm.inner.at(0)
        let deleteCommand = try XCTUnwrap(target.deleteCommand as? AsyncRelayCommand)
        try await deleteCommand.executeAsync()

        XCTAssertEqual(target.status, .disposed, "A deleted note is disposed, not only removed")
        XCTAssertFalse(vm.inner.snapshot().contains { $0 === target })
    }

    // MARK: - Reconstruct

    func testReconstruct_keeps_items_via_rebind() async throws {
        let (vm, _) = try await buildAndBind(notebookId: "nb-reviews")
        let before = vm.filteredItems.count
        try vm.reconstruct()
        // After reconstruct, prior items are torn down.
        await vm.bindTo(notebookId: "nb-reviews")
        XCTAssertEqual(
            before, vm.filteredItems.count,
            "Rebind after reconstruct should restore the same item count")
    }

    // MARK: - Global search token paging

    func testRepositorySearchNotes_returnsTokenPagesOverAllNotes() async throws {
        let repo = makeRepo(loadNotesDelay: 0)

        let first = try await repo.searchNotes(term: "review", token: nil, pageSize: 2)

        XCTAssertEqual(2, first.items.count)
        XCTAssertEqual("2", first.nextToken)
        XCTAssertTrue(
            first.items.allSatisfy {
                "\($0.title) \($0.body) \($0.tags.joined(separator: " "))"
                    .lowercased()
                    .contains("review")
            })

        let second = try await repo.searchNotes(
            term: "review",
            token: first.nextToken,
            pageSize: 2
        )
        XCTAssertFalse(second.items.isEmpty)
        XCTAssertNotEqual(first.items[0].id, second.items[0].id)
    }

    func testRepositorySearchNotes_clampsOverflowingOffsetAndPageSize() async throws {
        let repo = makeRepo(loadNotesDelay: 0)

        let first = try await repo.searchNotes(term: "review", token: nil, pageSize: 2)
        let malformed = try await repo.searchNotes(
            term: "review",
            token: "2junk",
            pageSize: 2
        )

        let page = try await repo.searchNotes(
            term: "review",
            token: String(Int.max),
            pageSize: Int.max
        )

        XCTAssertEqual(malformed.items, first.items)
        XCTAssertTrue(page.items.isEmpty)
        XCTAssertNil(page.nextToken)
    }

    func testDirectDispose_releasesLiveNoteChildrenAndBindingState() async throws {
        let vm = try NotesViewVM.builder()
            .name("notes")
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .repository(makeRepo(loadNotesDelay: 0))
            .build()
        try vm.construct()
        await vm.bindTo(notebookId: "nb-personal")
        let children = vm.inner.snapshot()

        vm.dispose()

        XCTAssertFalse(children.isEmpty)
        XCTAssertTrue(children.allSatisfy { $0.status == .disposed })
        XCTAssertEqual(vm.inner.count, 0)
        XCTAssertNil(vm.boundNotebookId)
    }

    func testGlobalSearchVM_refreshes_resetsTerms_andLoadsMore() async throws {
        let repo = makeRepo(loadNotesDelay: 0)
        let vm = try GlobalSearchVM.builder()
            .name("global-search")
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .repository(repo)
            .pageSize(2)
            .build()

        vm.searchTerm = "review"
        try await vm.refreshCommand.executeAsync()
        XCTAssertEqual(2, vm.results.count)
        XCTAssertTrue(vm.hasMore)

        try await vm.loadMoreCommand.executeAsync()
        XCTAssertGreaterThan(vm.results.count, 2)
        let replacedResults = vm.results

        vm.searchTerm = "travel"
        try await vm.refreshCommand.executeAsync()
        XCTAssertTrue(vm.results.allSatisfy { $0.model.notebookId == "nb-personal" })
        let finalResults = vm.results
        vm.dispose()
        XCTAssertTrue((replacedResults + finalResults).allSatisfy { $0.status == .disposed })
    }

    func testGlobalSearchVM_keepsLoadedResults_acrossAnUnchangedTermRefresh() async throws {
        let repo = makeRepo(loadNotesDelay: 0)
        let vm = try GlobalSearchVM.builder()
            .name("global-search")
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .repository(repo)
            .pageSize(1)
            .build()

        vm.searchTerm = "review"
        try await vm.refreshCommand.executeAsync()
        try await vm.loadMoreCommand.executeAsync()
        let loaded = vm.results.map { $0.model.id }
        XCTAssertEqual(2, loaded.count)

        try await vm.refreshCommand.executeAsync()
        XCTAssertEqual(loaded, vm.results.map { $0.model.id })

        try await vm.loadMoreCommand.executeAsync()
        let ids = vm.results.map { $0.model.id }
        XCTAssertEqual(loaded, Array(ids.prefix(2)))
        XCTAssertEqual(3, ids.count)
        XCTAssertEqual(ids.count, Set(ids).count)
        vm.dispose()
    }
}
