import Combine
//
// NoteFormVM — strict-mode FormVM<NoteModel> note editor.
//
// Composes (not subclasses) a `FormVM<NoteModel>` in strict mode.
// See spec/20-form-vm.md and the C# reference ViewModels/NoteFormVM.cs.
//
// Cross-module subclassing enabled by ADR-0066: `hub`, `dispatcher`, and
// `_notifyPropertyChanged` are `public` on `ComponentVMBase`.
//
import Foundation
import VMx

/// Note-editor view-model that composes a strict-mode `FormVM<NoteModel>`.
///
/// A fresh inner `FormVM` is created on each `bindTo(_:)` call and retired
/// by the next `bindTo(_:)` or `unbind()` (disposed once any pending save
/// settles). All draft mutations flow through `setDraft(_:)` which calls
/// `form.setModel` then fires property-changed signals for every derived
/// property so two-way UI bindings stay in sync.
public final class NoteFormVM: ComponentVMBase {
    private static let titleRequired = "Title is required."

    // ── Private state ──────────────────────────────────────────────────────

    private let _repo: any NoteRepository
    private let _notificationHub: NotificationHubProtocol?
    private var _form: FormVM<NoteModel>?
    private var _tagDraft: String = ""
    private var _approvedCancellable: AnyCancellable?
    /// Inner approvals admitted so far; see `approveForm(_:)`. Guarded by
    /// `_admissionLock`: the persister runs on the saving task's thread.
    private var _admissions = 0
    private let _admissionLock = NSLock()
    /// Approvals still awaiting settlement, per inner form, and the forms a
    /// rebind retired while one of their approvals was pending. `FormVM`
    /// suppresses settlement once disposed, so disposing a retired form
    /// mid-save would drop `onApproved` (the list row refresh) and the toast
    /// even though the repository already holds the new note. A retired form
    /// is disposed when its last pending approval settles instead. Guarded by
    /// `_retireLock`.
    private var _pendingApprovals: [ObjectIdentifier: Int] = [:]
    private var _retiredForms: [ObjectIdentifier: (FormVM<NoteModel>, AnyCancellable?)] = [:]
    private let _retireLock = NSLock()
    /// Save order (#1379): the note id and number of the save each bound
    /// form runs, keyed by that form's `SaveSlot`, and the save-order state of
    /// each note id with a save running. A successful save refreshes its list
    /// row and rebinds the editor only when no newer save of that note is
    /// running or shown. So an older save that settles last never shows the
    /// older values, and an older save is still shown when every newer save
    /// fails. Guarded by `_saveOrderLock`: the persister and `onApproved` run
    /// on the saving task's thread.
    private var _savesStarted = 0
    private var _formSaves: [ObjectIdentifier: (noteId: String, save: Int)] = [:]
    private var _noteSaves: [String: NoteSaves] = [:]
    private let _saveOrderLock = NSLock()
    private let _editorMode = DiscriminatorVM<String>(initial: "edit")
    private var _tagCatalog: [String] = []
    private var _tagSuggestions: [String] = []
    /// Guards `_tagDraft`, `_tagCatalog`, and `_tagSuggestions`. The tag
    /// search's debounced emission runs on the main queue, which can be a
    /// different thread from the one that types the draft (#550).
    private let _tagLock = NSLock()
    private var _tagSearch: SearchableState<String>?

    // ── Reactive channels ──────────────────────────────────────────────────

    private let _onSaved = PassthroughSubject<NoteModel, Never>()

    /// Fires on every draft / binding state change so `approveCommand` and
    /// `addTagCommand` re-evaluate their predicates.
    private let _canExecuteTrigger = PassthroughSubject<Void, Never>()

    // ── Commands (phase-1 placeholders; rewired in init phase 2) ──────────

    /// Approve = persist via repo + post "Saved …" notification + emit `onSaved`.
    /// Predicate: `isDirty && isValid`.
    public private(set) var approveCommand: AsyncRelayCommand

    /// Deny = revert draft to the current snapshot. No-op when unbound.
    public private(set) var denyCommand: RelayCommand

    /// Append `tagDraft` to the draft tag list (trimmed, case-insensitive
    /// dedup). Predicate: `hasBoundNote && !tagDraft.isBlank`.
    public private(set) var addTagCommand: RelayCommand

