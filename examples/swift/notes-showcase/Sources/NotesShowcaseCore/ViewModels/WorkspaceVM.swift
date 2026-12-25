import Combine
//
// WorkspaceVM — composition root for the Notes Showcase.
//
// Ports examples/csharp/avalonia/NotesShowcase/ViewModels/WorkspaceVM.cs.
// See spec/ADRs/0067-swift-notes-showcase-flagship.md.
//
// Architecture notes (plan §3.a.11):
//   WorkspaceVM is a component view-model (ComponentVMBase). It registers three
//   members with `ownMember(_:)`: the AggregateVM6 that owns six children, the
//   workspace-owned ThemeVM seam, and GlobalSearchVM. Its `_onConstruct` and
//   `_onDestruct` hooks transition those members with `_transitionChildren`, so
//   the status, rollback and disposal rules of spec/02 (§6.1, §7.1, ADR-0162)
//   come from the library, not from a hand-written cascade.
//
//   AggregateVM6 is a generic `open` class; it is composed here, not subclassed.
//   ThemeVM and GlobalSearchVM are ordinary component children that share the
//   hub and dispatcher of this root.
//
//   Swift two-phase init note: all `let` stored properties are assigned
//   in phase 1 (before `super.init`, when `self` is not yet usable).  Commands
//   and wiring subscriptions that require self-capturing closures are
//   (re-)wired in phase 2, after `super.init`.  The FocusCell below breaks the
//   specific chicken-and-egg problem between CapabilityActionsVM's
//   `focusedGetter` and `self._focusCell`, which would otherwise form a
//   forward-reference cycle inside the init body.
//
import Foundation
import VMx

// MARK: - FocusCell

/// Reference-type cell that indirects between `WorkspaceVM.trackFocus`
/// and `CapabilityActionsVM.focusedGetter`.
///
/// `CapabilityActionsVM` is constructed before `self` is fully initialised
/// (phase 1), so the getter cannot capture `self` directly.  Instead, it
/// captures this cell (a local variable), and `WorkspaceVM` stores the cell
/// as `_focusCell`.  After init, `trackFocus` updates `_focusCell.focused`
/// and calls `recomputeActions()`.
private final class FocusCell {
    var focused: AnyObject?
}

// MARK: - WorkspaceVM

/// Composition root for the Notes Showcase.
///
/// Registers as members an `AggregateVM6<NotebooksRootVM, NotesViewVM,
/// NoteFormVM, StatusBarVM, NotificationsVM, CapabilityActionsVM>` (six
/// children), a workspace-owned `ThemeVM` sibling, and `GlobalSearchVM`.
///
/// Construct and destruct transition the members through `_transitionChildren`;
/// dispose disposes them through `ownMember(_:)` before the owned commands and
/// subscriptions are released.
public final class WorkspaceVM: ComponentVMBase {

    // MARK: - Private state

    private let _repo: any NoteRepository
    private let _dialogService: any DialogService
    private let _notificationHub: NotificationHubProtocol
    private let _dispatcher: Dispatcher

    // Pre-built children — stored separately so they are accessible before
    // and after the aggregate's construct call (avoids a force-unwrap on
    // component1..6 which are nil until _onConstruct runs).
    private let _notebooks: NotebooksRootVM
    private let _notesView: NotesViewVM
    private let _noteForm: NoteFormVM
    private let _statusBar: StatusBarVM
    private let _notificationsVM: NotificationsVM
    private let _capabilities: CapabilityActionsVM

    private let _agg:
        AggregateVM6<
            NotebooksRootVM, NotesViewVM, NoteFormVM,
            StatusBarVM, NotificationsVM, CapabilityActionsVM
        >
    private let _theme: ThemeVM
    private let _globalSearch: GlobalSearchVM

    /// Indirect focus cell — allows CapabilityActionsVM's getter to be wired
    /// before `self` is fully initialised.
    private let _focusCell: FocusCell

    private let _commandTrigger: PassthroughSubject<Void, Never>

    /// Most recent notebook-bind request (set synchronously) — deduplicates
    /// the construct-time bind and rapid A→B→A notebook switches.
    private var _requestedNotebookId: String?

    // MARK: - Commands

    /// Adds a new notebook at the root level.
    ///
    /// Predicate: `isConstructed`. Trigger: `_commandTrigger`.
    public private(set) var newNotebookCommand: AsyncRelayCommand

