using System.Reactive.Concurrency;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Windows.Input;
using VMx.Builders;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Components;
using VMx.Forms;
using VMx.Messages;
using VMx.Services;
using VMx.State;
using VMx.Notifications;
using NotesShowcase.Models;

namespace NotesShowcase.ViewModels;

/// <summary>
/// VM for the note editor pane.
///
/// VMx-API adaptation (plan §3.a.9): the plan asked to subclass
/// <c>FormVM&lt;NoteModel&gt;</c>, but <see cref="FormVM{TM}"/> is sealed.
/// Composition instead: this VM owns a <see cref="FormVM{TM}"/> in strict mode
/// and exposes its <see cref="Draft"/>, <see cref="Snapshot"/>,
/// <see cref="IsDirty"/>, <see cref="ApproveCommand"/>, <see cref="DenyCommand"/>
/// surface directly, layered with <see cref="IsValid"/>, tag mutation commands,
/// and a "Saved" notification post-approve.
/// </summary>
public sealed class NoteFormVM : ComponentVMBase, IReconstructable
{
    private const string TitleRequired = "Title is required.";
    private readonly INoteRepository _repo;
    private readonly INotificationHub? _notificationHub;
    private FormVM<NoteModel>? _form;
    private NoteModel? _bound;
    private string _tagDraft = string.Empty;
    private bool _ownDisposed;
    private readonly Subject<System.Reactive.Unit> _canExecuteTrigger = new();
    private readonly Subject<NoteModel> _onSaved = new();
    private readonly DiscriminatorVM<string> _editorMode = new("edit");
    private readonly IDisposable _editorModeSub;
    private readonly SearchableState<string> _tagSearch;
    private readonly IDisposable _tagSearchSub;
    private IDisposable? _approvedSub;
    private IReadOnlyList<string> _tagCatalog = Array.Empty<string>();
    private IReadOnlyList<string> _tagSuggestions = Array.Empty<string>();
    private int _admissions; // inner approvals admitted; see ApproveFormAsync
    // Approvals still awaiting settlement, per inner form, and the forms a
    // rebind retired while one of their approvals was pending. FormVM
    // suppresses settlement once disposed, so disposing a retired form
    // mid-save would drop OnApproved (the list row refresh) and the toast
    // even though the repository already holds the new note. A retired form
    // is disposed when its last pending approval settles instead.
    private readonly object _retireGate = new();
    private readonly Dictionary<FormVM<NoteModel>, int> _pendingApprovals = new();
    private readonly Dictionary<FormVM<NoteModel>, IDisposable?> _retiredForms = new();
    // Save order (#1379): the note id and number of the save each form
    // runs, and the save-order state of each note id with a save running. A
    // successful save refreshes its list row and rebinds the editor only when
    // no newer save of that note is running or shown. So an older save that
    // settles last never shows the older values, and an older save is still
    // shown when every newer save fails.
    private readonly object _saveOrderGate = new();
    private long _savesStarted;
    private readonly Dictionary<FormVM<NoteModel>, (string NoteId, long Save)> _formSaves = new();
    private readonly Dictionary<string, NoteSaves> _noteSaves = new(StringComparer.Ordinal);

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    /// <summary>Public hub accessor.</summary>
    public new IMessageHub Hub => base.Hub;

    /// <summary>True once a note is bound (form constructed).</summary>
    public bool HasBoundNote => _form is not null;

    /// <summary>
    /// Live, editable note (the form's mutable model). Returns the original
    /// bound note before <see cref="BindTo"/> has been called.
    /// </summary>
    public NoteModel Draft
    {
        get => _form?.Model ?? _bound ?? Empty;
        set
        {
            if (_form is null) return;
            _form.SetModel(value);
            EmitDraftChanges();
        }
    }

    /// <summary>The form's snapshot (advances on each successful Approve).</summary>
    public NoteModel Snapshot => _form?.Snapshot ?? _bound ?? Empty;