    /// Remove the given tag from the draft tag list.
    public private(set) var removeTagCommand: RelayCommandOf<String>

    /// Switches the editor body to the editable text area.
    public private(set) var showEditModeCommand: RelayCommand

    /// Switches the editor body to the read-only preview pane.
    public private(set) var showPreviewModeCommand: RelayCommand

    // ── Empty sentinel ─────────────────────────────────────────────────────

    private static let empty = NoteModel(
        id: "", notebookId: "", title: "", tags: [], body: "", starred: false,
        createdAt: Date.distantPast, updatedAt: Date.distantPast
    )

    // ── Computed properties ────────────────────────────────────────────────

    /// `true` once a note is bound (inner form constructed).
    public var hasBoundNote: Bool { _form != nil }

    /// Live, editable note (the form's mutable model).
    public var draft: NoteModel {
        get { _form?.model ?? Self.empty }
        set {
            guard _form != nil else { return }
            setDraft(newValue)
        }
    }

    /// Snapshot captured at bind time; advances after each successful approve.
    public var snapshot: NoteModel { _form?.snapshot ?? Self.empty }

    /// Two-way title proxy — rebuilds the draft via `with(title:)`.
    public var title: String {
        get { draft.title }
        set {
            guard _form != nil, draft.title != newValue else { return }
            setDraft(draft.with(title: newValue))
        }
    }

    /// Two-way body proxy — rebuilds the draft via `with(body:)`.
    public var body: String {
        get { draft.body }
        set {
            guard _form != nil, draft.body != newValue else { return }
            setDraft(draft.with(body: newValue))
        }
    }

    /// Two-way starred proxy — rebuilds the draft via `with(starred:)`.
    public var starred: Bool {
        get { draft.starred }
        set {
            guard _form != nil, draft.starred != newValue else { return }
            setDraft(draft.with(starred: newValue))
        }
    }

    /// Read-only tag list (mutate via `addTagCommand` / `removeTagCommand`).
    public var tags: [String] { draft.tags }

    /// Comma-joined tag list — bind text labels to this instead of `tags`.
    public var tagsText: String { draft.tags.joined(separator: ", ") }

    /// Tag input buffer; cleared by `addTagCommand` and `unbind()`.
    public var tagDraft: String {
        get { _tagLock.withLock { _tagDraft } }
        set {
            let changed = _tagLock.withLock { () -> Bool in
                guard _tagDraft != newValue else { return false }
                _tagDraft = newValue
                return true
            }
            guard changed else { return }
            _notifyPropertyChanged("tagDraft")
            _tagSearch?.searchTerm = newValue
            _tagSearch?.search()
            _canExecuteTrigger.send(())
        }
    }

    /// `true` when the draft differs from the snapshot.
    public var isDirty: Bool { _form?.isDirty ?? false }

    /// `true` when the draft passes FormVM validation.
    public var isValid: Bool { _form?.isValid ?? false }

    /// Field-level validation error for `title`, if any.
    public var titleError: String? { _form?.fieldError("title") }

    /// Workspace tag suggestions matching `tagDraft`.
    public var tagSuggestions: [String] { _tagLock.withLock { _tagSuggestions } }

    /// Comma-joined tag suggestions for simple view bindings.
    public var tagSuggestionsText: String { tagSuggestions.joined(separator: ", ") }

    /// Active editor panel, backed by `DiscriminatorVM`.
    public var editorMode: String { _editorMode.activeKey }

    /// `true` when the body preview pane is active.
    public var isPreviewMode: Bool { _editorMode.isActive("preview") }

    /// `true` when the editable body pane is active.
    public var isEditMode: Bool { _editorMode.isActive("edit") }

    /// Emits the persisted note after each successful approve.
    public var onSaved: AnyPublisher<NoteModel, Never> {
        _onSaved.eraseToAnyPublisher()
    }

    // ── Init ───────────────────────────────────────────────────────────────

