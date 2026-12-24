import Combine
import VMx
//
// NoteFormVMTests — scenario tests for NoteFormVM.
//
// Ports NotesShowcase.Tests/ViewModels/NoteFormVMTests.cs (C# Avalonia flavor).
// No conformance-ID markers (scenario IDs live in THEME-00x only).
//
import XCTest

@testable import NotesShowcaseCore

// MARK: - Recorders

/// Reference-type recorder for `PropertyChangedMessage`s emitted by a specific sender.
private final class PropertyChangedRecorder {
    var propertyNames: [String] = []
    var cancellables = Set<AnyCancellable>()
}

/// Thread-safe recorder for notifications observed on a hub's `pending` stream.
///
/// The "Saved …" notification posts from a detached Task, so the `pending`
/// sink fires on that Task's executor while assertions read on the test
/// executor. A lock serialises both sides.
private final class NotificationMessageRecorder {
    private let lock = NSLock()
    private var _messages: [String] = []
    var cancellables = Set<AnyCancellable>()

    /// Replace the recorded messages with the latest `pending` snapshot.
    func record(_ snapshot: [VMx.Notification]) {
        lock.lock()
        defer { lock.unlock() }
        _messages = snapshot.map(\.message)
    }

    /// Snapshot copy of the recorded messages.
    var messages: [String] {
        lock.lock()
        defer { lock.unlock() }
        return _messages
    }
}

/// Repository whose first `saveNote` stays pending until the test releases it.
/// Later saves and every read go straight to a zero-delay in-memory store, so
/// an extra save is counted instead of hanging the test. It also counts the
/// `loadAll` calls a post-save tag refresh makes.
private actor PendingSaveRepository: NoteRepository {
    private let store = InMemoryNoteRepository(
        seed: SeedData.build(),
        loadAllDelay: 0,
        loadNotesDelay: 0,
        saveNoteDelay: 0
    )
    private(set) var savedTitles: [String] = []
    private(set) var loadAllCalls = 0
    private var saveStarted = false
    private var startWaiters: [CheckedContinuation<Void, Never>] = []
    private var pendingSave: CheckedContinuation<Void, Never>?

    func waitForPendingSave() async {
        if saveStarted { return }
        await withCheckedContinuation { startWaiters.append($0) }
    }

    func releasePendingSave() {
        pendingSave?.resume()
        pendingSave = nil
    }

    func saveNote(_ note: NoteModel) async throws {
        savedTitles.append(note.title)
        if !saveStarted {
            saveStarted = true
            let waiters = startWaiters
            startWaiters.removeAll()
            waiters.forEach { $0.resume() }
            await withCheckedContinuation { pendingSave = $0 }
        }
        try await store.saveNote(note)
    }

    func loadAll() async throws -> (notebooks: [NotebookModel], notes: [NoteModel]) {
        loadAllCalls += 1
        return try await store.loadAll()
    }

    func loadNotes(notebookId: String) async throws -> [NoteModel] {
        try await store.loadNotes(notebookId: notebookId)
    }

    func searchNotes(
        term: String,
        token: String?,
        pageSize: Int
    ) async throws -> (items: [NoteModel], nextToken: String?) {
        try await store.searchNotes(term: term, token: token, pageSize: pageSize)
    }

    func deleteNote(id: String) async throws { try await store.deleteNote(id: id) }
    func addNotebook(_ notebook: NotebookModel) async throws {
        try await store.addNotebook(notebook)
    }
    func export(
        notebooks: [NotebookModel],
        notes: [NoteModel],
        path: String
    ) async throws {
        try await store.export(notebooks: notebooks, notes: notes, path: path)
    }
}

private struct SaveFailure: Error {}