    // Phase 5.a binding gap #1 (parity with Phase 5.b / 5.c): NoteModel is an
    // immutable record, so Avalonia widgets cannot two-way bind through
    // ``Draft.Title``/``Draft.Body``/``Draft.Starred`` directly. Expose mutable
    // scalar accessors that rebuild the draft via ``with`` expressions so
    // ``TextBox`` / ``CheckBox`` two-way bindings round-trip into the form and
    // ``IsDirty`` / ``IsValid`` / ``ApproveCommand.CanExecute`` flip reactively.

    /// <summary>Two-way bindable title (proxies <see cref="Draft"/>.Title).</summary>
    public string Title
    {
        get => Draft.Title;
        set
        {
            if (_form is null || string.Equals(Draft.Title, value, StringComparison.Ordinal)) return;
            Draft = Draft with { Title = value };
        }
    }

    /// <summary>Two-way bindable body (proxies <see cref="Draft"/>.Body).</summary>
    public string Body
    {
        get => Draft.Body;
        set
        {
            if (_form is null || string.Equals(Draft.Body, value, StringComparison.Ordinal)) return;
            Draft = Draft with { Body = value };
        }
    }

    /// <summary>Two-way bindable starred flag (proxies <see cref="Draft"/>.Starred).</summary>
    public bool Starred
    {
        get => Draft.Starred;
        set
        {
            if (_form is null || Draft.Starred == value) return;
            Draft = Draft with { Starred = value };
        }
    }

    /// <summary>Read-only view of the draft tag list (mutate via tag commands).</summary>
    public IReadOnlyList<string> Tags => Draft.Tags;

    /// <summary>
    /// Comma-joined tag list — bind UI text labels to this so the rendered
    /// string is "alpha, beta" instead of an enumerable repr. Mirrors Py
    /// <c>tags_text</c> (flattened tag binding) and TS <c>tagsText</c>.
    /// </summary>
    public string TagsText => string.Join(", ", Draft.Tags);

    /// <summary>True when the draft differs from the snapshot.</summary>
    public bool IsDirty => _form?.IsDirty ?? false;

    /// <summary>True when the draft passes FormVM validation.</summary>
    public bool IsValid => _form?.IsValid ?? false;

    /// <summary>Field-level validation error for <see cref="Title"/>, if any.</summary>
    public string? TitleError => _form?.FieldError(nameof(Title));

    /// <summary>Approve = persist via repo + publish "Saved" notification.</summary>
    public ICommand ApproveCommand { get; }

    /// <summary>Deny = revert draft to snapshot.</summary>
    /// <summary>
    /// Stable command that reverts the currently-bound form (no-op when
    /// unbound). One object for the VM's lifetime — and it re-emits this
    /// VM's own draft channels: the inner FormVM's Deny publishes with
    /// sender = FormVM, which the XAML bindings (keyed on this VM) never
    /// observe, so the editor otherwise kept the edited text on screen.
    /// </summary>
    public ICommand DenyCommand { get; }

    /// <summary>
    /// Emits the persisted note after each successful save — the workspace
    /// refreshes the matching list row (Title/Starred were
    /// construction-time snapshots otherwise).
    /// </summary>
    public IObservable<NoteModel> OnSaved => _onSaved.AsObservable();

    /// <summary>Buffer text for "add tag" input.</summary>
    public string TagDraft
    {
        get => _tagDraft;
        set
        {
            if (string.Equals(_tagDraft, value, StringComparison.Ordinal)) return;
            _tagDraft = value;
            NotifyPropertyChanged(nameof(TagDraft));
            _tagSearch.SearchTerm = value;
            _tagSearch.Search();
            _canExecuteTrigger.OnNext(System.Reactive.Unit.Default);
        }
    }

    /// <summary>Append <see cref="TagDraft"/> to the draft's tag list.</summary>
    public ICommand AddTagCommand { get; }

    /// <summary>Remove a tag from the draft's tag list.</summary>
    public ICommand RemoveTagCommand { get; }

    /// <summary>Workspace tag suggestions matching <see cref="TagDraft"/>.</summary>
    public IReadOnlyList<string> TagSuggestions => _tagSuggestions;

    /// <summary>Comma-joined tag suggestions for simple view bindings.</summary>
    public string TagSuggestionsText => string.Join(", ", _tagSuggestions);

    /// <summary>True when autocomplete has at least one visible suggestion.</summary>
    public bool HasTagSuggestions => _tagSuggestions.Count > 0;