    private init(
        name: String,
        hint: String,
        hub: MessageHubProtocol,
        dispatcher: Dispatcher,
        repo: any NoteRepository,
        notificationHub: NotificationHubProtocol?
    ) {
        _repo = repo
        _notificationHub = notificationHub

        // Phase 1: placeholder commands (required before super.init).
        let relayPlaceholder = RelayCommand(task: nil, predicate: nil, triggers: [])
        approveCommand = AsyncRelayCommand(
            body: nil,
            predicate: nil,
            triggers: [],
            throwOnCancel: false
        )
        denyCommand = relayPlaceholder
        addTagCommand = relayPlaceholder
        showEditModeCommand = relayPlaceholder
        showPreviewModeCommand = relayPlaceholder
        removeTagCommand = RelayCommandOf<String>(task: nil, predicate: nil, triggers: [])

        super.init(name: name, hint: hint, hub: hub, dispatcher: dispatcher)

        let tagSearch = SearchableState<String>(
            items: { [weak self] in
                guard let self else { return [] }
                return self._tagLock.withLock { self._tagCatalog }
            },
            predicate: { [weak self] tag, term in self?.tagMatches(tag, term) ?? false },
            debounce: .seconds(0)
        )
        _tagSearch = tagSearch
        own { [tagSearch] in tagSearch.dispose() }
        own(
            tagSearch.filtered
                .sink { [weak self] suggestions in self?.receiveTagSearchResult(suggestions) })

        // Phase 2: rewire with real self-capturing closures.
        //
        // Both `approveCommand` and `addTagCommand` subscribe to
        // `_canExecuteTrigger` so that `emitDraftChanges()` / tagDraft setter
        // fire `canExecuteChanged` and UI buttons re-evaluate synchronously
        // (parity with C# Phase 5.a binding-gap fix).

        let trigger = _canExecuteTrigger.eraseToAnyPublisher()

        approveCommand = AsyncRelayCommand.builder()
            .predicate({ [weak self] in
                guard let self else { return false }
                return self.isDirty && self.isValid
            })
            .task({ [weak self] in
                guard let self else { return }
                try await self.approveAsync()
            })
            .triggers(trigger)
            .build()

        denyCommand = RelayCommand.builder()
            .task({ [weak self] in
                guard let self else { return }
                self._form?.denyCommand.execute()
                self.emitDraftChanges()
            })
            .build()

        addTagCommand = RelayCommand.builder()
            .predicate({ [weak self] in
                guard let self else { return false }
                return self.hasBoundNote
                    && !self.tagDraft.trimmingCharacters(in: .whitespaces).isEmpty
            })
            .task({ [weak self] in self?.addTag() })
            .triggers(trigger)
            .build()

        removeTagCommand = RelayCommandOf<String>.builder()
            .predicate({ [weak self] tag in
                guard let self else { return false }
                return self.hasBoundNote && !tag.isEmpty
            })
            .task({ [weak self] tag in self?.removeTag(tag) })
            .build()

        showEditModeCommand = RelayCommand.builder()
            .predicate({ [weak self] in
                guard let self else { return false }
                return !self.isEditMode
            })
            .task({ [weak self] in self?._editorMode.setActiveKey("edit") })
            .triggers(trigger)
            .build()

        showPreviewModeCommand = RelayCommand.builder()
            .predicate({ [weak self] in
                guard let self else { return false }
                return !self.isPreviewMode
            })
            .task({ [weak self] in self?._editorMode.setActiveKey("preview") })
            .triggers(trigger)
            .build()

        own(
            _editorMode.activeChanged
                .sink { [weak self] _ in self?.emitEditorModeChanges() })
        own { [editorMode = _editorMode] in editorMode.dispose() }
        own { [approveCommand] in approveCommand.dispose() }
        own { [denyCommand] in denyCommand.dispose() }
        own { [addTagCommand] in addTagCommand.dispose() }
        own { [removeTagCommand] in removeTagCommand.dispose() }
        own { [showEditModeCommand] in showEditModeCommand.dispose() }
        own { [showPreviewModeCommand] in showPreviewModeCommand.dispose() }
    }

    // ── Binding lifecycle ──────────────────────────────────────────────────