    /// Adds an untitled note to the currently selected notebook.
    ///
    /// Predicate: `isConstructed && notebooksRoot.current != nil`.
    /// Trigger: `_commandTrigger`.
    public private(set) var newNoteCommand: AsyncRelayCommand

    /// Exports the full workspace to a user-chosen file via the dialog service.
    ///
    /// Predicate: `isConstructed`. Trigger: `_commandTrigger`.
    public private(set) var exportCommand: AsyncRelayCommand

    // MARK: - Child accessors

    /// Notebooks tree (Component1).
    public var notebooksRoot: NotebooksRootVM { _notebooks }

    /// Notes view / centre pane (Component2).
    public var notesView: NotesViewVM { _notesView }

    /// Note form / right-pane editor (Component3).
    public var noteForm: NoteFormVM { _noteForm }

    /// Status bar (Component4).
    public var statusBar: StatusBarVM { _statusBar }

    /// Notification list (Component5).
    public var notifications: NotificationsVM { _notificationsVM }

    /// Capability-action projection (Component6).
    public var capabilityActions: CapabilityActionsVM { _capabilities }

    /// Token-paged all-notes search.
    public var globalSearch: GlobalSearchVM { _globalSearch }

    /// Theme seam — workspace-owned, not an aggregate child (VMX-129).
    public var theme: ThemeVM { _theme }

    // MARK: - Private helpers

    /// Updates the focused VM, refreshes the capability-action list, and
    /// pushes the command trigger so command predicates re-evaluate.
    ///
    /// Reference-equality guarded: setting the same object is a no-op.
    private func trackFocus(_ focused: AnyObject?) {
        guard _focusCell.focused !== focused else { return }
        _focusCell.focused = focused
        _capabilities.recomputeActions()
        _commandTrigger.send(())
    }

    /// The default theme seam: a fresh `ThemeVM` on the shared hub and dispatcher.
    private static func makeDefaultTheme(hub: MessageHubProtocol, dispatcher: Dispatcher) -> ThemeVM
    {
        try! ThemeVM.builder()
            .name("theme")
            .services(hub: hub, dispatcher: dispatcher)
            .build()
    }

    // MARK: - Init