    /// <summary>Current editor mode: <c>edit</c> or <c>preview</c>.</summary>
    public string EditorMode => _editorMode.ActiveKey;

    /// <summary>True when body preview is active.</summary>
    public bool IsPreviewMode => _editorMode.IsActive("preview");

    /// <summary>True when editable body mode is active.</summary>
    public bool IsEditMode => _editorMode.IsActive("edit");

    /// <summary>Switches to body edit mode.</summary>
    public ICommand ShowEditModeCommand { get; }

    /// <summary>Switches to body preview mode.</summary>
    public ICommand ShowPreviewModeCommand { get; }

    /// <summary>
    /// Binds the form to <paramref name="note"/> (creates / replaces the inner
    /// <see cref="FormVM{TM}"/> with a fresh snapshot).
    /// </summary>
    public void BindTo(NoteModel note)
    {
        RetireCurrentForm();
        _bound = note;
        FormVM<NoteModel>? created = null;
        _form = created = new FormVM<NoteModel>(
            initial: note,
            persister: model => PersistAsync(created!, model),
            hub: Hub,
            strict: true,
            validators: new Dictionary<string, Func<NoteModel, string?>>
            {
                [nameof(Title)] = note => string.IsNullOrWhiteSpace(note.Title) ? TitleRequired : null
            });
        var form = _form;
        _approvedSub = form.OnApproved.Subscribe(m =>
        {
            // A newer save of this note is running or shown. This save is
            // held, and shown only if every newer save fails.
            if (!SettleSave(form, m)) return;
            ShowSaved(form, m);
        });
        EmitDraftChanges();
    }

    private void ShowSaved(FormVM<NoteModel> source, NoteModel saved)
    {
        _onSaved.OnNext(saved);
        // OnApproved can arrive off the UI thread; BindTo raises INPC.
        Dispatcher.Foreground.Schedule(() => AdoptSaved(source, saved));
    }

    /// <summary>
    /// A save on a retired form settled (#761). If the user returned to that
    /// note mid-save, the bound form holds the pre-save values, so a clean
    /// form is rebound to the saved note. A dirty form keeps its unsaved edits.
    /// </summary>
    private void AdoptSaved(FormVM<NoteModel> source, NoteModel saved)
    {
        if (_ownDisposed) return;
        var bound = _form;
        if (bound is null || ReferenceEquals(bound, source)) return;
        if (!string.Equals(bound.Snapshot.Id, saved.Id, StringComparison.Ordinal) || bound.IsDirty) return;
        BindTo(saved);
    }

    /// <summary>
    /// Clears the form back to its initial empty state — disposes the inner
    /// <see cref="FormVM{TM}"/>, resets <see cref="HasBoundNote"/> to
    /// <c>false</c>, and emits PropertyChanged for the bound surface so
    /// widgets re-read (Title / Body / Starred / Tags / TagsText all flip
    /// to the empty model). cleared-selection form behavior: called by
    /// <see cref="WorkspaceVM"/> when <see cref="NotesViewVM.Current"/>
    /// transitions to <c>null</c> (e.g. the selected note is deleted) so
    /// the editor does not display ghost data from the just-removed note.
    ///
    /// complete form reset: also reset <see cref="TagDraft"/>. The user-typed
    /// tag input buffer is part of the editor state, so a binding
    /// transition must clear it too — otherwise the chip input still shows
    /// the orphan text after the note disappears. Cross-flavor parity with
    /// Python <c>self._tag_draft = ""</c> and TS <c>this.tagDraft = ""</c>.
    /// </summary>
    public void Unbind()
    {
        var hadTagDraft = _tagDraft.Length > 0;
        if (_form is null && _bound is null && !hadTagDraft) return;
        RetireCurrentForm();
        _bound = null;
        if (hadTagDraft)
        {
            _tagDraft = string.Empty;
            NotifyPropertyChanged(nameof(TagDraft));
        }
        EmitDraftChanges();
    }