    /// Binds the editor to `note` — builds a fresh strict `FormVM<NoteModel>`
    /// backed by the injected repository and subscribes its `onApproved`
    /// pipeline to forward to `onSaved`.
    public func bindTo(_ note: NoteModel) {
        retireCurrentForm()

        // Identifies this form's saves; the persister cannot capture the form.
        let slot = SaveSlot()
        let form = FormVM<NoteModel>(
            initial: note,
            persister: { [weak self] n in
                guard let self else { return }
                // The form calls its persister only for an admitted approval.
                self._admissionLock.withLock { self._admissions += 1 }
                let save = self.beginSave(in: slot, of: n.id)
                do {
                    try await self._repo.saveNote(n)
                } catch {
                    // A failed save never settles; an older held save may show now.
                    self.failSave(in: slot, of: n.id, save)
                    throw error
                }
            },
            hub: hub,
            strict: true,
            validators: [
                "title": { model in
                    model.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        ? Self.titleRequired
                        : nil
                }
            ]
        )
        _form = form
        _approvedCancellable = form.onApproved
            .sink { [weak self, weak form] model in
                guard let self, let form else { return }
                // A newer save of this note is running or shown. This save is
                // held, and shown only if every newer save fails.
                guard self.settleSave(in: slot, from: form, model) else { return }
                self.showSaved(from: form, model)
            }
        emitDraftChanges()
    }

    private func showSaved(from source: FormVM<NoteModel>, _ saved: NoteModel) {
        _onSaved.send(saved)
        // `onApproved` can arrive off the UI thread; `bindTo` emits property
        // changes, so adopt the save on the foreground.
        dispatcher.scheduleForeground { [weak self] in
            self?.adoptSaved(from: source, saved)
        }
    }

    private func beginSave(in slot: SaveSlot, of noteId: String) -> Int {
        _saveOrderLock.withLock {
            _savesStarted += 1
            let save = _savesStarted
            _formSaves[ObjectIdentifier(slot)] = (noteId, save)
            _noteSaves[noteId, default: NoteSaves()].running.insert(save)
            return save
        }
    }

    /// Settles the successful save of the form of `slot`. Returns `true` when
    /// no newer save of its note is running or shown; otherwise holds it.
    private func settleSave(
        in slot: SaveSlot,
        from source: FormVM<NoteModel>,
        _ saved: NoteModel
    ) -> Bool {
        _saveOrderLock.withLock {
            guard let entry = _formSaves.removeValue(forKey: ObjectIdentifier(slot)),
                var saves = _noteSaves[entry.noteId]
            else { return true }
            let save = entry.save
            saves.running.remove(save)
            let show = save > saves.shown && saves.running.allSatisfy { save > $0 }
            if show {
                saves.shown = save
                saves.held = nil
            } else if (saves.held?.save ?? 0) < save {
                saves.held = (save, source, saved)
            }
            storeSaves(saves, of: entry.noteId)
            return show
        }
    }

    /// Forgets a failed save. Shows the held save of its note when no newer
    /// save is running or shown.
    private func failSave(in slot: SaveSlot, of noteId: String, _ save: Int) {
        let release: (source: FormVM<NoteModel>, saved: NoteModel)? = _saveOrderLock.withLock {
            let key = ObjectIdentifier(slot)
            if let entry = _formSaves[key], entry.noteId == noteId, entry.save == save {
                _formSaves.removeValue(forKey: key)
            }
            guard var saves = _noteSaves[noteId] else { return nil }
            saves.running.remove(save)
            var release: (source: FormVM<NoteModel>, saved: NoteModel)?
            if let held = saves.held, held.save > saves.shown,
                saves.running.allSatisfy({ held.save > $0 })
            {
                saves.shown = held.save
                saves.held = nil
                release = (held.source, held.saved)
            }
            storeSaves(saves, of: noteId)
            return release
        }
        if let release { showSaved(from: release.source, release.saved) }
    }

    /// Stores `saves` for `noteId`. With no save running, a later save
    /// outnumbers every earlier one, so the state is dropped.
    private func storeSaves(_ saves: NoteSaves, of noteId: String) {
        _noteSaves[noteId] = saves.running.isEmpty ? nil : saves
    }

    /// A save on a retired form settled (#761). If the user returned to that
    /// note mid-save, the bound form holds the pre-save values, so a clean
    /// form is rebound to the saved note. A dirty form keeps its unsaved edits.
    private func adoptSaved(from source: FormVM<NoteModel>, _ saved: NoteModel) {
        guard let bound = _form, bound !== source else { return }
        guard bound.snapshot.id == saved.id, !bound.isDirty else { return }
        bindTo(saved)
    }

