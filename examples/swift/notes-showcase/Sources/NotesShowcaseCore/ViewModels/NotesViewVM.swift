import Combine
//
// NotesViewVM — VM for the centre pane: paged, searchable, filterable list.
//
// Ports examples/csharp/avalonia/NotesShowcase/ViewModels/NotesViewVM.cs.
// See spec/ADRs/0067-swift-notes-showcase-flagship.md.
//
// Architecture (plan §3.a.8):
//   * inner storage  = CompositeVM<NoteVM>, auto-constructs on add; its Current
//                      is the note selection
//   * visible notes  = FilteredCompositeVM<NoteVM> over the inner composite
//   * paged view     = PagedComposition<NoteVM> over the visible notes
//   * search         = SearchableState<NoteVM> (debounced, 150 ms default)
//
// Cross-module subclassing enabled by ADR-0066: `hub`, `dispatcher`, and
// `_notifyPropertyChanged` are `public` on `ComponentVMBase`.
//
import Foundation
import VMx

// MARK: - WeakBox helper

/// Reference-type wrapper for a weak reference, used to break the
/// chicken-and-egg cycle when wiring a NoteVM's close handler back to itself.
private final class WeakBox<T: AnyObject> {
    weak var value: T?
    init() {}
}

// MARK: - NotebookNotes

/// The notes of one notebook, as the notes load resource delivers them.
public struct NotebookNotes: Sendable {
    public let notebookId: String
    public let notes: [NoteModel]
    /// Numbers the load that produced this value. A bind installs each load
    /// once, even when two binds resume on the same completed load.
    let loadSequence: UInt64
}

// MARK: - NotesViewVM

/// VM for the centre pane: paged, searchable, filterable list of notes.
///
/// Conforms to `Searchable`, `Pageable`, and `Filterable` (Swift capability
/// protocols — no `I`-prefix, camelCase, per ADR-0006/0057).
public final class NotesViewVM: ComponentVMBase, Searchable, Pageable, Filterable {

    // MARK: - Filterable associated type

    public typealias Item = NoteVM

    // MARK: - Private state

    private let _repo: any NoteRepository
    private let _saveNote: ((NoteVM) async throws -> Void)?
    private let _dialogService: (any DialogService)?
    private let _notificationHub: NotificationHubProtocol?

    private let _inner: CompositeVM<NoteVM>
    private let _view: FilteredCompositeVM<NoteVM>
    private let _paged: PagedComposition<NoteVM>
    private let _search: SearchableState<NoteVM>
    private let _filteredState: CurrentValueSubject<[NoteVM], Never>
    private let _pageLabelState: CurrentValueSubject<String, Never>
    private let _notesLoad: AsyncResourceVM<NotebookNotes>

    private var _showStarredOnly: Bool = false
    private var _currentNotebookIsReadonly: Bool = false
    private var _filter: ((NoteVM) -> Bool)?

    /// The notebook the latest `bindTo` asked for. The load's loader reads it
    /// when a load starts, and a bind commits only notes for it.
    private var _requestedNotebookId: String?
    /// Counts the loads the resource starts.
    private var _loadSequence: UInt64 = 0
    /// The load whose notes are installed; a bind skips a value already installed.
    private var _appliedLoadSequence: UInt64 = 0

    // MARK: - Commands

    public var moveToFirstPageCommand: RelayCommand { _paged.moveToFirstPageCommand }
    public var moveToPreviousPageCommand: RelayCommand { _paged.moveToPreviousPageCommand }
    public var moveToNextPageCommand: RelayCommand { _paged.moveToNextPageCommand }
    public var moveToLastPageCommand: RelayCommand { _paged.moveToLastPageCommand }

    public let isEmptyDerived: DerivedProperty<Bool>
    public let pageLabelDerived: DerivedProperty<String>

    // MARK: - Public read surface

    /// The inner composite storing all loaded notes (unfiltered).
    public var inner: CompositeVM<NoteVM> { _inner }