    /// <summary>
    /// Awaitable approve cycle — persists via the repo and, only when this
    /// call saved, publishes a "Saved" notification and refreshes tag
    /// suggestions. Useful in tests.
    /// </summary>
    public async Task ApproveAsync()
    {
        // Dispose also disposed the form: it would refuse the approval, and its
        // OnApproved no longer accepts subscribers.
        var form = _form;
        if (form is null || _ownDisposed) return;
        NoteModel? saved;
        lock (_retireGate)
        {
            _pendingApprovals[form] = _pendingApprovals.GetValueOrDefault(form) + 1;
        }
        try
        {
            saved = await ApproveFormAsync(form).ConfigureAwait(false);
        }
        finally
        {
            SettlePendingApproval(form);
        }
        if (saved is null) return;
        // This continuation runs off the UI thread (ConfigureAwait(false));
        // EmitDraftChanges raises INPC into live XAML bindings, so marshal
        // (live binding). The toast names the saved note, not the current
        // snapshot: the user may have selected another note mid-save.
        Dispatcher.Foreground.Schedule(() =>
        {
            if (_ownDisposed) return; // queued tail may outlive the VM
            EmitDraftChanges();
            if (_notificationHub is not null)
            {
                _ = _notificationHub.Post(new Notification(
                    NotificationType.Notification,
                    $"Saved “{saved.Title}”"));
            }
        });
        await RefreshTagSuggestionsAsync().ConfigureAwait(false);
    }

    /// <summary>Refreshes autocomplete tags from the repository snapshot.</summary>
    public async Task RefreshTagSuggestionsAsync()
    {
        try
        {
            var (_, notes) = await _repo.LoadAllAsync().ConfigureAwait(false);
            _tagCatalog = notes
                .SelectMany(n => n.Tags)
                .Select(t => t.Trim())
                .Where(t => t.Length > 0)
                .Distinct(StringComparer.OrdinalIgnoreCase)
                .OrderBy(t => t, StringComparer.OrdinalIgnoreCase)
                .ToList();
        }
        catch
        {
            _tagCatalog = Array.Empty<string>();
        }
        _tagSearch.Search();
    }

    /// <summary>
    /// Runs one inner approval and returns the saved note only when it saved.
    /// <see cref="FormVM{TM}"/> admits one approval at a time (spec/20 §5.3):
    /// a call made while a save is pending is refused and returns without
    /// persisting or publishing <c>OnApproved</c>. A call saved when the form
    /// admitted it (admission runs <see cref="PersistAsync"/> before
    /// <c>ApproveAsync</c> returns) and then published its approval. Both
    /// checks are needed: the pending save publishes on the thread its
    /// repository write completes on, which can be while a refused call runs.
    /// </summary>
    private async Task<NoteModel?> ApproveFormAsync(FormVM<NoteModel> form)
    {
        NoteModel? approved = null;
        using var subscription = form.OnApproved.Subscribe(m => approved = m);
        var admissions = Volatile.Read(ref _admissions);
        var approving = form.ApproveAsync();
        var admitted = Volatile.Read(ref _admissions) != admissions;
        await approving.ConfigureAwait(false);
        return admitted ? approved : null;
    }

    /// <summary>
    /// Detaches the current inner form on a rebind. It is disposed now unless
    /// one of its approvals is still pending; then it stays alive until that
    /// approval settles, so the save still publishes <see cref="OnSaved"/>
    /// (the list row refresh) and its toast while the new note binds at once.
    /// </summary>
    private void RetireCurrentForm()
    {
        var form = _form;
        var sub = _approvedSub;
        _form = null;
        _approvedSub = null;
        if (form is null)
        {
            sub?.Dispose();
            return;
        }
        lock (_retireGate)
        {
            if (_pendingApprovals.ContainsKey(form))
            {
                _retiredForms[form] = sub;
                return;
            }
        }
        form.Dispose();
        sub?.Dispose();
    }

    private void SettlePendingApproval(FormVM<NoteModel> form)
    {
        IDisposable? sub;
        lock (_retireGate)
        {
            var remaining = _pendingApprovals[form] - 1;
            if (remaining > 0)
            {
                _pendingApprovals[form] = remaining;
                return;
            }
            _pendingApprovals.Remove(form);
            if (!_retiredForms.Remove(form, out sub)) return;
        }
        form.Dispose();
        sub?.Dispose();
    }

