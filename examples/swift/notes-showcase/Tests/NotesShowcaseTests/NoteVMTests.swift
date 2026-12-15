import Combine
import VMx
//
// NoteVMTests — scenario tests for NoteVM.
//
// Ports NotesShowcase.Tests/ViewModels/NoteVMTests.cs (C# Avalonia flavor).
// No conformance-ID markers (scenario IDs live in THEME-00x only).
//
import XCTest

@testable import NotesShowcaseCore

// MARK: - Recorders

/// Reference-type recorder for `PropertyChangedMessage`s on a hub.
private final class PropertyChangedRecorder {
    var propertyNames: [String] = []
    var cancellables = Set<AnyCancellable>()
}

/// Reference-type recorder for NoteVM callback invocations.
private final class NoteVMCallbackRecorder {
    var deletedItems: [NoteVM] = []
    var savedItems: [NoteVM] = []
    var closedCount: Int = 0
}

/// Thread-safe recorder for notifications observed on a hub's `pending` stream.
///
/// The `pending` sink fires (via `CurrentValueSubject.send`) on the posting
/// Task's executor, while test assertions read on the test executor. A lock
/// serialises both sides so the read never races the snapshot write — the same
/// cross-executor Swift-array hazard behind the NotesView delete crash.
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

    /// True iff any recorded message satisfies `predicate`.
    func anyMessage(_ predicate: (String) -> Bool) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return _messages.contains(where: predicate)
    }

    /// Snapshot copy of the recorded messages (for failure diagnostics).
    var messages: [String] {
        lock.lock()
        defer { lock.unlock() }
        return _messages
    }
}

private enum PersistenceFailure: Error {
    case diskFull
}

// MARK: - NoteVMTests

/// A delete confirmation that stays open until the test answers it.
private final class PendingDecision: @unchecked Sendable {
    let parked: XCTestExpectation
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Bool, Never>?
    private var answer: Bool?

    init(_ parked: XCTestExpectation) { self.parked = parked }

    func wait() async -> Bool {
        await withCheckedContinuation { continuation in
            lock.lock()
            if let answer {
                lock.unlock()
                continuation.resume(returning: answer)
                return
            }
            self.continuation = continuation
            lock.unlock()
            parked.fulfill()
        }
    }

    func answer(_ value: Bool) {
        lock.lock()
        let continuation = self.continuation
        self.continuation = nil
        if continuation == nil { answer = value }
        lock.unlock()
        continuation?.resume(returning: value)
    }
}