    private init(
        repo: any NoteRepository,
        dialogService: any DialogService,
        notificationHub: NotificationHubProtocol,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        notificationScheduler: any NotificationScheduler,
        themeFactory: ((MessageHubProtocol, Dispatcher) -> ThemeVM)?,
        name: String
    ) {
        // ── Phase 1: assign all let stored properties ──────────────────────
        // (`self` cannot be used until `super.init` has run.)

        _repo = repo
        _dialogService = dialogService
        _notificationHub = notificationHub
        _dispatcher = dispatcher

        // Pre-build all six children so siblings can wire to live references.
        // Each builder requires the shared hub + dispatcher so all messages
        // ride the same bus.

        let notebooks = try! NotebooksRootVM.builder()
            .name("notebooks")
            .services(hub: hub, dispatcher: dispatcher)
            .repository(repo)
            .notificationHub(notificationHub)
            .build()

        let noteForm = try! NoteFormVM.builder()
            .name("form")
            .services(hub: hub, dispatcher: dispatcher)
            .repository(repo)
            .notificationHub(notificationHub)
            .build()

        let notesView = try! NotesViewVM.builder()
            .name("notes")
            .services(hub: hub, dispatcher: dispatcher)
            .repository(repo)
            .pageSize(5)
            .dialogService(dialogService)
            .notificationHub(notificationHub)
            .saveNote({ [weak noteForm] vm in
                try await WorkspaceVM.saveNote(
                    vm, form: noteForm, repo: repo, dispatcher: dispatcher)
            })
            .build()

        let statusBar = try! StatusBarVM.builder()
            .name("status")
            .services(hub: hub, dispatcher: dispatcher)
            .notesView(notesView)
            .notebooks(notebooks)
            .noteForm(noteForm)
            .build()

        let notificationsVM = try! NotificationsVM.builder()
            .name("notifications")
            .services(hub: hub, dispatcher: dispatcher)
            .notificationHub(notificationHub)
            .scheduler(notificationScheduler)
            .build()

        // FocusCell: created as a local variable so it can be captured by the
        // CapabilityActionsVM getter closure without requiring `self`.  After
        // init, the cell is stored in `_focusCell`; `trackFocus` updates it.
        let focusCell = FocusCell()

        let capabilities = try! CapabilityActionsVM.builder()
            .name("capabilities")
            .services(hub: hub, dispatcher: dispatcher)
            .focusedGetter({ [weak focusCell] in focusCell?.focused })
            .canAddNote({ [weak notesView, weak notebooks] in
                guard let notesView, let notebooks else { return false }
                return notebooks.current != nil && !notesView.currentNotebookIsReadonly
            })
            .addNoteAction({ [weak notesView, weak notebooks, repo] in
                guard let nb = notebooks?.current else { return }
                let uuid = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
                let note = NoteModel(
                    id: "note-\(uuid.prefix(5))",
                    notebookId: nb.model.id,
                    title: "Untitled",
                    tags: [],
                    body: "",
                    starred: false,
                    createdAt: Date(),
                    updatedAt: Date()
                )
                try await repo.saveNote(note)
                await notesView?.bindTo(notebookId: nb.model.id)
            })
            .build()

        // Assign children to stored properties.
        _notebooks = notebooks
        _notesView = notesView
        _noteForm = noteForm
        _statusBar = statusBar
        _notificationsVM = notificationsVM
        _capabilities = capabilities
        _focusCell = focusCell

        // Build the aggregate with lazy factories that return the pre-built
        // instances — avoids double-construction and keeps siblings on live refs.
        _agg = try! AggregateVM6<
            NotebooksRootVM, NotesViewVM, NoteFormVM,
            StatusBarVM, NotificationsVM, CapabilityActionsVM
        >.builder()
            .name(name)
            .services(hub: hub, dispatcher: dispatcher)
            .component1({ notebooks })
            .component2({ notesView })
            .component3({ noteForm })
            .component4({ statusBar })
            .component5({ notificationsVM })
            .component6({ capabilities })
            .build()

        // Workspace-owned theme seam: shares the hub + dispatcher so
        // ThemeChangedMessages ride the same bus as the six children.
        let makeTheme = themeFactory ?? WorkspaceVM.makeDefaultTheme
        _theme = makeTheme(hub, dispatcher)
        _globalSearch = try! GlobalSearchVM.builder()
            .name("global-search")
            .services(hub: hub, dispatcher: dispatcher)
            .repository(repo)
            .pageSize(5)
            .build()

        // Command trigger (used below in phase 2 and later in trackFocus /
        // constructAsync to notify commands that predicates may have changed).
        let commandTrigger = PassthroughSubject<Void, Never>()
        _commandTrigger = commandTrigger

        // Phase-1 placeholder commands — `var` properties must be assigned
        // before phase 2; real closures are wired immediately after (phase 2).
        // The placeholder is never registered, so it has nothing to dispose.
        let placeholder = AsyncRelayCommand(
            body: nil,
            predicate: nil,
            triggers: [],
            throwOnCancel: false
        )
        newNotebookCommand = placeholder
        newNoteCommand = placeholder
        exportCommand = placeholder

        // ── Phase 2: ComponentVMBase is initialised; `self` is usable ──────

        super.init(name: name, hub: hub, dispatcher: dispatcher)

        // Members (spec/02 §7.1, ADR-0162). `dispose()` disposes them in
        // registration order, before this VM publishes Disposed. Their construct
        // and destruct order is set in `_onConstruct` / `_onDestruct`.
        ownMember(_theme)
        ownMember(_globalSearch)
        ownMember(_agg)

        // Commands and subscriptions are registered where they are created.
        // The owned-resource helper releases them after the members dispose.
        own { commandTrigger.send(completion: .finished) }

        let trigger = commandTrigger.eraseToAnyPublisher()

        let notebookCommand = AsyncRelayCommand.builder()
            .predicate({ [weak self] in self?.isConstructed ?? false })
            .task({ [weak self] in
                guard let self else { return }
                try await self._notebooks.addNotebook(parentId: nil, name: "New Notebook")
            })
            .triggers(trigger)
            .build()
        newNotebookCommand = notebookCommand
        own { notebookCommand.dispose() }

        let addNoteCommand = AsyncRelayCommand.builder()
            .predicate({ [weak self] in
                guard let self else { return false }
                return self.isConstructed && self._notebooks.current != nil
                    && !self._notesView.currentNotebookIsReadonly
            })
            .task({ [weak self] in
                guard let self else { return }
                try await self.addNewNoteToCurrent()
            })
            .triggers(trigger)
            .build()
        newNoteCommand = addNoteCommand
        own { addNoteCommand.dispose() }

        let exportWorkspaceCommand = AsyncRelayCommand.builder()
            .predicate({ [weak self] in self?.isConstructed ?? false })
            .task({ [weak self] in
                guard let self else { return }
                try await self.exportInternal()
            })
            .triggers(trigger)
            .build()
        exportCommand = exportWorkspaceCommand
        own { exportWorkspaceCommand.dispose() }

        // ── Wiring subscriptions ───────────────────────────────────────────

        // Current note → form binding: when the user selects a note in the
        // centre pane, bind the right-pane editor.  When selection clears
        // (e.g. the selected note is deleted), unbind so no ghost data lingers.
        // Foreground-marshalled per THR-001.
        let currentNoteSubscription =
            hub
            .whenPropertyChanged(notesView, "current")
            .sink { [weak self] _ in
                guard let self else { return }
                self._dispatcher.scheduleForeground { [weak self] in
                    // Queued work that outlives dispose() does nothing (spec/02 §7.1).
                    guard let self, self.status != .disposed else { return }
                    if let current = self._notesView.current {
                        self._noteForm.bindTo(current.model)
                        self.trackFocus(current)
                    } else {
                        self._noteForm.unbind()
                        self.trackFocus(self._notebooks.current)
                    }
                }
            }
        own(currentNoteSubscription)

        // Notebook selection → notes rebind: tracks focus + deduplicates so
        // a construct-time bind and a user click on the same notebook don't
        // trigger two concurrent loads.  Fire-and-forgets a Task for the async
        // bind so the foreground handler returns immediately.
        let notebookSubscription =
            hub
            .whenPropertyChanged(notebooks, "current")
            .sink { [weak self] _ in
                guard let self else { return }
                self._dispatcher.scheduleForeground { [weak self] in
                    guard let self, self.status != .disposed else { return }
                    guard let nb = self._notebooks.current else { return }
                    self._notesView.currentNotebookIsReadonly = nb.model.isReadonly
                    self.trackFocus(nb)
                    self._commandTrigger.send(())
                    guard self._requestedNotebookId != nb.model.id else { return }
                    let notebookId = nb.model.id
                    self._requestedNotebookId = notebookId
                    let workspace = FlagshipTransferBox(self)
                    Task { [workspace, notebookId] in
                        await workspace.value.bindNotesObserved(notebookId: notebookId)
                    }
                }
            }
        own(notebookSubscription)

        // Saved note → list row refresh: reseat the persisted model into the
        // matching NoteVM so row labels and the starred marker reflect saved
        // values.  Foreground-marshalled per THR-001.
        let savedNoteSubscription = noteForm.onSaved
            .sink { [weak self] note in
                guard let self else { return }
                self._dispatcher.scheduleForeground { [weak self] in
                    guard let self, self.status != .disposed else { return }
                    self._notesView.refreshNote(note)
                }
            }
        own(savedNoteSubscription)
    }