    /// Filtered + searched items: the visible projection of the inner composite.
    public var filteredItems: [NoteVM] { _view.visible }

    /// Items on the current page (decoded slice over `filteredItems`).
    public var visibleItems: [NoteVM] { _paged.items }

    /// The notebook id this view is currently bound to (or `nil`).
    public private(set) var boundNotebookId: String?

    /// Readonly flag of the currently-bound notebook, supplied by the host.
    public var currentNotebookIsReadonly: Bool {
        get { _currentNotebookIsReadonly }
        set {
            guard _currentNotebookIsReadonly != newValue else { return }
            _currentNotebookIsReadonly = newValue
            _notifyPropertyChanged("currentNotebookIsReadonly")
        }
    }

    // MARK: - Current selection

    /// Currently selected note (two-way bindable). It is the inner composite's
    /// `Current`; a search, the starred filter or a page change never moves it
    /// (ADR-0201 §2.1).
    public var current: NoteVM? {
        get { _inner.current }
        set { _inner.current = newValue }
    }

    // MARK: - Derived properties

    /// `true` when the current filter / search yields no visible items.
    public var isEmpty: Bool { _view.visibleCount == 0 }

    /// "Page X of Y" label.
    public var pageLabel: String {
        "Page \(currentPageIndex + 1) of \(max(1, pageCount))"
    }

    // MARK: - Searchable

    public var searchTerm: String {
        get { _search.searchTerm }
        set {
            guard newValue != _search.searchTerm else { return }
            _search.searchTerm = newValue
            _notifyPropertyChanged("searchTerm")
        }
    }

    public func canSearch() -> Bool { _search.canSearch() }

    /// Force an immediate recompute of filtered items, bypassing the debounce.
    /// Mirrors C# `Search()` / the `search()` path on `SearchableState`.
    public func search() { _search.search() }

    // MARK: - Filterable

    public var filter: ((NoteVM) -> Bool)? {
        get { _filter }
        set {
            _filter = newValue
            refreshView()
        }
    }

    public func canFilter() -> Bool { status == .constructed }

    /// When `true`, only starred notes pass the combined filter. Re-runs the
    /// view, so `filteredItems` follows.
    public var showStarredOnly: Bool {
        get { _showStarredOnly }
        set {
            guard _showStarredOnly != newValue else { return }
            _showStarredOnly = newValue
            _notifyPropertyChanged("showStarredOnly")
            refreshView()
        }
    }

    // MARK: - Pageable (delegates to inner PagedComposition)

    public var pageSize: Int {
        get { _paged.pageSize }
        set { _paged.pageSize = newValue }
    }

    public var currentPageIndex: Int {
        get { _paged.currentPageIndex }
        set { _paged.currentPageIndex = newValue }
    }

    public var pageCount: Int { _paged.pageCount }
    public var isPagingEnabled: Bool { _paged.isPagingEnabled }

    public func moveToFirstPage() { _paged.moveToFirstPage() }
    public func moveToPreviousPage() { _paged.moveToPreviousPage() }
    public func moveToNextPage() { _paged.moveToNextPage() }
    public func moveToLastPage() { _paged.moveToLastPage() }

    // MARK: - Init