    private async Task PersistAsync(FormVM<NoteModel> form, NoteModel note)
    {
        // The form calls its persister only for an admitted approval.
        Interlocked.Increment(ref _admissions);
        var save = BeginSave(form, note.Id);
        try
        {
            await _repo.SaveNoteAsync(note).ConfigureAwait(false);
        }
        catch
        {
            // A failed save never settles; an older held save may show now.
            FailSave(form, note.Id, save);
            throw;
        }
    }

    private long BeginSave(FormVM<NoteModel> form, string noteId)
    {
        lock (_saveOrderGate)
        {
            var save = ++_savesStarted;
            _formSaves[form] = (noteId, save);
            if (!_noteSaves.TryGetValue(noteId, out var saves))
            {
                saves = new NoteSaves();
                _noteSaves[noteId] = saves;
            }
            saves.Running.Add(save);
            return save;
        }
    }

    /// <summary>
    /// Settles the successful save of <paramref name="source"/>. Returns
    /// <c>true</c> when no newer save of its note is running or shown;
    /// otherwise holds it.
    /// </summary>
    private bool SettleSave(FormVM<NoteModel> source, NoteModel saved)
    {
        lock (_saveOrderGate)
        {
            if (!_formSaves.Remove(source, out var entry)) return true;
            if (!_noteSaves.TryGetValue(entry.NoteId, out var saves)) return true;
            var save = entry.Save;
            saves.Running.Remove(save);
            var show = save > saves.Shown && saves.Running.All(other => save > other);
            if (show)
            {
                saves.Shown = save;
                saves.Held = null;
            }
            else if (saves.Held is not { } held || held.Save < save)
            {
                saves.Held = (save, source, saved);
            }
            ForgetSettled(entry.NoteId, saves);
            return show;
        }
    }

    /// <summary>
    /// Forgets a failed save. Shows the held save of its note when no newer
    /// save is running or shown.
    /// </summary>
    private void FailSave(FormVM<NoteModel> form, string noteId, long save)
    {
        (long Save, FormVM<NoteModel> Source, NoteModel Saved)? shown = null;
        lock (_saveOrderGate)
        {
            if (_formSaves.TryGetValue(form, out var entry) && entry == (noteId, save)) _formSaves.Remove(form);
            if (!_noteSaves.TryGetValue(noteId, out var saves)) return;
            saves.Running.Remove(save);
            if (saves.Held is { } held && held.Save > saves.Shown && saves.Running.All(other => held.Save > other))
            {
                saves.Shown = held.Save;
                saves.Held = null;
                shown = held;
            }
            ForgetSettled(noteId, saves);
        }
        if (shown is { } release) ShowSaved(release.Source, release.Saved);
    }

    private void ForgetSettled(string noteId, NoteSaves saves)
    {
        // With no save running, a later save outnumbers every earlier one.
        if (saves.Running.Count == 0) _noteSaves.Remove(noteId);
    }

    /// <summary>
    /// Save-order state of one note id (#1379). <see cref="Running"/> holds
    /// the numbers of the saves that started and have not settled.
    /// <see cref="Shown"/> is the number of the newest save shown.
    /// <see cref="Held"/> is the newest save that succeeded while a newer save
    /// was running; it is shown if every newer save fails.
    /// </summary>
    private sealed class NoteSaves
    {
        public HashSet<long> Running { get; } = new();
        public long Shown { get; set; }
        public (long Save, FormVM<NoteModel> Source, NoteModel Saved)? Held { get; set; }
    }

    private void AddTag()
    {
        if (string.IsNullOrWhiteSpace(_tagDraft)) return;
        var trimmed = _tagDraft.Trim();
        if (Draft.Tags.Contains(trimmed, StringComparer.OrdinalIgnoreCase)) return;
        Draft = Draft with { Tags = Draft.Tags.Concat(new[] { trimmed }).ToArray() };
        TagDraft = string.Empty;
        _tagSearch.Search();
    }

    private void RemoveTag(string? tag)
    {
        if (string.IsNullOrEmpty(tag)) return;
        Draft = Draft with { Tags = Draft.Tags.Where(t => !string.Equals(t, tag, StringComparison.OrdinalIgnoreCase)).ToArray() };
        _tagSearch.Search();
    }