    // MARK: - Private async helpers

    /// What a note save does, decided on the foreground (ADR-0201 §2.3).
    private enum NoteSaveRoute: Sendable {
        case nothing
        case editorDraft(noteId: String)
        case storedModel(NoteModel)
    }

    /// Saves `note` for the action bar (ADR-0201 §2.3).
    ///
    /// When the editor holds the note, this is the editor Save: it persists a
    /// dirty, valid draft and posts "Saved", and does nothing otherwise. For
    /// any other note it persists the stored model.
    private static func saveNote(
        _ note: NoteVM,
        form: NoteFormVM?,
        repo: any NoteRepository,
        dispatcher: Dispatcher
    ) async throws {
        let route = await performOnForeground(using: dispatcher) {
            [weak note, weak form] () -> NoteSaveRoute in
            guard let note else { return .nothing }
            guard let form, form.hasBoundNote, form.snapshot.id == note.model.id else {
                return .storedModel(note.model)
            }
            return form.isDirty && form.isValid ? .editorDraft(noteId: note.model.id) : .nothing
        }
        switch route {
        case .nothing:
            return
        case .editorDraft(let noteId):
            try await form?.approveDraftAsync(ofNote: noteId)
        case .storedModel(let model):
            try await repo.saveNote(model)
        }
    }