    private init(
        name: String,
        hint: String,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        repo: any NoteRepository,
        pageSize: Int,
        searchDebounce: DispatchQueue.SchedulerTimeType.Stride,
        searchScheduler: DispatchQueue?,
        dialogService: (any DialogService)?,
        notificationHub: NotificationHubProtocol?,
        saveNote: ((NoteVM) async throws -> Void)?
    ) {
        _repo = repo
        _saveNote = saveNote
        _dialogService = dialogService
        _notificationHub = notificationHub

        // Build the inner composite directly (avoids `try!` / builder throw path).
        // Auto-construct on add: a note constructs when it joins the composite.
        let innerRef = CompositeVM<NoteVM>(
            name: "\(name):inner",
            hub: hub,
            dispatcher: dispatcher,
            childrenFactory: { [] },
            autoConstructOnAdd: true
        )
        _inner = innerRef

        // The view's predicate needs `self`, which is not available before
        // `super.init`, so it reads this VM through a weak box filled in after it.
        let owner = WeakBox<NotesViewVM>()
        let view = FilteredCompositeVM<NoteVM>(
            innerRef,
            predicate: { [owner] note in
                owner.value?.passesFilters(note) ?? false
            })
        _view = view
        _paged = PagedComposition<NoteVM>(sourceFiltered: view, pageSize: pageSize)

        // Capture `_inner` as a reference before `super.init` so the
        // `SearchableState` items provider can lazily enumerate it at call time.
        _search = SearchableState<NoteVM>(
            items: { (0..<innerRef.count).map { innerRef.at($0) } },
            // The real term match. Each debounced term re-runs the view (below).
            predicate: { note, term in note.model.matches(searchTerm: term) },
            debounce: searchDebounce,
            scheduler: searchScheduler ?? .main
        )
        _filteredState = CurrentValueSubject<[NoteVM], Never>([])
        _pageLabelState = CurrentValueSubject<String, Never>("Page 1 of 1")
        isEmptyDerived = DerivedProperty<Bool>.from(
            _filteredState.eraseToAnyPublisher()
        ) { $0.isEmpty }
        pageLabelDerived = DerivedProperty<String>.from(
            _pageLabelState.eraseToAnyPublisher()
        ) { $0 }

        // The notes load (spec ch. 23). Its loader reads the requested id on the
        // foreground when a load starts; `owner` is filled after `super.init`.
        _notesLoad = AsyncResourceVM<NotebookNotes>(
            name: "\(name):notes-load",
            loader: { [owner, repo] in
                guard let vm = owner.value else { throw CancellationError() }
                let request = await vm.runOnForeground {
                    () -> (notebookId: String, loadSequence: UInt64)? in
                    guard let notebookId = vm._requestedNotebookId else { return nil }
                    vm._loadSequence &+= 1
                    return (notebookId, vm._loadSequence)
                }
                guard let request else { throw CancellationError() }
                let notes = try await repo.loadNotes(notebookId: request.notebookId)
                return NotebookNotes(
                    notebookId: request.notebookId,
                    notes: notes,
                    loadSequence: request.loadSequence
                )
            },
            hub: hub,
            dispatcher: dispatcher
        )

        super.init(name: name, hint: hint, hub: hub, dispatcher: dispatcher)

        owner.value = self
        // The inner composite and the notes load are members: disposal cascades to them.
        ownMember(_inner)
        ownMember(_notesLoad)
        own { [view = _view] in view.dispose() }
        own { [paged = _paged] in paged.dispose() }
        own { [search = _search] in search.dispose() }
        own { [isEmpty = isEmptyDerived] in isEmpty.dispose() }
        own { [pageLabel = pageLabelDerived] in pageLabel.dispose() }

        // Re-broadcast PagedComposition property changes through our own INPC + hub
        // so subscribers bound to NotesViewVM (not the inner PagedComposition) see them.
        own(
            _paged.propertyChanged.sink { [weak self] propName in
                guard let self else { return }
                self._notifyPropertyChanged(propName)
                // Page-index / size / count changes also update the page label and slice.
                if propName == "currentPageIndex" || propName == "pageCount"
                    || propName == "pageSize"
                {
                    self._notifyPropertyChanged("pageLabel")
                    self._notifyPropertyChanged("visibleItems")
                    self._pageLabelState.send(self.pageLabel)
                }
            })

        // The view's projection changed (after its reset): push the derived state.
        own(
            _view.changed.sink { [weak self] in
                self?.publishVisibleState()
            })

        // Re-notify `current` when the composite's selection changes.
        own(
            _inner.propertyChanged.sink { [weak self] propName in
                guard propName == "current" else { return }
                self?._notifyPropertyChanged("current")
            })

        // The load's state drives the notes status and its text. The change is
        // republished on the foreground, as the bind's commit is.
        own(
            _notesLoad.propertyChanged.sink { [weak self] propName in
                guard propName == "state", let self else { return }
                self.dispatcher.scheduleForeground { [weak self] in
                    self?._notifyPropertyChanged("notesLoadStatus")
                    self?._notifyPropertyChanged("notesStatusText")
                }
            })

        // Each debounced search term re-runs the view.
        own(
            _search.filtered.sink { [weak self] _ in
                self?.refreshView()
            })
    }