/// Writes each save when it starts, then holds its answer until the test
/// releases that save, so saves can settle out of order (#1379).
private actor WriteFirstRepository: NoteRepository {
    private let store = InMemoryNoteRepository(
        seed: SeedData.build(),
        loadAllDelay: 0,
        loadNotesDelay: 0,
        saveNoteDelay: 0
    )
    private var held: [CheckedContinuation<Void, Never>?] = []
    /// Indexes of the saves that throw when released, before they write.
    private var failing: Set<Int> = []

    var heldCount: Int { held.count }

    func fail(_ index: Int) { failing.insert(index) }

    func release(_ index: Int) {
        let continuation = held[index]
        held[index] = nil
        continuation?.resume()
    }

    func saveNote(_ note: NoteModel) async throws {
        let index = held.count
        let fails = failing.contains(index)
        if !fails { try await store.saveNote(note) }
        await withCheckedContinuation { held.append($0) }
        if fails { throw SaveFailure() }
    }

    func loadAll() async throws -> (notebooks: [NotebookModel], notes: [NoteModel]) {
        try await store.loadAll()
    }

    func loadNotes(notebookId: String) async throws -> [NoteModel] {
        try await store.loadNotes(notebookId: notebookId)
    }

    func searchNotes(
        term: String,
        token: String?,
        pageSize: Int
    ) async throws -> (items: [NoteModel], nextToken: String?) {
        try await store.searchNotes(term: term, token: token, pageSize: pageSize)
    }

    func deleteNote(id: String) async throws { try await store.deleteNote(id: id) }
    func addNotebook(_ notebook: NotebookModel) async throws {
        try await store.addNotebook(notebook)
    }
    func export(
        notebooks: [NotebookModel],
        notes: [NoteModel],
        path: String
    ) async throws {
        try await store.export(notebooks: notebooks, notes: notes, path: path)
    }
}

/// Records the notes that `onSaved` publishes, from any thread.
private final class SavedRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var _titles: [String] = []
    var cancellables = Set<AnyCancellable>()

    func record(_ note: NoteModel) { lock.withLock { _titles.append(note.title) } }
    var titles: [String] { lock.withLock { _titles } }
}

// MARK: - NoteFormVMTests

@MainActor
final class NoteFormVMTests: XCTestCase {

    // MARK: - Helpers

    private func build() throws -> (NoteFormVM, InMemoryNoteRepository) {
        let hub = MessageHub()
        let repo = InMemoryNoteRepository(
            seed: SeedData.build(),
            loadAllDelay: 0,
            loadNotesDelay: 0,
            saveNoteDelay: 0
        )
        let form = try NoteFormVM.builder()
            .name("form")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .repository(repo)
            .build()
        try form.construct()
        return (form, repo)
    }

    private func sampleNote(title: String = "Hello") -> NoteModel {
        NoteModel(
            id: "note-01", notebookId: "nb-reviews", title: title,
            tags: [], body: "", starred: false,
            createdAt: Date(), updatedAt: Date()
        )
    }

    /// A form over `repo` with a notification hub whose pending notifications
    /// `notifications` records.
    private func buildPendingSaveForm(
        _ repo: PendingSaveRepository,
        notifications: NotificationMessageRecorder
    ) throws -> NoteFormVM {
        let notificationHub = NotificationHub()
        notificationHub.pending
            .sink { [weak notifications] snapshot in notifications?.record(snapshot) }
            .store(in: &notifications.cancellables)
        let form = try NoteFormVM.builder()
            .name("form")
            .services(hub: MessageHub(), dispatcher: ImmediateDispatcher.shared)
            .repository(repo)
            .notificationHub(notificationHub)
            .build()
        try form.construct()
        return form
    }

    /// Polls `condition` for up to `attempts` milliseconds.
    private func waitUntil(_ condition: @escaping () -> Bool, attempts: Int = 100) async {
        for _ in 0..<attempts {
            if condition() { return }
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
    }

    /// Subscribes a `PropertyChangedRecorder` to all `PropertyChangedMessage`s
    /// on the form's hub that were sent by `form`.
    private func capture(form: NoteFormVM) -> PropertyChangedRecorder {
        let recorder = PropertyChangedRecorder()
        form.hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .filter { [weak form] msg in
                guard let form else { return false }
                return msg.sender === form
            }
            .sink { [weak recorder] msg in recorder?.propertyNames.append(msg.propertyName) }
            .store(in: &recorder.cancellables)
        return recorder
    }

    // MARK: - Bind / dirty

    func testBindTo_snapshotsAndClearsDirty() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        XCTAssertFalse(form.isDirty)
        XCTAssertEqual("Hello", form.snapshot.title)
    }