    /// Awaits `notesView.bindTo(notebookId:)` and clears `_requestedNotebookId`
    /// if the bind did not take effect (e.g. internal cancellation), so the
    /// notebook remains selectable rather than permanently deduped.
    private func bindNotesObserved(notebookId: String) async {
        await _notesView.bindTo(notebookId: notebookId)
        // If the bind was swallowed (repo error / cancellation), the
        // boundNotebookId will not match; clear the dedup key so a
        // subsequent selection of the same notebook can retry.
        await performOnForeground(using: _dispatcher) { [weak self] in
            guard let self else { return }
            if self._notesView.boundNotebookId != notebookId,
                self._requestedNotebookId == notebookId
            {
                self._requestedNotebookId = nil
            }
        }
    }

    /// Saves a new "Untitled" note in the current notebook and rebinds
    /// the notes view so the new row appears.
    private func addNewNoteToCurrent() async throws {
        let notebookId = await performOnForeground(using: _dispatcher) { [weak self] in
            self?._notebooks.current?.model.id
        }
        guard let notebookId else { return }
        let uuid = UUID().uuidString
            .replacingOccurrences(of: "-", with: "")
            .lowercased()
        let id = "note-\(uuid.prefix(5))"
        let note = NoteModel(
            id: id,
            notebookId: notebookId,
            title: "Untitled",
            tags: [],
            body: "",
            starred: false,
            createdAt: Date(),
            updatedAt: Date()
        )
        try await _repo.saveNote(note)
        await _notesView.bindTo(notebookId: notebookId)
    }

    /// Presents a file-save dialog and, if the user picks a path, loads the
    /// full workspace from the repository and exports it to that path.
    private func exportInternal() async throws {
        guard
            let path = await _dialogService.pickFileToSave(
                filter: nil,
                title: "Export workspace",
                suggestedName: "notes-export.json"
            ), !path.isEmpty
        else { return }
        let (notebooks, notes) = try await _repo.loadAll()
        try await _repo.export(notebooks: notebooks, notes: notes, path: path)
        // The scenario's Export step confirms the written file with a toast.
        _notificationHub.postWithoutWaiting(
            VMx.Notification(type: .notification, message: "Exported to \(path)"))
    }

    // MARK: - Lifecycle

    /// Constructs the aggregate (six children), then the theme seam, then the
    /// global search, in that order (spec/02 §6.1). `construct()` on this VM
    /// runs this hook, so a failing member rolls this VM back to Destructed.
    public override func _onConstruct() throws {
        try _transitionChildren([_agg, _theme, _globalSearch], construct: true)
    }

    /// Destructs the theme seam, then the global search, then the aggregate
    /// (the reverse of construction).
    public override func _onDestruct() throws {
        try _transitionChildren([_theme, _globalSearch, _agg], construct: false)
    }

    /// The async start path: constructs this VM on the foreground, populates
    /// notebooks, selects the first root, and binds the notes view to it.
    ///
    /// The Current / focus assignments are foreground-marshalled because this
    /// continuation runs off the UI thread after the repository awaits.
    public func constructAsync() async throws {
        try await performThrowingOnForeground(using: _dispatcher) { [weak self] in
            guard let self else { return }
            try self.construct()
        }
        try await _notebooks.populate()
        let first = await performOnForeground(using: _dispatcher) { [weak self] in
            FlagshipTransferBox(self?._notebooks.roots.first)
        }
        if let first = first.value {
            // Set dedup key BEFORE the bind so the notebook subscription
            // (which fires on Current assignment below) sees it and skips.
            await performOnForeground(using: _dispatcher) { [weak self] in
                self?._requestedNotebookId = first.model.id
            }
            await _notesView.bindTo(notebookId: first.model.id)
            await _noteForm.refreshTagSuggestions()
            await performOnForeground(using: _dispatcher) { [weak self, first] in
                guard let self, self.status != .disposed else { return }
                self._notebooks.current = first
                self._notesView.currentNotebookIsReadonly = first.model.isReadonly
                self.trackFocus(first)
                self._commandTrigger.send(())
            }
        } else {
            // No notebooks: still push the trigger so toolbar commands
            // re-evaluate CanExecute after construction.
            await performOnForeground(using: _dispatcher) { [weak self] in
                guard let self, self.status != .disposed else { return }
                self._commandTrigger.send(())
            }
        }
    }

    /// The message posted when ``constructReportingFailure()`` sees `constructAsync()` fail.
    public static let constructionFailureMessage = "Notes Showcase failed to initialize."

