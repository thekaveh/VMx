using System.Diagnostics;
using System.Reactive.Concurrency;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Windows.Input;
using VMx.Aggregates;
using VMx.Builders;
using VMx.Commands;
using VMx.Components;
using VMx.Dialogs;
using VMx.Messages;
using VMx.Services;
using VMx.Notifications;
using NotesShowcase.Models;

namespace NotesShowcase.ViewModels;

/// <summary>
/// Root VM for the Notes Workspace: a component view-model that owns six
/// children through <see cref="AggregateVM6{VM1,VM2,VM3,VM4,VM5,VM6}"/>
/// (per ADR-0034): notebooks tree, notes view, note form, status bar,
/// notifications, capability actions. The aggregate is a member, not a base
/// class: C# declares AggregateVM6 sealed, so it cannot be subclassed.
///
/// The theme seam and the global search VM are further members. All three are
/// registered with <c>OwnMember</c> (ADR-0162). The construct and destruct hooks
/// transition them through <c>TransitionChildrenAsync</c> in the ADR-0034 order,
/// and Dispose disposes them in registration order before the owned commands
/// and subscriptions are released.
/// </summary>
public sealed class WorkspaceVM : ComponentVMBase
{
    private readonly INoteRepository _repo;
    private readonly IDialogService _dialogService;
    private readonly INotificationHub _notificationHub;
    private readonly IDispatcher _dispatcher;

    private readonly AggregateVM6<
        NotebooksRootVM, NotesViewVM, NoteFormVM,
        StatusBarVM, NotificationsVM, CapabilityActionsVM> _agg;

    // VMX-129: the theme seam is a workspace-owned sibling of the six aggregate
    // children. Composing it as a seventh aggregate child would require an
    // AggregateVM7 in the core library (out of scope per ADR-0058); instead it
    // is held directly and lifecycle-driven alongside the inner aggregate. It
    // shares the workspace hub + dispatcher so its ThemeChangedMessage rides
    // the same bus, and the view binds the Avalonia ThemeAdapter to it.
    private readonly ThemeVM _theme;
    private readonly GlobalSearchVM _globalSearch;

    // Pushed whenever toolbar-command predicates may have flipped — without
    // a trigger CanExecuteChanged never fired and Avalonia cached
    // CanExecute()==false from before construction finished, leaving the
    // "+ Note" button permanently disabled.
    private readonly Subject<System.Reactive.Unit> _commandTrigger = new();
    // Most recent notebook-bind request (set synchronously) — dedupes the
    // construct-time duplicate without racing rapid A→B→A switches.
    private string? _requestedNotebookId;

    /// <summary>Notebooks tree (Component1).</summary>
    public NotebooksRootVM NotebooksRoot => _agg.Component1!;
    /// <summary>Notes view (Component2).</summary>
    public NotesViewVM NotesView => _agg.Component2!;
    /// <summary>Note form (Component3).</summary>
    public NoteFormVM NoteForm => _agg.Component3!;
    /// <summary>Status bar (Component4).</summary>
    public StatusBarVM StatusBar => _agg.Component4!;
    /// <summary>Notifications (Component5).</summary>
    public NotificationsVM Notifications => _agg.Component5!;
    /// <summary>Capability actions (Component6).</summary>
    public CapabilityActionsVM CapabilityActions => _agg.Component6!;
    /// <summary>
    /// Theme seam (THEME-001..005). Workspace-owned, not an aggregate child —
    /// the view binds <c>ThemeAdapter</c> to it at composition time so the
    /// scenario is exercised in the running app (VMX-129).
    /// </summary>
    public ThemeVM Theme => _theme;

    /// <summary>Token-paged all-notes search VM.</summary>
    public GlobalSearchVM GlobalSearch => _globalSearch;

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    /// <summary>Top-level toolbar command: add a notebook.</summary>
    public ICommand NewNotebookCommand { get; }

    /// <summary>Top-level toolbar command: add a note to the current notebook.</summary>
    public ICommand NewNoteCommand { get; }

    /// <summary>Top-level toolbar command: export workspace via the dialog service.</summary>
    public ICommand ExportCommand { get; }

    private object? _focused;

    private void TrackFocus(object? focused)
    {
        if (ReferenceEquals(_focused, focused)) return;
        _focused = focused;
        // CapabilityActions needs to refresh when focus changes.
        CapabilityActions.RecomputeActions();
        _commandTrigger.OnNext(System.Reactive.Unit.Default);
    }