    func testMutatingDraft_setsDirtyTrue() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        form.draft = form.draft.with(title: "Edited")
        XCTAssertTrue(form.isDirty)
        XCTAssertEqual("Edited", form.draft.title)
    }

    func testTagSuggestions_deduplicateMixedCaseCatalogEntries() async throws {
        let (form, repo) = try build()
        try await repo.saveNote(
            NoteModel(
                id: "mixed-tags", notebookId: "nb-work", title: "Tags",
                tags: ["Security", "security"], body: "", starred: false,
                createdAt: Date(), updatedAt: Date()
            ))
        form.bindTo(sampleNote())
        await form.refreshTagSuggestions()

        form.tagDraft = "sec"

        XCTAssertEqual(form.tagSuggestions, ["security"])
    }

    func testALateSearchEmissionCannotReplaceSuggestionsForTheCurrentTerm() async throws {
        // The tag search's debounced emission arrives on the main queue, so one
        // computed for an earlier term can land after the current term's
        // search has applied its result (#550).
        let (form, repo) = try build()
        try await repo.saveNote(
            NoteModel(
                id: "tagged", notebookId: "nb-work", title: "Tags",
                tags: ["security"], body: "", starred: false,
                createdAt: Date(), updatedAt: Date()
            ))
        form.bindTo(sampleNote())
        await form.refreshTagSuggestions()
        form.tagDraft = "sec"
        XCTAssertEqual(form.tagSuggestions, ["security"])

        form.receiveTagSearchResult([])  // computed for the initial empty term

        XCTAssertEqual(
            form.tagSuggestions, ["security"],
            "suggestions must follow the current tag draft"
        )
    }

    // MARK: - Approve

    func testApprove_persistsClearsDirtyAndResnapshots() async throws {
        let (form, repo) = try build()
        let (_, notes) = try await repo.loadAll()
        let note = try XCTUnwrap(notes.first)
        form.bindTo(note)
        XCTAssertFalse(form.isDirty)
        form.draft = form.draft.with(title: "Edited")
        XCTAssertTrue(form.isDirty)

        try await form.approveAsync()

        XCTAssertFalse(form.isDirty)
        XCTAssertEqual("Edited", form.snapshot.title)
        let reloaded = try await repo.loadNotes(notebookId: note.notebookId)
        XCTAssertEqual(
            "Edited",
            reloaded.first(where: { $0.id == note.id })?.title
        )
    }

    func testDoubleSaveWhileTheRepositorySaveIsPending_persistsOnce() async throws {
        // FormVM admits one approval at a time (spec/20-form-vm.md §5.3), and a
        // refused save runs none of the post-save steps.
        let repo = PendingSaveRepository()
        let notifications = NotificationMessageRecorder()
        let form = try buildPendingSaveForm(repo, notifications: notifications)
        form.bindTo(sampleNote(title: "Original"))
        form.title = "Edited"
        let changes = capture(form: form)

        let firstSave = Task { try await form.approveCommand.executeAsync() }
        await repo.waitForPendingSave()

        // The busy command drops a second click. A direct save, as a keyboard
        // shortcut would make, reaches the inner FormVM, which refuses it
        // while the first approval is in flight.
        XCTAssertFalse(form.approveCommand.canExecute())
        form.approveCommand.execute()
        try await form.approveAsync()
        let titlesWhilePending = await repo.savedTitles
        XCTAssertEqual(titlesWhilePending, ["Edited"])
        XCTAssertTrue(form.isDirty, "the refused save changed nothing")
        XCTAssertEqual("Original", form.snapshot.title)
        // The refused save ran no post-save step: these run before
        // `approveAsync` returns, so they would already be recorded. The
        // debounced tag search emits suggestion changes on its own schedule
        // after the title edit, so those two names are not save evidence.
        let draftChanges = changes.propertyNames.filter {
            $0 != "tagSuggestions" && $0 != "tagSuggestionsText"
        }
        XCTAssertEqual(draftChanges, [], "the refused save re-emitted the draft")
        let refreshesWhilePending = await repo.loadAllCalls
        XCTAssertEqual(refreshesWhilePending, 0, "the refused save refreshed tag suggestions")

        await repo.releasePendingSave()
        try await firstSave.value

        let savedTitles = await repo.savedTitles
        XCTAssertEqual(savedTitles, ["Edited"], "the double save persisted once")
        XCTAssertEqual("Edited", form.snapshot.title)
        XCTAssertFalse(form.isDirty)
        XCTAssertTrue(changes.propertyNames.contains("snapshot"))
        let refreshes = await repo.loadAllCalls
        XCTAssertEqual(refreshes, 1)
        // "Saved …" posts from a detached Task: wait for the admitted save's.
        let savedMessage = "Saved \u{201C}Edited\u{201D}"
        await waitUntil { notifications.messages.contains(savedMessage) }
        XCTAssertEqual(notifications.messages, [savedMessage], "only the admitted save posts")
    }

    func testRebindingWhileASaveIsPending_stillCompletesThatSave() async throws {
        // Rebinding retires the pending save's form without disposing it (a
        // disposed form publishes no approval, spec/20-form-vm.md §5.3), so the
        // save still emits `onSaved` for the saved note (the workspace's list
        // row refresh) and toasts it, while the form already shows the next note.
        let repo = PendingSaveRepository()
        let notifications = NotificationMessageRecorder()
        let form = try buildPendingSaveForm(repo, notifications: notifications)
        var savedTitles: [String] = []
        let savedLock = NSLock()
        let savedSubscription = form.onSaved
            .sink { model in savedLock.withLock { savedTitles.append(model.title) } }
        defer { savedSubscription.cancel() }
        form.bindTo(sampleNote(title: "Original"))
        form.title = "Edited"

        let pendingSave = Task { try await form.approveAsync() }
        await repo.waitForPendingSave()
        form.bindTo(
            NoteModel(
                id: "note-02", notebookId: "nb-reviews", title: "Next note",
                tags: [], body: "", starred: false,
                createdAt: Date(), updatedAt: Date()
            ))
        await repo.releasePendingSave()
        try await pendingSave.value

        let persistedTitles = await repo.savedTitles
        XCTAssertEqual(persistedTitles, ["Edited"])
        XCTAssertEqual(
            savedLock.withLock { savedTitles }, ["Edited"], "the save emitted no onSaved")
        let refreshes = await repo.loadAllCalls
        XCTAssertEqual(refreshes, 1, "the save refreshed no tag suggestions")
        XCTAssertEqual("Next note", form.snapshot.title)
        XCTAssertFalse(form.isDirty)
        // "Saved …" posts from a detached Task: wait for it.
        let savedMessage = "Saved \u{201C}Edited\u{201D}"
        await waitUntil { notifications.messages.contains(savedMessage) }
        XCTAssertEqual(notifications.messages, [savedMessage], "the save posted no toast")
    }

    // MARK: - Returning to a note mid-save (#761)

    /// Selects "Standup notes" in a workspace on `repo`, renames it to
    /// "Renamed", starts its save, and selects another note and then the
    /// renamed note again while `repo` holds the save.
    private func renameAndReturnMidSave(
        _ repo: PendingSaveRepository
    ) async throws -> (WorkspaceVM, NoteVM, Task<Void, Error>) {
        let ws = try WorkspaceVM.mainThreadBuilder().repository(repo).build()
        try await ws.constructAsync()
        let note = try XCTUnwrap(
            ws.notesView.visibleItems.first { $0.model.title == "Standup notes" })
        let other = try XCTUnwrap(ws.notesView.visibleItems.first { $0 !== note })
        ws.notesView.current = note
        XCTAssertEqual("Standup notes", ws.noteForm.title)
        ws.noteForm.title = "Renamed"
        let form = ws.noteForm
        let save = Task { try await form.approveAsync() }
        await repo.waitForPendingSave()
        ws.notesView.current = other
        ws.notesView.current = note
        // Before the save settles, the reselected editor shows the pre-save title.
        XCTAssertEqual("Standup notes", ws.noteForm.title)
        return (ws, note, save)
    }

    func testReturningToANoteMidSave_showsTheSavedValues() async throws {
        let repo = PendingSaveRepository()
        let (ws, note, save) = try await renameAndReturnMidSave(repo)
        defer { ws.dispose() }

        await repo.releasePendingSave()
        try await save.value
        await waitUntil { note.model.title == "Renamed" }
        XCTAssertEqual("Renamed", note.model.title, "the list row refreshed")
        // The clean editor shows the saved title once the save settles.
        XCTAssertEqual("Renamed", ws.noteForm.title)
        XCTAssertFalse(ws.noteForm.isDirty)

        // A later save stores the saved title, not the pre-save one.
        ws.noteForm.body = "Body after rename"
        try await ws.noteForm.approveAsync()
        let stored = try await repo.loadAll().notes.first { $0.id == note.model.id }
        XCTAssertEqual("Body after rename", stored?.body)
        XCTAssertEqual("Renamed", stored?.title)
    }

    func testReturningToANoteMidSaveAndEditing_keepsTheUnsavedEdits() async throws {
        let repo = PendingSaveRepository()
        let (ws, note, save) = try await renameAndReturnMidSave(repo)
        defer { ws.dispose() }
        ws.noteForm.body = "Unsaved body"
        XCTAssertTrue(ws.noteForm.isDirty)

        await repo.releasePendingSave()
        try await save.value
        await waitUntil { note.model.title == "Renamed" }
        XCTAssertEqual("Renamed", note.model.title, "the list row refreshed")
        // The settle does not clobber edits made after the return.
        XCTAssertEqual("Unsaved body", ws.noteForm.body)
        XCTAssertTrue(ws.noteForm.isDirty)
    }

    // MARK: - Save order (#1379)

    func testAnOlderSaveThatSettlesLast_keepsTheNewerValues() async throws {
        let repo = WriteFirstRepository()
        let ws = try WorkspaceVM.mainThreadBuilder().repository(repo).build()
        try await ws.constructAsync()
        defer { ws.dispose() }
        let note = try XCTUnwrap(ws.notesView.visibleItems.first)
        let other = try XCTUnwrap(ws.notesView.visibleItems.first { $0 !== note })
        let noteId = note.model.id
        let form = ws.noteForm

        // The approve command admits one run at a time, so the test starts
        // each save through approveAsync, as a second Save path can.
        ws.notesView.current = note
        form.title = "Older title"
        let saveA = Task { try await form.approveAsync() }
        await waitUntilAsync { await repo.heldCount == 1 }
        // Leave the note and return while save A is held, then start save B.
        ws.notesView.current = other
        ws.notesView.current = note
        XCTAssertNotEqual("Older title", form.title)
        form.title = "Newer title"
        let saveB = Task { try await form.approveAsync() }
        await waitUntilAsync { await repo.heldCount == 2 }

        // The newer save settles first, then the older one.
        await repo.release(1)
        try await saveB.value
        await repo.release(0)
        try await saveA.value

        XCTAssertEqual("Newer title", form.title)
        XCTAssertFalse(form.isDirty)
        await waitUntil { note.model.title == "Newer title" }
        XCTAssertEqual("Newer title", note.model.title, "the list row shows the newer save")

        // A later save stores the newer values.
        form.body = "Body after both saves"
        let saveC = Task { try await form.approveAsync() }
        await waitUntilAsync { await repo.heldCount == 3 }
        await repo.release(2)
        try await saveC.value
        let stored = try await repo.loadAll().notes.first { $0.id == noteId }
        XCTAssertEqual("Newer title", stored?.title)
        XCTAssertEqual("Body after both saves", stored?.body)
    }

    func testAnOlderSave_showsWhenTheNewerSaveFails() async throws {
        // The newer save fails and the older one succeeds, in both settle
        // orders. The list row shows the older save's values, which the
        // repository keeps.
        for olderSettlesFirst in [true, false] {
            try await assertAnOlderSaveShowsWhenTheNewerSaveFails(
                olderSettlesFirst: olderSettlesFirst)
        }
    }

    private func assertAnOlderSaveShowsWhenTheNewerSaveFails(olderSettlesFirst: Bool) async throws {
        let repo = WriteFirstRepository()
        await repo.fail(1)
        let ws = try WorkspaceVM.mainThreadBuilder().repository(repo).build()
        try await ws.constructAsync()
        defer { ws.dispose() }
        let note = try XCTUnwrap(ws.notesView.visibleItems.first)
        let other = try XCTUnwrap(ws.notesView.visibleItems.first { $0 !== note })
        let noteId = note.model.id
        let form = ws.noteForm

        ws.notesView.current = note
        form.title = "Older title"
        let saveA = Task { try? await form.approveAsync() }
        await waitUntilAsync { await repo.heldCount == 1 }
        ws.notesView.current = other
        ws.notesView.current = note
        form.title = "Newer title"
        let saveB = Task { try? await form.approveAsync() }
        await waitUntilAsync { await repo.heldCount == 2 }

        let order = olderSettlesFirst ? [(0, saveA), (1, saveB)] : [(1, saveB), (0, saveA)]
        for (index, save) in order {
            await repo.release(index)
            await save.value
        }

        let stored = try await repo.loadAll().notes.first { $0.id == noteId }
        XCTAssertEqual("Older title", stored?.title, "olderSettlesFirst: \(olderSettlesFirst)")
        await waitUntil { note.model.title == "Older title" }
        XCTAssertEqual(
            "Older title", note.model.title,
            "the list row shows the older save; olderSettlesFirst: \(olderSettlesFirst)"
        )
        // The failed save keeps its unsaved edits in the editor.
        XCTAssertEqual("Newer title", form.title)
    }

    func testASaveAdoptedOnADeferredForeground_showsOnlyAfterTheForegroundRuns() async throws {
        // #1379: the workspace runs adoptSaved through the foreground
        // dispatcher. A deferred dispatcher shows that path.
        let repo = PendingSaveRepository()
        let dispatcher = ManualDispatcher()
        let form = try NoteFormVM.builder()
            .name("form")
            .services(hub: MessageHub(), dispatcher: dispatcher)
            .repository(repo)
            .build()
        try form.construct()
        defer { form.dispose() }
        let saved = SavedRecorder()
        form.onSaved
            .sink { [saved] note in saved.record(note) }
            .store(in: &saved.cancellables)
        let notes = SeedData.build().notes
        let note = try XCTUnwrap(notes.first { $0.title == "Standup notes" })
        let other = try XCTUnwrap(notes.first { $0.id != note.id })

        form.bindTo(note)
        form.title = "Renamed"
        let finished = SavedRecorder()
        let save = Task {
            try await form.approveAsync()
            finished.record(note)
        }
        await repo.waitForPendingSave()
        // Leave the note and return while the save is held.
        form.bindTo(other)
        form.bindTo(note)
        await repo.releasePendingSave()
        await waitUntil { saved.titles == ["Renamed"] }

        // The save settled, but its foreground work has not run yet.
        XCTAssertEqual(["Renamed"], saved.titles)
        XCTAssertEqual("Standup notes", form.title)

        dispatcher.flushForeground()
        XCTAssertEqual("Renamed", form.title)
        XCTAssertFalse(form.isDirty)

        // Let the rest of the approval run on the deferred foreground.
        for _ in 0..<2_000 where finished.titles.isEmpty {
            dispatcher.flushForeground()
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
        // Fail here, not in a hang, when the approval never finished.
        XCTAssertFalse(finished.titles.isEmpty, "the approval finished on the deferred foreground")
        guard !finished.titles.isEmpty else {
            save.cancel()
            return
        }
        try await save.value
        XCTAssertEqual("Renamed", form.title)
    }

    private func waitUntilAsync(
        _ condition: @escaping () async -> Bool,
        attempts: Int = 1_000
    ) async {
        for _ in 0..<attempts {
            if await condition() { return }
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
    }

    // MARK: - Deny

    func testDeny_revertsDraftToSnapshot() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: "Original"))
        form.draft = form.draft.with(title: "Changed")
        XCTAssertTrue(form.isDirty)

        form.denyCommand.execute()

        XCTAssertFalse(form.isDirty)
        XCTAssertEqual("Original", form.draft.title)
    }

    // MARK: - ApproveCommand CanExecute

    func testApproveCommand_canExecute_requiresDirtyAndValid() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: "Original"))
        // Not dirty → cannot approve.
        XCTAssertFalse(form.approveCommand.canExecute())
        // Dirty + valid → can approve.
        form.draft = form.draft.with(title: "New title")
        XCTAssertTrue(form.approveCommand.canExecute())
        // Dirty but invalid (empty title) → cannot approve.
        form.draft = form.draft.with(title: "")
        XCTAssertFalse(form.isValid)
        XCTAssertFalse(form.approveCommand.canExecute())
    }

    func testEmptyTitle_makesIsValidFalse() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: ""))
        XCTAssertFalse(form.isValid)
        XCTAssertEqual("Title is required.", form.titleError)
        form.title = "Now valid"
        XCTAssertTrue(form.isValid)
        XCTAssertNil(form.titleError)
    }

    // MARK: - Tags

    func testAddTagCommand_appendsUniqueTagAndClearsTagDraft() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        form.tagDraft = "security"
        form.addTagCommand.execute()
        XCTAssertTrue(form.draft.tags.contains("security"))
        XCTAssertEqual("", form.tagDraft)
        // Idempotent: re-adding the same tag is a no-op.
        form.tagDraft = "security"
        form.addTagCommand.execute()
        XCTAssertEqual(1, form.draft.tags.count)
    }

    func testRemoveTagCommand_removesTag() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote().with(tags: ["a", "b"]))
        form.removeTagCommand.execute("a")
        XCTAssertFalse(form.draft.tags.contains("a"))
        XCTAssertTrue(form.draft.tags.contains("b"))
    }

    func testTagSuggestions_filterWorkspaceTagCatalogThroughSearchableState() async throws {
        let (form, _) = try build()
        form.bindTo(sampleNote().with(tags: []))
        await form.refreshTagSuggestions()

        form.tagDraft = "sec"

        XCTAssertEqual(["security"], form.tagSuggestions)
        XCTAssertEqual("security", form.tagSuggestionsText)
    }

    func testTagSuggestions_omitTagsAlreadyOnDraft() async throws {
        let (form, _) = try build()
        form.bindTo(sampleNote().with(tags: ["security"]))
        await form.refreshTagSuggestions()

        form.tagDraft = "sec"

        XCTAssertEqual([], form.tagSuggestions)
        XCTAssertEqual("", form.tagSuggestionsText)
    }

    // MARK: - Editor Mode

    func testEditorMode_defaultsToEditAndSwitchesThroughDiscriminatorVM() throws {
        let (form, _) = try build()
        XCTAssertEqual("edit", form.editorMode)
        XCTAssertTrue(form.isEditMode)
        XCTAssertFalse(form.isPreviewMode)
        XCTAssertFalse(form.showEditModeCommand.canExecute())
        XCTAssertTrue(form.showPreviewModeCommand.canExecute())

        form.showPreviewModeCommand.execute()

        XCTAssertEqual("preview", form.editorMode)
        XCTAssertFalse(form.isEditMode)
        XCTAssertTrue(form.isPreviewMode)
        XCTAssertTrue(form.showEditModeCommand.canExecute())
        XCTAssertFalse(form.showPreviewModeCommand.canExecute())
    }

    // MARK: - Two-way scalar setter parity

    func testSettingTitleScalar_flipsDirtyTrueAndEnablesApproveCommand() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: "Original"))
        XCTAssertFalse(form.isDirty)
        XCTAssertFalse(form.approveCommand.canExecute())

        form.title = "Edited"

        XCTAssertEqual("Edited", form.title)
        XCTAssertEqual("Edited", form.draft.title)
        XCTAssertTrue(form.isDirty)
        XCTAssertTrue(form.approveCommand.canExecute())
    }

    func testSettingTitleBackToSnapshotValue_flipsDirtyFalse() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: "Original"))
        form.title = "Edited"
        XCTAssertTrue(form.isDirty)

        form.title = "Original"

        XCTAssertFalse(form.isDirty)
        XCTAssertFalse(form.approveCommand.canExecute())
    }

    func testSettingBodyAndStarred_roundTripIntoDraft() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        form.body = "New body content"
        form.starred = true
        XCTAssertEqual("New body content", form.draft.body)
        XCTAssertTrue(form.draft.starred)
        XCTAssertTrue(form.isDirty)
    }

    func testSettingTitleToSameValue_isNoOp() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote(title: "Hello"))
        form.title = "Hello"
        XCTAssertFalse(form.isDirty)
    }

    func testScalarSetters_emitPropertyChangedMessageOnHub() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        let recorder = capture(form: form)

        form.title = "T2"
        form.body = "B2"
        form.starred = true

        XCTAssertTrue(
            recorder.propertyNames.contains("title"),
            "Expected 'title' in \(recorder.propertyNames)"
        )
        XCTAssertTrue(
            recorder.propertyNames.contains("body"),
            "Expected 'body' in \(recorder.propertyNames)"
        )
        XCTAssertTrue(
            recorder.propertyNames.contains("starred"),
            "Expected 'starred' in \(recorder.propertyNames)"
        )
    }

    func testScalarSetters_areNoOpsWhenNoNoteIsBound() throws {
        let (form, _) = try build()
        // Pre-bind: no inner FormVM yet — setters must safely no-op.
        form.title = "ignored"
        form.body = "ignored"
        form.starred = true
        XCTAssertFalse(form.isDirty)
    }

    // MARK: - BindTo emits PropertyChanged for command references

    func testBindTo_emitsPropertyChangedForApproveCommandAndDenyCommand() throws {
        let (form, _) = try build()
        let recorder = capture(form: form)

        form.bindTo(sampleNote())

        XCTAssertTrue(
            recorder.propertyNames.contains("approveCommand"),
            "Expected 'approveCommand' in \(recorder.propertyNames)"
        )
        XCTAssertTrue(
            recorder.propertyNames.contains("denyCommand"),
            "Expected 'denyCommand' in \(recorder.propertyNames)"
        )
    }

    // MARK: - TagsText

    func testTagsText_rendersCommaJoinedTagList() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote().with(tags: ["alpha", "beta"]))
        XCTAssertEqual("alpha, beta", form.tagsText)
    }

    // MARK: - Unbind

    func testUnbind_clearsTagDraftBuffer() throws {
        let (form, _) = try build()
        form.bindTo(sampleNote())
        form.tagDraft = "secur"
        XCTAssertEqual("secur", form.tagDraft)

        form.unbind()

        XCTAssertEqual("", form.tagDraft)
        XCTAssertFalse(form.hasBoundNote)
    }

    // MARK: - Notification

    func testApproveAsync_publishesSavedNotification() async throws {
        let hub = MessageHub()
        let repo = InMemoryNoteRepository(
            seed: SeedData.build(),
            loadAllDelay: 0,
            loadNotesDelay: 0,
            saveNoteDelay: 0
        )
        let notificationHub = NotificationHub()
        var observed: [VMx.Notification] = []
        var cancellables = Set<AnyCancellable>()
        notificationHub.pending
            .sink { snapshot in observed = snapshot }
            .store(in: &cancellables)

        let form = try NoteFormVM.builder()
            .name("form")
            .services(hub: hub, dispatcher: ImmediateDispatcher.shared)
            .repository(repo)
            .notificationHub(notificationHub)
            .build()
        try form.construct()

        let (_, notes) = try await repo.loadAll()
        let note = try XCTUnwrap(notes.first)
        form.bindTo(note)
        form.title = "Edited title"

        try await form.approveAsync()
        // The saved notification posts via a detached Task (awaiting
        // NotificationHub.post would suspend until the toast resolves), so
        // poll briefly for its arrival.
        for _ in 0..<50
        where !observed.contains(where: {
            $0.message.contains("Saved") && $0.message.contains("Edited title")
        }) {
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
        XCTAssertTrue(
            observed.contains(where: {
                $0.message.contains("Saved") && $0.message.contains("Edited title")
            }),
            "Expected 'Saved … Edited title' notification; got \(observed.map { $0.message })"
        )
    }
}