    /// Runs `constructAsync()` for the app's fire-and-forget startup and
    /// reports a failure as an error notification on the workspace's hub, as
    /// the C# showcase does. A cancelled construct (for example, the window
    /// closing during startup) is abandoned work, not a failure, so it posts
    /// nothing.
    public func constructReportingFailure() async {
        do {
            try await constructAsync()
        } catch is CancellationError {
            return
        } catch {
            _notificationHub.postWithoutWaiting(
                VMx.Notification(type: .error, message: Self.constructionFailureMessage))
        }
    }

    /// Sets the currently-focused VM for capability-action projection.
    public func setFocus(_ focused: AnyObject) {
        trackFocus(focused)
    }

    // MARK: - Builder

    /// Returns a new empty builder.
    public static func builder() -> WorkspaceVMBuilder {
        WorkspaceVMBuilder()
    }

    /// Immutable fluent builder for `WorkspaceVM`.
    ///
    /// Required: `repository(_:)`.
    /// Optional: `name(_:)` (default `"workspace"`), `dialogService(_:)`
    /// (default `NullDialogService.shared`), `notificationHub(_:)` (default
    /// a fresh `NotificationHub`), `messageHub(_:)` (default a fresh
    /// `MessageHub`), `dispatcher(_:)` (default `ImmediateDispatcher.shared`; an
    /// app passes one whose foreground is the UI thread),
    /// `notificationScheduler(_:)` (default `DispatchQueue.main`),
    /// `themeFactory(_:)` (default a fresh `ThemeVM`).
    public struct WorkspaceVMBuilder {
        private var _name: String = "workspace"
        private var _repo: (any NoteRepository)?
        private var _dialogService: (any DialogService)?
        private var _notificationHub: NotificationHubProtocol?
        private var _hub: MessageHubProtocol?
        private var _dispatcher: Dispatcher?
        private var _notificationScheduler: (any NotificationScheduler)?
        private var _themeFactory: ((MessageHubProtocol, Dispatcher) -> ThemeVM)?

        fileprivate init() {}

        public func name(_ value: String) -> WorkspaceVMBuilder {
            var c = self
            c._name = value
            return c
        }
        public func repository(_ repo: any NoteRepository) -> WorkspaceVMBuilder {
            var c = self
            c._repo = repo
            return c
        }
        public func dialogService(_ service: any DialogService) -> WorkspaceVMBuilder {
            var c = self
            c._dialogService = service
            return c
        }
        public func notificationHub(_ hub: NotificationHubProtocol) -> WorkspaceVMBuilder {
            var c = self
            c._notificationHub = hub
            return c
        }
        public func messageHub(_ hub: MessageHubProtocol) -> WorkspaceVMBuilder {
            var c = self
            c._hub = hub
            return c
        }
        public func dispatcher(_ d: Dispatcher) -> WorkspaceVMBuilder {
            var c = self
            c._dispatcher = d
            return c
        }
        /// Scheduler that drives notification lifespans. An app passes a
        /// real-time scheduler; a test can pass a `VirtualTimeScheduler`.
        public func notificationScheduler(
            _ scheduler: any NotificationScheduler
        ) -> WorkspaceVMBuilder {
            var c = self
            c._notificationScheduler = scheduler
            return c
        }
        /// Factory for the workspace-owned theme seam. It receives the shared
        /// hub and dispatcher. The default builds a `ThemeVM` as the app does.
        public func themeFactory(
            _ factory: @escaping (MessageHubProtocol, Dispatcher) -> ThemeVM
        ) -> WorkspaceVMBuilder {
            var c = self
            c._themeFactory = factory
            return c
        }

        /// Validates required fields and builds the `WorkspaceVM`.
        ///
        /// - Throws: `BuilderValidationError` if `repository` is not set.
        public func build() throws -> WorkspaceVM {
            guard let repo = _repo else {
                throw BuilderValidationError(missingField: "repository")
            }
            return WorkspaceVM(
                repo: repo,
                dialogService: _dialogService ?? NullDialogService.shared,
                notificationHub: _notificationHub ?? NotificationHub(),
                hub: _hub ?? MessageHub(),
                dispatcher: _dispatcher ?? ImmediateDispatcher.shared,
                notificationScheduler: _notificationScheduler ?? DispatchQueue.main,
                themeFactory: _themeFactory,
                name: _name
            )
        }
    }
}