    /// Disposes the inner form and clears `tagDraft`. All derived properties
    /// revert to their empty-model values. Mirrors C# `Unbind()`.
    public func unbind() {
        let hadTagDraft = !tagDraft.isEmpty
        guard _form != nil || hadTagDraft else { return }
        retireCurrentForm()
        if hadTagDraft {
            _tagLock.withLock { _tagDraft = "" }
            _notifyPropertyChanged("tagDraft")
        }
        emitDraftChanges()
    }

    /// Awaitable approve — persists via the repository, emits `onSaved`, and,
    /// only when this call saved, posts a foreground "Saved …" notification
    /// (when a `NotificationHubProtocol` is wired) and refreshes tag
    /// suggestions. Mirrors C# `ApproveAsync()`.
    public func approveAsync() async throws {
        guard let form = _form else { return }
        try await approve(form)
    }

    /// Approves the draft only when the editor still holds the note with
    /// `noteId` and its draft is dirty and valid (ADR-0201 §2.3).
    ///
    /// The check and the capture of the bound form are one step, so a note
    /// switch after the caller's decision cannot redirect the save to a
    /// clean draft of another note.
    public func approveDraftAsync(ofNote noteId: String) async throws {
        guard let form = _form, form.snapshot.id == noteId, form.isDirty, form.isValid else {
            return
        }
        try await approve(form)
    }

    private func approve(_ form: FormVM<NoteModel>) async throws {
        let key = ObjectIdentifier(form)
        _retireLock.withLock { _pendingApprovals[key, default: 0] += 1 }
        let saved: NoteModel?
        do {
            saved = try await approveForm(form)
            settlePendingApproval(form)
        } catch {
            settlePendingApproval(form)
            throw error
        }
        guard let saved else { return }
        // Marshal the INPC emit back onto the foreground
        // dispatcher: the thread that resumes after the await is not guaranteed
        // to be the UI execution target. Mirrors C# `_dispatcher.Foreground
        // .Schedule(...)`. Under `ImmediateDispatcher` (tests) this runs
        // synchronously, so callers observe the emit before `approveAsync` returns.
        // Name the saved note, not the current snapshot: the user may have
        // selected another note while the save was pending.
        let savedTitle = saved.title
        await runOnForeground { [weak self] in
            self?.emitDraftChanges()
        }
        if let notificationHub = _notificationHub {
            notificationHub.postWithoutWaiting(
                VMx.Notification(
                    type: .notification,
                    message: "Saved \u{201C}\(savedTitle)\u{201D}"
                ))
        }
        await refreshTagSuggestions()
    }

    // ── Private helpers ────────────────────────────────────────────────────

    /// Runs one inner approval and returns the saved note only when it saved.
    ///
    /// `FormVM` admits one approval at a time (spec/20-form-vm.md §5.3): a call
    /// made while a save is pending is refused and returns without persisting
    /// or emitting `onApproved`. A call saved when the form admitted it (only
    /// an admitted approval runs the persister, which counts it) and then
    /// published its approval. Both checks are needed: the pending save
    /// publishes on the thread its repository write resumes on, which can be
    /// while a refused call runs.
    private func approveForm(_ form: FormVM<NoteModel>) async throws -> NoteModel? {
        let lock = _admissionLock
        var approved: NoteModel?
        let approvals = form.onApproved.sink { model in lock.withLock { approved = model } }
        defer { approvals.cancel() }
        let admissions = lock.withLock { _admissions }
        try await form.approveAsync()
        return lock.withLock { _admissions != admissions ? approved : nil }
    }

    /// Detaches the current inner form on a rebind. It is disposed now unless
    /// one of its approvals is still pending; then it stays alive until that
    /// approval settles, so the save still emits `onSaved` (the list row
    /// refresh) and its toast while the new note binds at once.
    private func retireCurrentForm() {
        let form = _form
        let cancellable = _approvedCancellable
        _form = nil
        _approvedCancellable = nil
        guard let form else {
            cancellable?.cancel()
            return
        }
        let deferred = _retireLock.withLock { () -> Bool in
            guard _pendingApprovals[ObjectIdentifier(form)] != nil else { return false }
            _retiredForms[ObjectIdentifier(form)] = (form, cancellable)
            return true
        }
        guard !deferred else { return }
        form.dispose()
        cancellable?.cancel()
    }