    // MARK: - Public async operations

    /// Binds the notes list to `notebookId`. The notes load (spec ch. 23) starts
    /// a load that supersedes any earlier one, and the notes are installed only
    /// if they are for the latest request. A failed load clears the notes and
    /// `boundNotebookId`, and sets `notesLoadStatus` to `.error`.
    ///
    /// It returns only after `replaceItems` has finished. Binds that overlap need
    /// a dispatcher with one foreground thread, as an app has.
    /// `ImmediateDispatcher` runs foreground work on the calling thread, so two
    /// binds could change the notes at once, which the list refuses (#3035).
    public func bindTo(notebookId: String) async {
        await runOnForeground { [weak self] in
            self?._requestedNotebookId = notebookId
        }
        await _notesLoad.refresh()
        await runOnForeground { [weak self] in
            guard let self, self.status == .constructed else { return }
            if case .error = self._notesLoad.state {
                guard self.boundNotebookId != nil || self._inner.count > 0 else { return }
                self.replaceItems([])
                self.boundNotebookId = nil
                self._appliedLoadSequence = 0
                return
            }
            guard case .ready(let loaded) = self._notesLoad.state,
                loaded.notebookId == self._requestedNotebookId,
                loaded.loadSequence != self._appliedLoadSequence
            else { return }
            self._appliedLoadSequence = loaded.loadSequence
            self.boundNotebookId = loaded.notebookId
            self.replaceItems(loaded.notes)
        }
    }

    /// Load status of the notes for the notebook last requested (spec ch. 23).
    public var notesLoadStatus: AsyncResourceStatus { _notesLoad.state.status }

    /// Status line for the notes list: "Loading notes…" while a load runs,
    /// "Could not load notes." after a failed load, and empty otherwise.
    public var notesStatusText: String {
        switch notesLoadStatus {
        case .loading: "Loading notes…"
        case .error: "Could not load notes."
        case .idle, .ready: ""
        }
    }

    /// Refreshes the list row for `note` after an external update (save):
    /// re-seats the persisted model into the matching NoteVM and re-runs the
    /// combined filter so row labels and the starred marker reflect saved values.
    public func refreshNote(_ note: NoteModel) {
        for i in 0..<_inner.count {
            let vm = _inner.at(i)
            if vm.noteId == note.id {
                vm.model = note
                refreshView()
                return
            }
        }
    }

    // MARK: - Private helpers

    /// Builds a NoteVM for `note` with all callbacks wired.
    ///
    /// Uses a `WeakBox` to break the chicken-and-egg cycle between the vm
    /// reference and its own `onClose` handler.
    private func buildNoteVM(note: NoteModel) -> NoteVM {
        let box = WeakBox<NoteVM>()

        var confirmDelete: (() async throws -> Bool)?
        if let dialogService = _dialogService {
            // Read the title when the prompt opens: the note may have been
            // renamed since this VM was built.
            confirmDelete = { [box, fallbackTitle = note.title] in
                let title = box.value?.title ?? fallbackTitle
                return await dialogService.confirm(
                    "Delete \u{201C}\(title)\u{201D}?",
                    title: "Delete note"
                )
            }
        }

        let vm = NoteVM(
            name: "note:\(note.id)",
            model: note,
            hub: hub,
            dispatcher: dispatcher,
            onClose: { [weak self, box] in
                guard let self else { return }
                if let vm = box.value, self.current === vm {
                    self.current = nil
                }
            },
            onDelete: { [weak self] vm in
                guard let self else { return }
                try await self.deleteNote(vm)
            },
            onSave: { [weak self] vm in
                guard let self else { return }
                // ADR-0201 §2.3: the host decides how a note saves.
                if let saveNote = self._saveNote {
                    try await saveNote(vm)
                    return
                }
                let model = await self.runOnForeground { [weak vm] in
                    vm?.model
                }
                guard let model else { return }
                try await self._repo.saveNote(model)
            },
            confirmDelete: confirmDelete,
            notificationHub: _notificationHub
        )
        box.value = vm
        return vm
    }