    private void EmitDraftChanges()
    {
        // Includes the per-field scalar accessors (Title/Body/Starred/Tags) so
        // two-way bound widgets receive PropertyChanged and re-read after every
        // draft mutation. See Phase 5.a binding gap #1.
        NotifyPropertyChanged(nameof(Draft));
        NotifyPropertyChanged(nameof(Snapshot));
        NotifyPropertyChanged(nameof(IsDirty));
        NotifyPropertyChanged(nameof(IsValid));
        NotifyPropertyChanged(nameof(TitleError));
        NotifyPropertyChanged(nameof(Title));
        NotifyPropertyChanged(nameof(Body));
        NotifyPropertyChanged(nameof(Starred));
        NotifyPropertyChanged(nameof(Tags));
        NotifyPropertyChanged(nameof(TagsText));
        NotifyPropertyChanged(nameof(TagSuggestions));
        NotifyPropertyChanged(nameof(TagSuggestionsText));
        NotifyPropertyChanged(nameof(HasTagSuggestions));
        // stable-command rebinding: both commands are stable objects now, but
        // consumers that re-resolve on change notifications still expect the
        // signal on rebinds (cross-flavor parity).
        NotifyPropertyChanged(nameof(ApproveCommand));
        NotifyPropertyChanged(nameof(DenyCommand));
        _canExecuteTrigger.OnNext(System.Reactive.Unit.Default);
    }