    private WorkspaceVM(
        INoteRepository repo,
        IDialogService dialogService,
        INotificationHub notificationHub,
        IMessageHub hub,
        IDispatcher dispatcher,
        Func<IMessageHub, IDispatcher, ThemeVM> themeFactory,
        string name,
        string hint)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _repo = repo;
        _dialogService = dialogService;
        _notificationHub = notificationHub;
        _dispatcher = dispatcher;

        // Pre-build the children so the StatusBar / CapabilityActions can
        // wire to live references. They're added to the aggregate via lazy
        // factories that simply return the pre-built instances.
        var notebooks = NotebooksRootVM.Builder()
            .Name("notebooks").Services(hub, dispatcher).Repository(repo)
            .NotificationHub(notificationHub)
            .Build();
        var noteForm = NoteFormVM.Builder()
            .Name("form").Services(hub, dispatcher).Repository(repo).NotificationHub(notificationHub).Build();
        var notesView = NotesViewVM.Builder()
            .Name("notes").Services(hub, dispatcher).Repository(repo).PageSize(5)
            // Debounce search on the dispatcher's background scheduler (the live
            // AvaloniaDispatcher.Background is TaskPoolScheduler.Default, so app
            // behavior is unchanged) — this makes the search pipeline deterministic
            // under a test/immediate dispatcher instead of a real thread pool.
            .SearchScheduler(dispatcher.Background)
            .DialogService(dialogService)
            .NotificationHub(notificationHub)
            // ADR-0201 §2.3: a note save (the capability-bar Save) is the
            // editor Save when the editor holds that note.
            .SaveNote(note => SaveNoteAsync(noteForm, note))
            .Build();
        var statusBar = StatusBarVM.Builder()
            .Name("status").Services(hub, dispatcher)
            .NotesView(notesView).Notebooks(notebooks).NoteForm(noteForm)
            .Build();
        var notifications = NotificationsVM.Builder()
            .Name("notifications").Services(hub, dispatcher)
            .NotificationHub(notificationHub)
            .Scheduler(DefaultScheduler.Instance)
            .Build();
        var capabilities = CapabilityActionsVM.Builder()
            .Name("capabilities").Services(hub, dispatcher)
            .FocusedGetter(() => _focused)
            .CanAddNote(() => IsConstructed && NotebooksRoot.Current is not null && !NotesView.CurrentNotebookIsReadOnly)
            .AddNoteAction(AddNewNoteToCurrentAsync)
            .Build();
        var globalSearch = GlobalSearchVM.Builder()
            .Name("global-search").Services(hub, dispatcher)
            .Repository(repo)
            .PageSize(5)
            .Build();

        _agg = AggregateVM6<
                NotebooksRootVM, NotesViewVM, NoteFormVM,
                StatusBarVM, NotificationsVM, CapabilityActionsVM>
            .Builder()
            .Name(name).Hint(hint).Services(hub, dispatcher)
            .Component1(() => notebooks)
            .Component2(() => notesView)
            .Component3(() => noteForm)
            .Component4(() => statusBar)
            .Component5(() => notifications)
            .Component6(() => capabilities)
            .Build();

        // VMX-129: the theme seam is built by the factory (the builder's default
        // builds a ThemeVM on the shared services). Members dispose in
        // registration order: theme, global search, then the aggregate (the order
        // the hand-written dispose used before ADR-0162).
        _theme = OwnMember(themeFactory(hub, dispatcher));
        _globalSearch = OwnMember(globalSearch);
        _ = OwnMember(_agg);