/// Repository whose `deleteNote` stays pending until the test releases it.
/// The released delete then runs against a zero-delay in-memory seed store, so
/// the test can read the store while the delete is parked and after it lands.
private actor PendingDeleteRepository: NoteRepository {
    private let store = InMemoryNoteRepository(
        seed: SeedData.build(),
        loadAllDelay: 0,
        loadNotesDelay: 0,
        saveNoteDelay: 0,
        deleteNoteDelay: 0
    )
    private let deleteStarted: XCTestExpectation
    private var released = false
    private var pendingDelete: CheckedContinuation<Void, Never>?
    /// Ids whose gated delete has completed against the store.
    private(set) var completedDeletes: [String] = []

    init(deleteStarted: XCTestExpectation) {
        self.deleteStarted = deleteStarted
    }

    func releasePendingDelete() {
        released = true
        pendingDelete?.resume()
        pendingDelete = nil
    }

    func deleteNote(id: String) async throws {
        deleteStarted.fulfill()
        if !released {
            await withCheckedContinuation { pendingDelete = $0 }
        }
        try await store.deleteNote(id: id)
        completedDeletes.append(id)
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

    func saveNote(_ note: NoteModel) async throws { try await store.saveNote(note) }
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

/// Thread-safe flag set when an awaited command call returns.
private final class AwaitReturnFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var returned = false

    func markReturned() {
        lock.lock()
        defer { lock.unlock() }
        returned = true
    }

    var hasReturned: Bool {
        lock.lock()
        defer { lock.unlock() }
        return returned
    }
}

final class NoteVMTests: XCTestCase {

    // MARK: - Helpers

    private func makeModel(title: String = "Hello", starred: Bool = false) -> NoteModel {
        NoteModel(
            id: "note-01",
            notebookId: "nb-reviews",
            title: title,
            tags: [],
            body: "",
            starred: starred,
            createdAt: Date(),
            updatedAt: Date()
        )
    }

    private func build(
        title: String = "Hello",
        starred: Bool = false
    ) throws -> (NoteVM, MessageHub) {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let vm = NoteVM(
            name: "note",
            model: makeModel(title: title, starred: starred),
            hub: hub,
            dispatcher: dispatcher
        )
        return (vm, hub)
    }

    /// Subscribes a `PropertyChangedRecorder` to all `PropertyChangedMessage`s on `hub`.
    private func capture(_ hub: MessageHub) -> PropertyChangedRecorder {
        let recorder = PropertyChangedRecorder()
        hub.messages
            .compactMap { $0 as? PropertyChangedMessage }
            .sink { [weak recorder] msg in recorder?.propertyNames.append(msg.propertyName) }
            .store(in: &recorder.cancellables)
        return recorder
    }

    // MARK: - Capability set

    func testCapabilitySetIsCorrect() throws {
        let (vm, _) = try build()
        XCTAssertTrue(vm is Selectable)
        XCTAssertTrue(vm is Deselectable)
        XCTAssertTrue(vm is Closable)
        // `Deletable`/`Savable` DO have an `associatedtype Item`; because `vm`'s
        // static type is the concrete `NoteVM`, the compiler resolves these as
        // compile-time conformance checks (not runtime existential casts).
        XCTAssertTrue(vm is Deletable)
        XCTAssertTrue(vm is Savable)
        XCTAssertTrue(vm is Reconstructable)
        // Capabilities NOT applicable to a note:
        XCTAssertFalse(vm is Expandable)
        XCTAssertFalse(vm is NewCreatable)
    }

    // MARK: - Model setter

    func testModelTitleChange_publishesTitlePropertyChangedMessage() throws {
        let (vm, hub) = try build(title: "Old")
        try vm.construct()
        let recorder = capture(hub)

        vm.model = vm.model.with(title: "New")

        XCTAssertTrue(
            recorder.propertyNames.contains("title"),
            "Expected 'title' in \(recorder.propertyNames)")
        XCTAssertTrue(
            recorder.propertyNames.contains("model"),
            "Expected 'model' in \(recorder.propertyNames)")
        XCTAssertEqual("New", vm.title)
    }

    func testModelStarredChange_publishesStarredPropertyChangedMessage() throws {
        let (vm, hub) = try build(starred: false)
        try vm.construct()
        let recorder = capture(hub)

        vm.model = vm.model.with(starred: true)

        XCTAssertTrue(
            recorder.propertyNames.contains("starred"),
            "Expected 'starred' in \(recorder.propertyNames)")
    }

    // MARK: - Predicates

    func testPredicatesReject_whenNotConstructed() throws {
        let (vm, _) = try build()
        // Pre-construct: isConstructed is false → cannot close/save/delete.
        XCTAssertFalse(vm.canClose())
        XCTAssertFalse(vm.canSave(vm))
        XCTAssertFalse(vm.canDelete(vm))
    }

    // MARK: - CloseCommand

    func testCloseCommand_invokesOnCloseCallback() throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        var closedCount = 0
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onClose: { closedCount += 1 }
        )
        try vm.construct()

        vm.closeCommand.execute()

        XCTAssertEqual(1, closedCount)
    }

    // MARK: - SaveCommand

    func testSaveCommand_invokesOnSaveCallback() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let recorder = NoteVMCallbackRecorder()
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onSave: { [weak recorder] item in recorder?.savedItems.append(item) }
        )
        try vm.construct()

        try await vm.saveCommand.executeAsync()

        XCTAssertEqual(1, recorder.savedItems.count)
        XCTAssertTrue(recorder.savedItems.first === vm)
    }

    // MARK: - DeleteCommand (plain — no confirm delegate)

    func testDeleteCommand_invokesOnDeleteCallback() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let recorder = NoteVMCallbackRecorder()
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onDelete: { [weak recorder] item in recorder?.deletedItems.append(item) }
        )
        try vm.construct()

        let command = try XCTUnwrap(vm.deleteCommand as? AsyncRelayCommand)
        try await command.executeAsync()

        XCTAssertEqual(1, recorder.deletedItems.count)
        XCTAssertTrue(recorder.deletedItems.first === vm)
    }

    // MARK: - ConfirmationDecoratorCommand (confirm false)

    func testDeleteCommand_withConfirmFalse_doesNotInvokeOnDelete() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let recorder = NoteVMCallbackRecorder()
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onDelete: { [weak recorder] item in recorder?.deletedItems.append(item) },
            confirmDelete: { false }  // user clicks "No"
        )
        try vm.construct()

        let dc = try XCTUnwrap(
            vm.deleteCommand as? ConfirmationDecoratorCommand,
            "Expected ConfirmationDecoratorCommand")
        try await dc.executeAsync()
        try? await Task.sleep(nanoseconds: 1_000_000)

        XCTAssertTrue(
            recorder.deletedItems.isEmpty,
            "Delete should be blocked by confirm-false gate")
    }

    // MARK: - ConfirmationDecoratorCommand (confirm true)

    func testDeleteCommand_withConfirmTrue_invokesOnDelete() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let recorder = NoteVMCallbackRecorder()
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onDelete: { [weak recorder] item in recorder?.deletedItems.append(item) },
            confirmDelete: { true }  // user clicks "Yes"
        )
        try vm.construct()

        let dc = try XCTUnwrap(
            vm.deleteCommand as? ConfirmationDecoratorCommand,
            "Expected ConfirmationDecoratorCommand")
        try await dc.executeAsync()

        XCTAssertEqual(1, recorder.deletedItems.count)
        XCTAssertTrue(recorder.deletedItems.first === vm)
    }

    // MARK: - ConfirmationDecoratorCommand (disposed while the dialog is open)

    func testDisposingTheVMWhileADeleteConfirmationIsPending_deletesNothing() async throws {
        let recorder = NoteVMCallbackRecorder()
        let decision = PendingDecision(expectation(description: "delete confirmation open"))
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onDelete: { [weak recorder] item in recorder?.deletedItems.append(item) },
            confirmDelete: { await decision.wait() }
        )
        try vm.construct()
        let dc = try XCTUnwrap(
            vm.deleteCommand as? ConfirmationDecoratorCommand,
            "Expected ConfirmationDecoratorCommand")

        let pending = Task { try await dc.executeAsync() }
        await fulfillment(of: [decision.parked], timeout: 30)
        vm.dispose()
        decision.answer(true)  // user clicks "Yes" after the VM is gone
        try await pending.value

        XCTAssertTrue(
            recorder.deletedItems.isEmpty,
            "A confirmation answered after disposal must not delete")
        XCTAssertFalse(vm.deleteCommand.canExecute())
    }

    // MARK: - ConfirmationDecoratorCommand (awaits the async repository delete)

    func testAwaitingAConfirmedDelete_completesOnlyAfterTheGatedRepositoryDelete() async throws {
        // spec/04-commands.md §8.3.2 (ADR-0145): the confirmation wraps the
        // async inner delete, so awaiting it waits for the repository delete.
        let deleteStarted = expectation(description: "repository delete parked")
        let repo = PendingDeleteRepository(deleteStarted: deleteStarted)
        let note = makeModel()
        let vm = NoteVM(
            name: "note",
            model: note,
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onDelete: { _ in try await repo.deleteNote(id: note.id) },
            confirmDelete: { true }  // user clicks "Yes"
        )
        try vm.construct()
        let dc = try XCTUnwrap(
            vm.deleteCommand as? ConfirmationDecoratorCommand,
            "Expected ConfirmationDecoratorCommand")

        let returned = AwaitReturnFlag()
        let awaited = expectation(description: "confirmed delete awaited")
        let execution = Task<Result<[String], Error>, Never> {
            defer { awaited.fulfill() }
            do {
                try await dc.executeAsync()
                returned.markReturned()
                // Snapshot the repository the moment the awaited delete returns.
                let deletedWhenReturned = await repo.completedDeletes
                return .success(deletedWhenReturned)
            } catch {
                return .failure(error)
            }
        }

        await fulfillment(of: [deleteStarted], timeout: 30)
        // The repository delete is parked: the awaited delete must still be
        // pending and the note must still be stored.
        try? await Task.sleep(nanoseconds: 50_000_000)
        XCTAssertFalse(
            returned.hasReturned,
            "Awaiting the confirmed delete must not return while the repository delete is parked")
        let storedWhileParked = try await repo.loadNotes(notebookId: note.notebookId)
        XCTAssertTrue(storedWhileParked.contains { $0.id == note.id })

        await repo.releasePendingDelete()
        await fulfillment(of: [awaited], timeout: 30)

        let outcome = await execution.value
        switch outcome {
        case .success(let deletedWhenReturned):
            XCTAssertEqual(
                [note.id], deletedWhenReturned,
                "The awaited delete must return only after the gated repository delete completed")
        case .failure(let error):
            XCTFail("Expected the confirmed delete to succeed; got \(error)")
        }
        let storedAfterDelete = try await repo.loadNotes(notebookId: note.notebookId)
        XCTAssertFalse(storedAfterDelete.contains { $0.id == note.id })
    }

    // MARK: - Notification hub

    func testDeleteCommand_publishesNoteDeletedNotification_onSuccess() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let notificationHub = NotificationHub()
        let recorder = NotificationMessageRecorder()
        notificationHub.pending
            .sink { [weak recorder] snapshot in recorder?.record(snapshot) }
            .store(in: &recorder.cancellables)

        let vm = NoteVM(
            name: "note",
            model: makeModel(title: "Important"),
            hub: hub,
            dispatcher: dispatcher,
            onDelete: { _ in },
            confirmDelete: { true },
            notificationHub: notificationHub
        )
        try vm.construct()

        let dc = try XCTUnwrap(vm.deleteCommand as? ConfirmationDecoratorCommand)
        try await dc.executeAsync()

        // The Task inside _performDelete is fire-and-forget; yield so it lands.
        try? await Task.sleep(nanoseconds: 1_000_000)

        XCTAssertTrue(
            recorder.anyMessage { $0.contains("Note deleted") && $0.contains("Important") },
            "Expected 'Note deleted … Important' notification; got \(recorder.messages)"
        )
    }

    func testDeleteCommand_doesNotPublishNotification_whenConfirmFalse() async throws {
        let hub = MessageHub()
        let dispatcher = ImmediateDispatcher.shared
        let notificationHub = NotificationHub()
        let recorder = NotificationMessageRecorder()
        notificationHub.pending
            .sink { [weak recorder] snapshot in recorder?.record(snapshot) }
            .store(in: &recorder.cancellables)

        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: hub,
            dispatcher: dispatcher,
            onDelete: { _ in },
            confirmDelete: { false },
            notificationHub: notificationHub
        )
        try vm.construct()

        let dc = try XCTUnwrap(vm.deleteCommand as? ConfirmationDecoratorCommand)
        try await dc.executeAsync()
        try? await Task.sleep(nanoseconds: 1_000_000)

        XCTAssertFalse(
            recorder.anyMessage { $0.contains("Note deleted") },
            "Expected no notification when confirm returns false"
        )
    }

    func testSaveCommand_awaitsAsyncCallbackAndPropagatesFailure() async throws {
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onSave: { _ in
                await Task.yield()
                throw PersistenceFailure.diskFull
            }
        )
        try vm.construct()

        do {
            try await vm.saveCommand.executeAsync()
            XCTFail("Expected persistence failure")
        } catch PersistenceFailure.diskFull {
            // Expected: the awaitable command owns and surfaces repository work.
        }
    }

    func testDeleteSuccessNotificationWaitsForAsyncCallback() async throws {
        let notificationHub = NotificationHub()
        let recorder = NotificationMessageRecorder()
        notificationHub.pending
            .sink { [weak recorder] snapshot in recorder?.record(snapshot) }
            .store(in: &recorder.cancellables)
        let vm = NoteVM(
            name: "note",
            model: makeModel(title: "Important"),
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onDelete: { _ in try await Task.sleep(nanoseconds: 100_000_000) },
            confirmDelete: { true },
            notificationHub: notificationHub
        )
        try vm.construct()

        let dc = try XCTUnwrap(vm.deleteCommand as? ConfirmationDecoratorCommand)
        let execution = Task { try await dc.executeAsync() }

        // 10ms into the 100ms async onDelete: the callback is still in flight,
        // so the success notification must not have been posted yet.
        try await Task.sleep(nanoseconds: 10_000_000)
        XCTAssertFalse(recorder.anyMessage { $0.contains("Note deleted") })

        try await execution.value
        // Post-completion the notification posts via a detached Task; poll
        // briefly for its arrival.
        for _ in 0..<50 where !recorder.anyMessage({ $0.contains("Note deleted") }) {
            try? await Task.sleep(nanoseconds: 1_000_000)
        }
        XCTAssertTrue(recorder.anyMessage { $0.contains("Note deleted") })
    }

    func testDeleteFailureDoesNotPublishSuccess() async throws {
        let notificationHub = NotificationHub()
        let recorder = NotificationMessageRecorder()
        notificationHub.pending
            .sink { [weak recorder] snapshot in recorder?.record(snapshot) }
            .store(in: &recorder.cancellables)
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared,
            onDelete: { _ in throw PersistenceFailure.diskFull },
            notificationHub: notificationHub
        )
        try vm.construct()
        let command = try XCTUnwrap(vm.deleteCommand as? AsyncRelayCommand)

        do {
            try await command.executeAsync()
            XCTFail("Expected persistence failure")
        } catch PersistenceFailure.diskFull {
            // Expected.
        }

        XCTAssertFalse(recorder.anyMessage { $0.contains("Note deleted") })
    }

    /// The initializer path: required fields are non-optional parameters,
    /// and `hint` defaults to "" (ADR-0326).
    func testInitializerDefaultsHintToEmpty() throws {
        let vm = NoteVM(
            name: "note",
            model: makeModel(),
            hub: MessageHub(),
            dispatcher: ImmediateDispatcher.shared
        )
        XCTAssertEqual(vm.hint, "")
    }
}