    /// Settles one pending approval of `form`, disposing the form when a
    /// rebind retired it and this was its last pending approval.
    private func settlePendingApproval(_ form: FormVM<NoteModel>) {
        let key = ObjectIdentifier(form)
        let retired = _retireLock.withLock { () -> (FormVM<NoteModel>, AnyCancellable?)? in
            let remaining = (_pendingApprovals[key] ?? 1) - 1
            if remaining > 0 {
                _pendingApprovals[key] = remaining
                return nil
            }
            _pendingApprovals[key] = nil
            return _retiredForms.removeValue(forKey: key)
        }
        guard let (retiredForm, cancellable) = retired else { return }
        retiredForm.dispose()
        cancellable?.cancel()
    }

    /// Single mutation site: calls `form.setModel` then broadcasts changes.
    private func setDraft(_ newDraft: NoteModel) {
        guard let form = _form else { return }
        form.setModel(newDraft)
        emitDraftChanges()
    }

    private func addTag() {
        let trimmed = tagDraft.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, _form != nil else { return }
        let current = draft.tags
        guard !current.contains(where: { $0.lowercased() == trimmed.lowercased() }) else { return }
        setDraft(draft.with(tags: current + [trimmed]))
        tagDraft = ""
        _tagSearch?.search()
    }

    private func removeTag(_ tag: String) {
        guard !tag.isEmpty else { return }
        let filtered = draft.tags.filter { $0.lowercased() != tag.lowercased() }
        setDraft(draft.with(tags: filtered))
        _tagSearch?.search()
    }

    /// Refreshes autocomplete tags from the repository snapshot.
    public func refreshTagSuggestions() async {
        do {
            let snapshot = try await _repo.loadAll()
            var seen: [String: String] = [:]
            for note in snapshot.notes {
                for raw in note.tags {
                    let tag = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                    if !tag.isEmpty {
                        seen[tag.lowercased()] = seen[tag.lowercased()] ?? tag
                    }
                }
            }
            let catalog = seen.values.sorted { left, right in
                let leftKey = left.lowercased()
                let rightKey = right.lowercased()
                return leftKey == rightKey ? left < right : leftKey < rightKey
            }
            await runOnForeground { [weak self] in
                guard let self else { return }
                self._tagLock.withLock { self._tagCatalog = catalog }
                self._tagSearch?.search()
            }
        } catch {
            await runOnForeground { [weak self] in
                guard let self else { return }
                self._tagLock.withLock { self._tagCatalog = [] }
                self._tagSearch?.search()
            }
        }
    }

    /// Applies one emission of the tag search. The debounced emission runs on
    /// the main queue, so one computed for an earlier term can arrive after a
    /// newer term's search has applied its result. The emission therefore only
    /// signals a change: suggestions are derived from the current draft and
    /// catalog, read under the lock the `tagDraft` setter writes with (#550).
    func receiveTagSearchResult(_ suggestions: [String]) {
        let existing = draft.tags
        _tagLock.withLock {
            _tagSuggestions = _tagCatalog.filter {
                Self.tagMatches($0, _tagDraft, existing: existing)
            }
        }
        emitTagSuggestionChanges()
    }

    private func tagMatches(_ tag: String, _ term: String) -> Bool {
        Self.tagMatches(tag, term, existing: draft.tags)
    }