    private NoteFormVM(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        INoteRepository repo,
        INotificationHub? notificationHub)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _repo = repo;
        _notificationHub = notificationHub;
        _tagSearch = new SearchableState<string>(
            items: () => _tagCatalog,
            predicate: (tag, term) =>
            {
                var normalized = term.Trim();
                if (normalized.Length == 0) return false;
                if (!tag.Contains(normalized, StringComparison.OrdinalIgnoreCase)) return false;
                return !Draft.Tags.Contains(tag, StringComparer.OrdinalIgnoreCase);
            },
            debounce: TimeSpan.Zero,
            scheduler: dispatcher.Foreground);
        _tagSearchSub = _tagSearch.Filtered.Subscribe(suggestions =>
        {
            _tagSuggestions = suggestions;
            EmitTagSuggestionChanges();
        });
        // Phase 5.a binding gap #1: draft mutation must flip
        // ApproveCommand.CanExecute reactively for Avalonia buttons. Wire the
        // ``_canExecuteTrigger`` subject through .Triggers(...) so each
        // EmitDraftChanges call fires CanExecuteChanged.
        var approveCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => IsDirty && IsValid)
            .Task(_ => ApproveAsync())
            .Triggers(_canExecuteTrigger)
            .Build());
        ApproveCommand = approveCommand;
        var denyCommand = Own(RelayCommand.Builder()
            .Task(() =>
            {
                _form?.DenyCommand.Execute(null);
                EmitDraftChanges();
            })
            .Build());
        DenyCommand = denyCommand;
        var addTagCommand = Own(RelayCommand.Builder()
            .Predicate(() => HasBoundNote && !string.IsNullOrWhiteSpace(_tagDraft))
            .Task(AddTag)
            .Triggers(_canExecuteTrigger)
            .Build());
        AddTagCommand = addTagCommand;
        var removeTagCommand = Own(RelayCommand<string?>.Builder()
            .Predicate(t => HasBoundNote && !string.IsNullOrEmpty(t))
            .Task(RemoveTag)
            .Build());
        RemoveTagCommand = removeTagCommand;
        var showEditModeCommand = Own(RelayCommand.Builder()
            .Predicate(() => !IsEditMode)
            .Task(() => _editorMode.SetActiveKey("edit"))
            .Triggers(_canExecuteTrigger)
            .Build());
        ShowEditModeCommand = showEditModeCommand;
        var showPreviewModeCommand = Own(RelayCommand.Builder()
            .Predicate(() => !IsPreviewMode)
            .Task(() => _editorMode.SetActiveKey("preview"))
            .Triggers(_canExecuteTrigger)
            .Build());
        ShowPreviewModeCommand = showPreviewModeCommand;
        _editorModeSub = _editorMode.ActiveChanged.Subscribe(_ =>
        {
            NotifyPropertyChanged(nameof(EditorMode));
            NotifyPropertyChanged(nameof(IsPreviewMode));
            NotifyPropertyChanged(nameof(IsEditMode));
            _canExecuteTrigger.OnNext(System.Reactive.Unit.Default);
        });
    }

    private void EmitTagSuggestionChanges()
    {
        NotifyPropertyChanged(nameof(TagSuggestions));
        NotifyPropertyChanged(nameof(TagSuggestionsText));
        NotifyPropertyChanged(nameof(HasTagSuggestions));
    }

    private static readonly NoteModel Empty = new(
        Id: "",
        NotebookId: "",
        Title: "",
        Tags: Array.Empty<string>(),
        Body: "",
        Starred: false,
        CreatedAt: DateTimeOffset.MinValue,
        UpdatedAt: DateTimeOffset.MinValue);

    /// <inheritdoc/>
    public override void Dispose()
    {
        if (_ownDisposed) { base.Dispose(); return; }
        _ownDisposed = true;
        // kept in the hook: the form and its approval subscription are replaced
        // as the draft changes, so each is released where it is retired.
        _form?.Dispose();
        _approvedSub?.Dispose();
        KeyValuePair<FormVM<NoteModel>, IDisposable?>[] retired;
        lock (_retireGate)
        {
            retired = _retiredForms.ToArray();
            _retiredForms.Clear();
        }
        foreach (var (form, sub) in retired)
        {
            form.Dispose();
            sub?.Dispose();
        }
        _editorModeSub.Dispose();
        _editorMode.Dispose();
        _tagSearchSub.Dispose();
        _tagSearch.Dispose();
        _canExecuteTrigger.OnCompleted();
        _canExecuteTrigger.Dispose();
        _onSaved.OnCompleted();
        _onSaved.Dispose();
        base.Dispose();
    }

    /// <summary>Returns a new empty builder.</summary>
    public static NoteFormVMBuilder Builder() => NoteFormVMBuilder.Empty;

    /// <summary>Immutable fluent builder.</summary>
    public sealed class NoteFormVMBuilder
    {
        private readonly string? _name;
        private readonly string _hint;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly INoteRepository? _repo;
        private readonly INotificationHub? _notificationHub;

        internal static readonly NoteFormVMBuilder Empty = new();
        private NoteFormVMBuilder() { _hint = ""; }
        private NoteFormVMBuilder(
            string? name, string hint,
            IMessageHub? hub, IDispatcher? dispatcher,
            INoteRepository? repo, INotificationHub? notificationHub)
        {
            _name = name; _hint = hint; _hub = hub; _dispatcher = dispatcher;
            _repo = repo; _notificationHub = notificationHub;
        }

        /// <summary>Sets the required Name.</summary>
        public NoteFormVMBuilder Name(string name) => new(name, _hint, _hub, _dispatcher, _repo, _notificationHub);
        /// <summary>Sets the optional Hint.</summary>
        public NoteFormVMBuilder Hint(string hint) => new(_name, hint, _hub, _dispatcher, _repo, _notificationHub);
        /// <summary>Sets the required Services.</summary>
        public NoteFormVMBuilder Services(IMessageHub hub, IDispatcher dispatcher) => new(_name, _hint, hub, dispatcher, _repo, _notificationHub);
        /// <summary>Sets the required Repository.</summary>
        public NoteFormVMBuilder Repository(INoteRepository repo) => new(_name, _hint, _hub, _dispatcher, repo, _notificationHub);
        /// <summary>Sets the optional NotificationHub (default: silent).</summary>
        public NoteFormVMBuilder NotificationHub(INotificationHub hub) => new(_name, _hint, _hub, _dispatcher, _repo, hub);

        /// <summary>Builds the VM after validation.</summary>
        public NoteFormVM Build()
        {
            BuilderValidationException.Require(_name, "Name");
            BuilderValidationException.Require(_hub, "Hub");
            BuilderValidationException.Require(_dispatcher, "Dispatcher");
            BuilderValidationException.Require(_repo, "Repository");
            return new NoteFormVM(_name!, _hint, _hub!, _dispatcher!, _repo!, _notificationHub);
        }
    }
}