    /// Replaces the inner note collection. Must be called on the foreground thread.
    ///
    /// Releases the previous notes, adds fresh NoteVMs with wired callbacks (the
    /// composite constructs each one on add), and resets to page 1. The
    /// composite's `clear()` drops `current`, and the view follows the adds.
    private func replaceItems(_ notes: [NoteModel]) {
        releaseNotes()

        // One `.reset` after all adds, so the view recomputes once.
        let batch = _inner.batchUpdate()
        for note in notes {
            _inner.add(buildNoteVM(note: note))
        }
        batch.dispose()

        _paged.moveToFirstPage()
    }

    /// Removes every note from `_inner`, then disposes each one. A removal does
    /// not dispose a child (chapter 06 §5), so the view disposes them here.
    private func releaseNotes() {
        let notes = _inner.snapshot()
        _inner.clear()
        for vm in notes {
            vm.dispose()
        }
    }

    /// Persists deletion, then removes the note from `inner` on the foreground
    /// dispatcher. The async command awaits this operation and surfaces errors.
    private func deleteNote(_ vm: NoteVM) async throws {
        let repo = _repo
        let noteID = await runOnForeground { [weak vm] in vm?.noteId }
        guard let noteID else { return }
        try await repo.deleteNote(id: noteID)
        await runOnForeground { [weak self, weak vm] in
            guard let self, let vm else { return }
            // `remove` drops `current` when it is this note (chapter 06 §4.3).
            guard self._inner.remove(vm) else { return }
            vm.dispose()
        }
    }

    /// The view's predicate: the starred flag, then the custom `filter`, then the
    /// search term (`NoteModel.matches(searchTerm:)`, the rule every showcase shares).
    private func passesFilters(_ note: NoteVM) -> Bool {
        if _showStarredOnly && !note.starred { return false }
        if let f = _filter, !f(note) { return false }
        return note.model.matches(searchTerm: _search.searchTerm)
    }

    /// Re-runs the view over the inner composite. It changes no selection, so
    /// `current` stays put (ADR-0201 §2.1).
    private func refreshView() {
        _view.refresh()
    }

    /// Pushes the derived state after the view's projection changed. The pager
    /// has already taken the new visible notes, so the page label is current.
    private func publishVisibleState() {
        _filteredState.send(_view.visible)
        _pageLabelState.send(pageLabel)

        for propName in ["filteredItems", "isEmpty", "visibleItems", "pageLabel"] {
            _notifyPropertyChanged(propName)
        }
    }

    // MARK: - Lifecycle overrides

    public override func _onConstruct() throws {
        try _transitionChildren([_inner], construct: true) { try super._onConstruct() }
    }

    public override func _onDestruct() throws {
        _notesLoad.cancel()
        releaseNotes()
        boundNotebookId = nil
        try _transitionChildren([_inner], construct: false) { try super._onDestruct() }
    }

    public override func dispose() {
        // The member cascade disposes `_inner` before `_onDispose` runs, so the
        // notes leave the composite here, while it is still alive.
        if status != .disposed {
            releaseNotes()
        }
        super.dispose()
    }

    public override func _onDispose() {
        boundNotebookId = nil
        super._onDispose()
    }

    // MARK: - Builder