    private static func tagMatches(_ tag: String, _ term: String, existing: [String]) -> Bool {
        let normalized = term.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return false }
        guard tag.localizedCaseInsensitiveContains(normalized) else { return false }
        return !existing.contains { $0.lowercased() == tag.lowercased() }
    }

    /// Broadcasts property-changed signals for every surface affected by a
    /// draft mutation or binding transition. Mirrors C# `EmitDraftChanges()`.
    private func emitDraftChanges() {
        let props: [String] = [
            "draft", "snapshot", "isDirty", "isValid",
            "titleError",
            "title", "body", "starred", "tags", "tagsText",
            "tagSuggestions", "tagSuggestionsText",
            "approveCommand", "denyCommand",
        ]
        for prop in props {
            _notifyPropertyChanged(prop)
        }
        _canExecuteTrigger.send(())
    }

    /// Broadcasts autocomplete suggestion changes.
    private func emitTagSuggestionChanges() {
        let props = ["tagSuggestions", "tagSuggestionsText"]
        for prop in props {
            _notifyPropertyChanged(prop)
        }
    }

    /// Broadcasts the active body editor mode and refreshes mode commands.
    private func emitEditorModeChanges() {
        let props: [String] = [
            "editorMode", "isPreviewMode", "isEditMode",
            "showEditModeCommand", "showPreviewModeCommand",
        ]
        for prop in props {
            _notifyPropertyChanged(prop)
        }
        _canExecuteTrigger.send(())
    }

    // ── Dispose ────────────────────────────────────────────────────────────

    override public func _onDispose() {
        // kept in the hook: the bound form and the retired forms are created and
        // replaced at runtime, so they are released here rather than at creation.
        _form?.dispose()
        _form = nil
        _approvedCancellable?.cancel()
        _approvedCancellable = nil
        let retired = _retireLock.withLock { () -> [(FormVM<NoteModel>, AnyCancellable?)] in
            let forms = Array(_retiredForms.values)
            _retiredForms.removeAll()
            return forms
        }
        for (form, cancellable) in retired {
            form.dispose()
            cancellable?.cancel()
        }
        _canExecuteTrigger.send(completion: .finished)
        _onSaved.send(completion: .finished)
        super._onDispose()
    }

    // ── Builder ────────────────────────────────────────────────────────────

    /// Returns a new empty builder for `NoteFormVM`.
    public static func builder() -> NoteFormVMBuilder {
        NoteFormVMBuilder()
    }

    /// Immutable fluent builder for `NoteFormVM` (spec ch. 10).
    ///
    /// Required: `name(_:)`, `services(hub:dispatcher:)`, `repository(_:)`.
    /// Optional: `hint(_:)`, `notificationHub(_:)`.
    public struct NoteFormVMBuilder {
        private var _name: String?
        private var _hint: String = ""
        private var _hub: MessageHubProtocol?
        private var _dispatcher: Dispatcher?
        private var _repo: (any NoteRepository)?
        private var _notificationHub: NotificationHubProtocol?

        fileprivate init() {}

        /// Sets the required VM name.
        public func name(_ value: String) -> NoteFormVMBuilder {
            var copy = self
            copy._name = value
            return copy
        }

        /// Sets the optional hint.
        public func hint(_ value: String) -> NoteFormVMBuilder {
            var copy = self
            copy._hint = value
            return copy
        }

        /// Sets the required services (hub + dispatcher).
        public func services(hub: MessageHubProtocol, dispatcher: Dispatcher) -> NoteFormVMBuilder {
            var copy = self
            copy._hub = hub
            copy._dispatcher = dispatcher
            return copy
        }

        /// Sets the required note repository.
        public func repository(_ repo: any NoteRepository) -> NoteFormVMBuilder {
            var copy = self
            copy._repo = repo
            return copy
        }

        /// Sets the optional notification hub (default: silent — no notification posted).
        public func notificationHub(_ hub: NotificationHubProtocol) -> NoteFormVMBuilder {
            var copy = self
            copy._notificationHub = hub
            return copy
        }

        /// Validates required fields and constructs a `NoteFormVM`.
        ///
        /// - Throws: `BuilderValidationError` if `name`, `services`, or `repository` are missing.
        public func build() throws -> NoteFormVM {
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
            return NoteFormVM(
                name: name,
                hint: _hint,
                hub: hub,
                dispatcher: dispatcher,
                repo: repo,
                notificationHub: _notificationHub
            )
        }
    }
}

/// Identifies the saves of one bound form for the save-order check (#1379).
private final class SaveSlot: Sendable {}

/// Save-order state of one note id (#1379). `running` holds the numbers of the
/// saves that started and have not settled. `shown` is the number of the
/// newest save shown. `held` is the newest save that succeeded while a newer
/// save was running; it is shown if every newer save fails.
private struct NoteSaves {
    var running: Set<Int> = []
    var shown = 0
    var held: (save: Int, source: FormVM<NoteModel>, saved: NoteModel)?
}