        // current-selection rebinding: when the user selects a note in the centre
        // pane, rebind the right-pane editor so it shows the selected note's
        // fields. NotesListView two-way binds SelectedItem={Binding Current}
        // — observing the hub PropertyChanged for "Current" keeps the
        // observation off the leaf VMs and matches the StatusBarVM pattern.
        //
        // cleared-selection form behavior: when Current transitions to null (e.g. the
        // selected note is deleted in NotesViewVM.DeleteNoteAsyncInternal,
        // or the host explicitly clears selection) the form must be
        // unbound — otherwise the right pane keeps the title/body of the
        // deleted note and Save would attempt to persist a ghost.
        //
        // foreground dispatch: marshal the handler onto the foreground
        // scheduler so BindTo/Unbind (which raise PropertyChanged for the
        // XAML binding engine) always run on the UI thread. Today Current
        // is set from XAML TwoWay binding (already UI-thread) so this is
        // defensive, but it brings parity with the foreground-marshalling
        // pattern the spec requires for PropertyChanged delivery (THR-001).
        // VMX-017: the typed `WhenPropertyChanged` hub helper replaces the
        // hand-rolled OfType/Where(ReferenceEquals + PropertyName) filter.
        Own(notesView.Hub
            .WhenPropertyChanged(notesView, nameof(NotesViewVM.Current))
            .ObserveOn(_dispatcher.Foreground)
            .Subscribe(_ =>
            {
                var current = notesView.Current;
                if (current is not null)
                {
                    noteForm.BindTo(current.Model);
                    TrackFocus(current);
                }
                else
                {
                    noteForm.Unbind();
                    // Teardown: the notes view clears its selection while it disposes,
                    // which can run after the notebooks root is already Disposed.
                    TrackFocus(notebooks.Status == VMx.Lifecycle.ConstructionStatus.Disposed ? null : notebooks.Current);
                }
            }));

        // live binding: mirror the current-note subscription
        // pattern for notebook selection — the tree's TwoWay SelectedItem
        // binding sets NotebooksRoot.Current, and everything downstream
        // (focus, capability projection, notes rebind) flows from here.
        Own(notebooks.Hub
            .WhenPropertyChanged(notebooks, nameof(NotebooksRootVM.Current))
            .ObserveOn(_dispatcher.Foreground)
            .Subscribe(msg =>
            {
                var nb = notebooks.Current;
                if (nb is null) return;
                notesView.CurrentNotebookIsReadOnly = nb.Model.IsReadOnly;
                TrackFocus(nb);
                _commandTrigger.OnNext(System.Reactive.Unit.Default);
                if (string.Equals(_requestedNotebookId, nb.Model.Id, StringComparison.Ordinal)) return;
                _requestedNotebookId = nb.Model.Id;
                _ = BindNotesObservedAsync(nb.Model.Id).ContinueWith(
                    static bind => Trace.TraceError($"Notes bind failed: {bind.Exception}"),
                    CancellationToken.None,
                    TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
                    TaskScheduler.Default);
            }));

        // live binding: row labels (Title proxy / star marker)
        // were construction-time snapshots and went stale after every save.
        Own(noteForm.OnSaved
            .ObserveOn(_dispatcher.Foreground)
            .Subscribe(notesView.RefreshNote));

        // The trigger is completed, then disposed, when the VM disposes.
        Own(() =>
        {
            _commandTrigger.OnCompleted();
            _commandTrigger.Dispose();
        });

        NewNotebookCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => IsConstructed)
            .Task(_ => NotebooksRoot.AddNotebookAsync(parentId: null, name: "New Notebook"))
            .Triggers(_commandTrigger)
            .Build());
        NewNoteCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => IsConstructed && NotebooksRoot.Current is not null && !NotesView.CurrentNotebookIsReadOnly)
            .Task(_ => AddNewNoteToCurrentAsync())
            .Triggers(_commandTrigger)
            .Build());
        ExportCommand = Own(AsyncRelayCommand.Builder()
            .Predicate(() => IsConstructed)
            .Task(_ => ExportInternalAsync())
            .Triggers(_commandTrigger)
            .Build());
    }

    /// <inheritdoc/>
    protected override void OnConstruct()
        => CompleteLifecycleHookAfter(TransitionChildrenAsync([_agg, _theme, _globalSearch], construct: true));

    /// <inheritdoc/>
    protected override void OnDestruct()
        => CompleteLifecycleHookAfter(TransitionChildrenAsync([_theme, _globalSearch, _agg], construct: false));

    private async Task BindNotesObservedAsync(string notebookId)
    {
        try
        {
            await NotesView.BindToAsync(notebookId).ConfigureAwait(false);
        }
        finally
        {
            // A failed load clears the list and the bound notebook and shows the
            // error text (NotesView.NotesLoadStatus). Release the request when
            // this notebook is not the bound one, so the notebook stays
            // selectable and loads again on reselect. A bind that throws (a
            // failed populate) propagates to an awaiting caller. The selection
            // path logs it.
            _dispatcher.Foreground.Schedule(() =>
            {
                if (string.Equals(_requestedNotebookId, notebookId, StringComparison.Ordinal)
                    && !string.Equals(NotesView.BoundNotebookId, notebookId, StringComparison.Ordinal))
                {
                    _requestedNotebookId = null;
                }
            });
        }
    }

    /// <summary>
    /// The save-note hook (ADR-0201 §2.3). When the editor holds
    /// <paramref name="note"/>, it runs the editor Save: same validation, same
    /// "Saved" notification, and nothing persisted for a clean or invalid
    /// draft. For any other note it saves the stored model.
    /// </summary>
    private async Task SaveNoteAsync(NoteFormVM noteForm, NoteVM note)
    {
        if (noteForm.HasBoundNote
            && string.Equals(noteForm.Snapshot.Id, note.Model.Id, StringComparison.Ordinal))
        {
            if (!noteForm.IsDirty || !noteForm.IsValid) return;
            await noteForm.ApproveAsync().ConfigureAwait(false);
            return;
        }
        await _repo.SaveNoteAsync(note.Model).ConfigureAwait(false);
    }

    private async Task AddNewNoteToCurrentAsync()
    {
        var nb = NotebooksRoot.Current;
        if (nb is null) return;
        var note = new NoteModel(
            // "note-" + 5 random hex chars (10 chars total). See NotebooksRootVM
            // for the same suffix-length convention.
            Id: $"note-{Guid.NewGuid():N}"[..10],
            NotebookId: nb.Model.Id,
            Title: "Untitled",
            Tags: Array.Empty<string>(),
            Body: string.Empty,
            Starred: false,
            CreatedAt: DateTimeOffset.UtcNow,
            UpdatedAt: DateTimeOffset.UtcNow);
        await _repo.SaveNoteAsync(note).ConfigureAwait(false);
        await NotesView.BindToAsync(nb.Model.Id).ConfigureAwait(false);
    }

    private async Task ExportInternalAsync()
    {
        var path = await _dialogService.PickFileToSave(
            filter: null, title: "Export workspace", suggestedName: "notes-export.json")
            .ConfigureAwait(false);
        if (string.IsNullOrEmpty(path)) return;
        var (nbs, notes) = await _repo.LoadAllAsync().ConfigureAwait(false);
        await _repo.ExportAsync(nbs, notes, path).ConfigureAwait(false);
        // The scenario's Export step confirms the written file with a toast.
        _ = _notificationHub.Post(new Notification(
            NotificationType.Notification, $"Exported to {path}"));
    }

    /// <summary>
    /// Async start: runs the base construct, whose hook transitions the
    /// aggregate, the theme seam and global search, then populates notebooks,
    /// sets the first root as current, and binds the notes view to it.
    /// </summary>
    /// <remarks>
    /// Named apart from the base <c>ComponentVMBase.ConstructAsync()</c>, which
    /// only constructs. Calling the base method from a <see cref="WorkspaceVM"/>
    /// loads no notebooks, so every caller uses this name.
    /// </remarks>
    public async Task ConstructAndLoadAsync()
    {
        await base.ConstructAsync().ConfigureAwait(false);
        await NotebooksRoot.PopulateAsync().ConfigureAwait(false);
        // Read the first root from the flat list: Roots is the UI-bound
        // projection, refreshed on the foreground after PopulateAsync.
        var first = NotebooksRoot.All.FirstOrDefault(nb => nb.Model.ParentId is null);
        if (first is not null)
        {
            // Bind BEFORE assigning Current (the notebook subscription
            // dedupes on _requestedNotebookId), and marshal the
            // INPC-raising tail — this continuation runs on a pool thread
            // after ConfigureAwait(false) and Current feeds a TwoWay
            // TreeView binding (live binding).
            _requestedNotebookId = first.Model.Id;
            await BindNotesObservedAsync(first.Model.Id).ConfigureAwait(false);
            await NoteForm.RefreshTagSuggestionsAsync().ConfigureAwait(false);
            _dispatcher.Foreground.Schedule(() =>
            {
                // A queued tail that runs after Dispose has returned has nothing to do.
                if (IsDisposed()) return;
                NotesView.CurrentNotebookIsReadOnly = first.Model.IsReadOnly;
                NotebooksRoot.Current = first;
                TrackFocus(first);
                _commandTrigger.OnNext(System.Reactive.Unit.Default);
            });
        }
        else
        {
            _dispatcher.Foreground.Schedule(() =>
            {
                if (IsDisposed()) return;
                _commandTrigger.OnNext(System.Reactive.Unit.Default);
            });
        }
    }

    /// <summary>Set the currently-focused VM (for capability-action projection).</summary>
    public void SetFocus(object focused) => TrackFocus(focused);

    /// <summary>Returns a new empty builder.</summary>
    public static WorkspaceVMBuilder Builder() => WorkspaceVMBuilder.Empty;

    /// <summary>Immutable fluent builder.</summary>
    public sealed class WorkspaceVMBuilder
    {
        private readonly string _name;
        private readonly string _hint;
        private readonly INoteRepository? _repo;
        private readonly IDialogService? _dialogService;
        private readonly INotificationHub? _notificationHub;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly Func<IMessageHub, IDispatcher, ThemeVM>? _themeFactory;

        internal static readonly WorkspaceVMBuilder Empty = new();
        private WorkspaceVMBuilder()
        {
            _name = "workspace";
            _hint = "";
        }
        private WorkspaceVMBuilder(
            string name, string hint,
            INoteRepository? repo, IDialogService? dialogService,
            INotificationHub? notificationHub,
            IMessageHub? hub, IDispatcher? dispatcher,
            Func<IMessageHub, IDispatcher, ThemeVM>? themeFactory)
        {
            _name = name; _hint = hint;
            _repo = repo; _dialogService = dialogService;
            _notificationHub = notificationHub;
            _hub = hub; _dispatcher = dispatcher;
            _themeFactory = themeFactory;
        }

        /// <summary>Sets the optional VM Name (default: "workspace").</summary>
        public WorkspaceVMBuilder Name(string name) => new(name, _hint, _repo, _dialogService, _notificationHub, _hub, _dispatcher, _themeFactory);
        /// <summary>Sets the optional Hint.</summary>
        public WorkspaceVMBuilder Hint(string hint) => new(_name, hint, _repo, _dialogService, _notificationHub, _hub, _dispatcher, _themeFactory);
        /// <summary>Sets the required Repository.</summary>
        public WorkspaceVMBuilder Repository(INoteRepository repo) => new(_name, _hint, repo, _dialogService, _notificationHub, _hub, _dispatcher, _themeFactory);
        /// <summary>Sets the optional DialogService (default: <see cref="NullDialogService.Instance"/>).</summary>
        public WorkspaceVMBuilder DialogService(IDialogService dialogService) => new(_name, _hint, _repo, dialogService, _notificationHub, _hub, _dispatcher, _themeFactory);
        /// <summary>Sets the optional NotificationHub (default: <see cref="NullNotificationHub.Instance"/>).</summary>
        public WorkspaceVMBuilder NotificationHub(INotificationHub notificationHub) => new(_name, _hint, _repo, _dialogService, notificationHub, _hub, _dispatcher, _themeFactory);
        /// <summary>Sets the optional MessageHub (default: a fresh <see cref="MessageHub"/>).</summary>
        public WorkspaceVMBuilder MessageHub(IMessageHub hub) => new(_name, _hint, _repo, _dialogService, _notificationHub, hub, _dispatcher, _themeFactory);
        /// <summary>Sets the optional Dispatcher (default: <see cref="RxDispatcher.Immediate"/>).</summary>
        public WorkspaceVMBuilder Dispatcher(IDispatcher dispatcher) => new(_name, _hint, _repo, _dialogService, _notificationHub, _hub, dispatcher, _themeFactory);
        /// <summary>
        /// Sets the optional factory for the theme seam. It receives the root's
        /// hub and dispatcher. The default builds a <see cref="ThemeVM"/> named
        /// "theme" on them.
        /// </summary>
        public WorkspaceVMBuilder ThemeFactory(Func<IMessageHub, IDispatcher, ThemeVM> themeFactory) => new(_name, _hint, _repo, _dialogService, _notificationHub, _hub, _dispatcher, themeFactory);

        /// <summary>Builds the VM after validation. Composes sensible defaults for optional services.</summary>
        public WorkspaceVM Build()
        {
            BuilderValidationException.Require(_repo, "Repository");
            var hub = _hub ?? new VMx.Services.MessageHub();
            var dispatcher = _dispatcher ?? RxDispatcher.Immediate();
            return new WorkspaceVM(
                _repo!,
                _dialogService ?? NullDialogService.Instance,
                _notificationHub ?? new NotificationHub(),
                hub,
                dispatcher,
                _themeFactory ?? ((h, d) => ThemeVM.Builder().Name("theme").Services(h, d).Build()),
                _name,
                _hint);
        }
    }
}