    /// Returns a new empty builder for `NotesViewVM`.
    public static func builder() -> NotesViewVMBuilder {
        NotesViewVMBuilder()
    }

    /// Immutable fluent builder for `NotesViewVM` (spec ch. 10).
    ///
    /// Required: `name(_:)`, `services(hub:dispatcher:)`, `repository(_:)`.
    /// Optional: `hint(_:)`, `pageSize(_:)` (default 5), `searchDebounce(_:)`
    ///           (default 150 ms), `searchScheduler(_:)`, `dialogService(_:)`,
    ///           `notificationHub(_:)`, `saveNote(_:)`.
    public struct NotesViewVMBuilder {
        private var _name: String?
        private var _hint: String = ""
        private var _hub: MessageHubProtocol?
        private var _dispatcher: Dispatcher?
        private var _repo: (any NoteRepository)?
        private var _pageSize: Int = 5
        private var _searchDebounce: DispatchQueue.SchedulerTimeType.Stride = .milliseconds(150)
        private var _searchScheduler: DispatchQueue?
        private var _dialogService: (any DialogService)?
        private var _notificationHub: NotificationHubProtocol?
        private var _saveNote: ((NoteVM) async throws -> Void)?

        fileprivate init() {}

        public func name(_ value: String) -> NotesViewVMBuilder {
            var c = self
            c._name = value
            return c
        }
        public func hint(_ value: String) -> NotesViewVMBuilder {
            var c = self
            c._hint = value
            return c
        }
        public func services(hub: MessageHubProtocol, dispatcher: Dispatcher) -> NotesViewVMBuilder
        {
            var c = self
            c._hub = hub
            c._dispatcher = dispatcher
            return c
        }
        public func repository(_ repo: any NoteRepository) -> NotesViewVMBuilder {
            var c = self
            c._repo = repo
            return c
        }
        public func pageSize(_ size: Int) -> NotesViewVMBuilder {
            var c = self
            c._pageSize = size
            return c
        }
        public func searchDebounce(_ debounce: DispatchQueue.SchedulerTimeType.Stride)
            -> NotesViewVMBuilder
        {
            var c = self
            c._searchDebounce = debounce
            return c
        }
        public func searchScheduler(_ scheduler: DispatchQueue) -> NotesViewVMBuilder {
            var c = self
            c._searchScheduler = scheduler
            return c
        }
        public func dialogService(_ service: any DialogService) -> NotesViewVMBuilder {
            var c = self
            c._dialogService = service
            return c
        }
        public func notificationHub(_ hub: NotificationHubProtocol) -> NotesViewVMBuilder {
            var c = self
            c._notificationHub = hub
            return c
        }
        /// Sets the optional save handler for each `NoteVM` (ADR-0201 §2.3).
        /// Without it, a note save persists the note's stored model.
        public func saveNote(_ handler: @escaping (NoteVM) async throws -> Void)
            -> NotesViewVMBuilder
        {
            var c = self
            c._saveNote = handler
            return c
        }

        /// Validates required fields and constructs a `NotesViewVM`.
        ///
        /// - Throws: `BuilderValidationError` if `name`, `services`, or `repository` are missing.
        public func build() throws -> NotesViewVM {
            guard let name = _name else {
                throw BuilderValidationError(missingField: "name")
            }
            guard let hub = _hub else {
                throw BuilderValidationError(missingField: "hub")
            }
            guard let dispatcher = _dispatcher else {
                throw BuilderValidationError(missingField: "dispatcher")
            }
            guard let repo = _repo else {
                throw BuilderValidationError(missingField: "repository")
            }
            return NotesViewVM(
                name: name,
                hint: _hint,
                hub: hub,
                dispatcher: dispatcher,
                repo: repo,
                pageSize: _pageSize,
                searchDebounce: _searchDebounce,
                searchScheduler: _searchScheduler,
                dialogService: _dialogService,
                notificationHub: _notificationHub,
                saveNote: _saveNote
            )
        }
    }
}
