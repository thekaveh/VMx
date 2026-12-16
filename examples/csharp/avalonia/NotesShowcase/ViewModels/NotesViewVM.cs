using System.ComponentModel;
using System.Reactive;
using System.Reactive.Concurrency;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Windows.Input;
using VMx.Builders;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Commands;
using VMx.Components;
using VMx.Composites;
using VMx.Dialogs;
using VMx.Messages;
using VMx.Notifications;
using VMx.Properties;
using VMx.Services;
using VMx.State;
using NotesShowcase.Models;
using NotesShowcase.Views.Adapter;

namespace NotesShowcase.ViewModels;

/// <summary>The notes loaded for one notebook: the value of the notes load resource.</summary>
public sealed record NotebookNotes(string NotebookId, IReadOnlyList<NoteModel> Notes);

/// <summary>
/// VM for the centre pane: paged, searchable, filterable list of notes.
///
/// Composition over the shipped primitives:
///   * notes load = <see cref="AsyncResourceVM{T}"/> of <see cref="NotebookNotes"/> (spec/23),
///     latest request wins and a failed load is an error state,
///   * storage and selection = <see cref="CompositeVM{VM}"/> of <see cref="NoteVM"/>
///     (auto-construct on add; its <see cref="CompositeVM{VM}.Current"/> is the note selection),
///   * visible notes = <see cref="FilteredCompositeVM{VM}"/> over the composite
///     (starred flag, custom filter, search term),
///   * paged view = <see cref="PagedComposition{TVM}"/> over the filtered view,
///   * search = <see cref="SearchableState{TItem}"/> (debounced 150 ms).
/// </summary>
public sealed class NotesViewVM
    : ComponentVMBase,
      IPageable,
      IFilterable<NoteVM>,
      ISearchable,
      IReconstructable,
      IDisposable
{
    private readonly INoteRepository _repo;
    private readonly IDialogService? _dialogService;
    private readonly INotificationHub? _notificationHub;
    private readonly Func<NoteVM, Task>? _saveNote;
    private readonly IMessageHub _hub;
    private readonly IScheduler _searchScheduler;

    private readonly CompositeVM<NoteVM> _inner;
    private readonly FilteredCompositeVM<NoteVM> _view;
    private readonly PagedComposition<NoteVM> _paged;
    // Stable, in-place-synced page slice bound by the ListBox. Re-publishing a
    // fresh list per recompute made the ListBox reset its items and write
    // SelectedItem = null back through the TwoWay Current binding, unbinding
    // the editor and discarding its draft on every refilter.
    private readonly System.Collections.ObjectModel.ObservableCollection<NoteVM> _visible = new();
    private readonly System.Collections.ObjectModel.ReadOnlyObservableCollection<NoteVM> _visibleView;
    private bool _syncingVisible;
    private bool _reselecting;

    private readonly BehaviorSubject<bool> _showStarredOnly = new(false);
    private readonly BehaviorSubject<Unit> _stateSubject = new(Unit.Default);
    private readonly SearchableState<NoteVM> _search;

    // The notes load (spec/23): one resource per view-model. Its loader reads
    // _requestedNotebookId when a load starts; BindToAsync commits only a value
    // that still matches the latest request (CommitLoadedNotes).
    private readonly AsyncResourceVM<NotebookNotes> _notesLoad;
    private string? _requestedNotebookId;
    private int _bindGeneration;
    private NotebookNotes? _appliedNotes;
    private bool _showStarredOnlyField;
    private bool _currentNotebookIsReadOnly;
    private System.Predicate<NoteVM>? _filter;
    private bool _ownDisposed;

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    /// <summary>Public hub accessor.</summary>
    public new IMessageHub Hub => base.Hub;

    /// <summary>The inner composite storing all loaded notes (unfiltered).</summary>
    public CompositeVM<NoteVM> Inner => _inner;

    /// <summary>Filtered + searched items (paged source), the view's visible projection.</summary>
    public IReadOnlyList<NoteVM> FilteredItems => _view.Visible;

    /// <summary>
    /// Items on the current page (decoded slice over <see cref="FilteredItems"/>).
    /// A stable collection instance updated in place, so a bound selector keeps
    /// its selection across refilters.
    /// </summary>
    public IReadOnlyList<NoteVM> VisibleItems => _visibleView;

    // ── ISearchable (debounced 150 ms via SearchableState) ────────────────

    /// <inheritdoc/>
    public string SearchTerm
    {
        get => _search.SearchTerm;
        set
        {
            // Publish only when SearchableState's effective term changes: a
            // same-value write (a two-way binding echoing back) or a write
            // after dispose leaves the term as it was and publishes nothing.
            var previous = _search.SearchTerm;
            _search.SearchTerm = value;
            if (string.Equals(_search.SearchTerm, previous, StringComparison.Ordinal)) return;
            NotifyPropertyChanged(nameof(SearchTerm));
        }
    }

    /// <inheritdoc/>
    public bool CanSearch() => _search.CanSearch();

    /// <inheritdoc/>
    public void Search() => _search.Search();

    /// <summary>True when current filters / search produce no visible items.</summary>
    public bool IsEmpty => _view.VisibleCount == 0;

    /// <summary>"Page X of Y" label (plan §3.a.8).</summary>
    public string PageLabel => $"Page {CurrentPageIndex + 1} of {Math.Max(1, PageCount)}";

    /// <summary>Derived empty-state projection for framework-component parity.</summary>
    public DerivedProperty<bool> IsEmptyDerived { get; }

    /// <summary>Derived page-label projection for framework-component parity.</summary>
    public DerivedProperty<string> PageLabelDerived { get; }

    /// <summary>INPC-aware sidecar for <see cref="IsEmptyDerived"/>.</summary>
    public BindableDerived<bool> IsEmptyBindable { get; }

    /// <summary>INPC-aware sidecar for <see cref="PageLabelDerived"/>.</summary>
    public BindableDerived<string> PageLabelBindable { get; }

    // ── IFilterable ─────────────────────────────────────────────────────────

    /// <inheritdoc/>
    public System.Predicate<NoteVM>? Filter
    {
        get => _filter;
        set
        {
            if (ReferenceEquals(_filter, value)) return;
            _filter = value;
            RefreshView();
        }
    }

    /// <inheritdoc/>
    public bool CanFilter() => Status == VMx.Lifecycle.ConstructionStatus.Constructed;

    /// <summary>
    /// Two-way bool: when true, only starred notes are visible.
    /// Implemented as a thin wrapper around <see cref="Filter"/>.
    /// </summary>
    public bool ShowStarredOnly
    {
        get => _showStarredOnlyField;
        set
        {
            if (_showStarredOnlyField == value) return;
            _showStarredOnlyField = value;
            _showStarredOnly.OnNext(value);
            NotifyPropertyChanged(nameof(ShowStarredOnly));
            RefreshView();
        }
    }

    // ── IPageable (delegates to inner PagedComposition) ───────────────────

    /// <inheritdoc/>
    public int PageSize
    {
        get => _paged.PageSize;
        set => _paged.PageSize = value;
    }

    /// <inheritdoc/>
    public int CurrentPageIndex
    {
        get => _paged.CurrentPageIndex;
        set => _paged.CurrentPageIndex = value;
    }

    /// <inheritdoc/>
    public int PageCount => _paged.PageCount;

    /// <inheritdoc/>
    public bool IsPagingEnabled => _paged.IsPagingEnabled;

    /// <inheritdoc/>
    public void MoveToFirstPage() => _paged.MoveToFirstPage();

    /// <inheritdoc/>
    public void MoveToPreviousPage() => _paged.MoveToPreviousPage();

    /// <inheritdoc/>
    public void MoveToNextPage() => _paged.MoveToNextPage();

    /// <inheritdoc/>
    public void MoveToLastPage() => _paged.MoveToLastPage();

    /// <summary>Bindable command for first page (plan §3.a.8); the pager's own command.</summary>
    public ICommand MoveToFirstPageCommand => _paged.MoveToFirstPageCommand;
    /// <summary>Bindable command for previous page; the pager's own command.</summary>
    public ICommand MoveToPreviousPageCommand => _paged.MoveToPreviousPageCommand;
    /// <summary>Bindable command for next page; the pager's own command.</summary>
    public ICommand MoveToNextPageCommand => _paged.MoveToNextPageCommand;
    /// <summary>Bindable command for last page; the pager's own command.</summary>
    public ICommand MoveToLastPageCommand => _paged.MoveToLastPageCommand;

    // ── Current note (selected from the paged list) ───────────────────────

    /// <summary>
    /// Currently selected note (two-way bindable). The selection is the inner
    /// composite's <see cref="CompositeVM{VM}.Current"/>.
    /// </summary>
    public NoteVM? Current
    {
        get => _reselecting ? null : _inner.Current;
        set
        {
            // Inert after dispose: the composite refuses a selection once disposed.
            if (_ownDisposed) return;
            if (ReferenceEquals(_inner.Current, value)) return;
            // A refilter never changes the selection (ADR-0201 §2.1): ignore
            // the null a bound selector writes back while the visible slice is
            // being synced and the current note drops out.
            if ((_syncingVisible || _reselecting) && value is null) return;
            _inner.Current = value;
        }
    }

    /// <summary>The id of the notebook this view is currently bound to (or null).</summary>
    public string? BoundNotebookId { get; private set; }

    /// <summary>Readonly flag of the currently-bound notebook, supplied by the host.</summary>
    public bool CurrentNotebookIsReadOnly
    {
        get => _currentNotebookIsReadOnly;
        set
        {
            if (_currentNotebookIsReadOnly == value) return;
            _currentNotebookIsReadOnly = value;
            NotifyPropertyChanged(nameof(CurrentNotebookIsReadOnly));
        }
    }

    /// <summary>
    /// The load status of the bound notebook's notes (spec/23 §2):
    /// <see cref="AsyncResourceStatus.Loading"/> while a request runs and
    /// <see cref="AsyncResourceStatus.Error"/> after the repository failed.
    /// </summary>
    public AsyncResourceStatus NotesLoadStatus => _notesLoad.State.Status;

    /// <summary>The status line of the notes pane: loading or failure text, empty otherwise.</summary>
    public string NotesStatusText => NotesLoadStatus switch
    {
        AsyncResourceStatus.Loading => "Loading notes…",
        AsyncResourceStatus.Error => "Could not load notes.",
        _ => string.Empty,
    };

    /// <summary>
    /// Requests the notes of <paramref name="notebookId"/> and returns once the
    /// outcome is applied. The latest request wins. A loaded notebook replaces the
    /// items and becomes <see cref="BoundNotebookId"/>; a failed load leaves both
    /// unchanged and sets <see cref="NotesLoadStatus"/> to
    /// <see cref="AsyncResourceStatus.Error"/> (the call does not throw).
    /// </summary>
    public async Task BindToAsync(string notebookId, CancellationToken ct = default)
    {
        var generation = ++_bindGeneration;
        _requestedNotebookId = notebookId;
        await _notesLoad.RefreshAsync(ct).ConfigureAwait(false);
        await CommitLoadedNotesAsync(generation).ConfigureAwait(false);
    }

    // The commit runs on the foreground: ReplaceItems raises INPC into live XAML
    // bindings, and the await above resumes off the UI thread (ConfigureAwait(false)).
    // With the test dispatcher (Immediate) it runs inline, keeping awaited binds
    // deterministic.
    private Task CommitLoadedNotesAsync(int generation)
    {
        var committed = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        Dispatcher.Foreground.Schedule(() =>
        {
            try
            {
                CommitLoadedNotes(generation);
                committed.SetResult();
            }
            catch (Exception error)
            {
                committed.SetException(error);
            }
        });
        return committed.Task;
    }

    // Only the newest request may commit (spec/23 §6). The state is read at commit
    // time, so a load that completes after a newer request started, or that a
    // cancelled request left in place, is not applied to the items.
    private void CommitLoadedNotes(int generation)
    {
        if (_ownDisposed || Status != VMx.Lifecycle.ConstructionStatus.Constructed) return;
        if (generation != _bindGeneration) return;
        var snapshot = _notesLoad.State;
        if (snapshot.Status != AsyncResourceStatus.Ready || snapshot.Value is not { } loaded) return;
        if (!string.Equals(loaded.NotebookId, _requestedNotebookId, StringComparison.Ordinal)) return;
        // The same accepted value again (a request that completes after its notebook
        // was applied) must not dispose the live children a second time.
        if (ReferenceEquals(loaded, _appliedNotes)) return;
        BoundNotebookId = loaded.NotebookId;
        ReplaceItems(loaded.Notes);
        _appliedNotes = loaded;
    }

    // Reads the requested id when the load starts, so the value names the notebook
    // it was loaded for.
    private async Task<NotebookNotes> LoadRequestedNotesAsync(CancellationToken ct)
    {
        var notebookId = _requestedNotebookId
            ?? throw new InvalidOperationException("No notebook was requested.");
        var notes = await _repo.LoadNotesAsync(notebookId, ct);
        return new NotebookNotes(notebookId, notes);
    }

    // The resource raises on whichever thread ran the transition, so the status
    // projections re-raise on the foreground.
    private void OnNotesLoadPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName != nameof(AsyncResourceVM<NotebookNotes>.State)) return;
        Dispatcher.Foreground.Schedule(() =>
        {
            if (_ownDisposed) return;
            NotifyPropertyChanged(nameof(NotesLoadStatus));
            NotifyPropertyChanged(nameof(NotesStatusText));
        });
    }

    /// <summary>
    /// Refreshes the list row for <paramref name="note"/> after an external
    /// update (save): re-seats the persisted model into the matching
    /// <see cref="NoteVM"/> and re-runs the combined filter so row labels,
    /// the star marker, and the starred filter reflect the saved values.
    /// </summary>
    public void RefreshNote(NoteModel note)
    {
        NoteVM? match = null;
        foreach (var vm in _inner)
        {
            if (string.Equals(vm.Model.Id, note.Id, StringComparison.Ordinal))
            {
                match = vm;
                break;
            }
        }
        if (match is null) return;
        match.Model = note;
        RefreshView();
    }

    private void ReplaceItems(IReadOnlyList<NoteModel> notes)
    {
        // The previous notes leave the composite and are disposed (a removal
        // does not dispose, ch. 06 §5); the composite auto-constructs the new ones.
        DisposeNotes();

        using (_inner.BatchUpdate())
        {
            foreach (var note in notes)
            {
                _inner.Add(new NoteVM(
                    name: $"note:{note.Id}",
                    model: note,
                    hub: _hub,
                    dispatcher: Dispatcher,
                    onDelete: DeleteNoteAsyncInternal,
                    // Live-binding invariant: the capability bar projects
                    // NoteVM.SaveCommand/CloseCommand, but nothing wired the
                    // handlers — both actions were silent no-ops.
                    onClose: vm =>
                    {
                        if (ReferenceEquals(Current, vm)) Current = null;
                    },
                    // ADR-0201 §2.3: the host's save-note hook decides what a note
                    // save persists; without one, the stored model is saved.
                    onSave: vm => _saveNote is not null ? _saveNote(vm) : _repo.SaveNoteAsync(vm.Model),
                    confirmDelete: _dialogService is null
                        ? null
                        : n => _dialogService.Confirm(
                            $"Delete “{n.Title}”?",
                            title: "Delete note"),
                    notificationHub: _notificationHub));
            }
        }
        _paged.MoveToFirstPage();
    }

    private async Task DeleteNoteAsyncInternal(NoteVM note)
    {
        await _repo.DeleteNoteAsync(note.Model.Id).ConfigureAwait(false);
        // The continuation runs off the UI thread (ConfigureAwait(false));
        // the mutations below raise INPC into live XAML bindings — marshal
        // (live binding).
        Dispatcher.Foreground.Schedule(() =>
        {
            if (!_inner.Contains(note)) return;
            // Removing the current note clears the selection (ch. 06 §4.3); the
            // view refilters on the composite's change. A removal does not
            // dispose, so the note is disposed here.
            _inner.Remove(note);
            note.Dispose();
        });
    }

    // The view's predicate reads the live starred flag, custom filter and search
    // term on every run, so Refresh() sees the same state as a predicate change.
    private Func<NoteVM, bool> BuildPredicate() => n =>
        (!_showStarredOnlyField || n.Model.Starred)
        && (_filter is null || _filter(n))
        && NoteSearch.Matches(n.Model, _search.SearchTerm);

    private void RefreshView()
    {
        // Inert after dispose: the debounced search subscription can fire during
        // teardown, and the view is frozen once disposed.
        if (_ownDisposed) return;
        _view.Refresh();
    }

    private void OnViewChanged(object? sender, EventArgs e)
    {
        if (_ownDisposed) return;
        NotifyPropertyChanged(nameof(FilteredItems));
        NotifyPropertyChanged(nameof(IsEmpty));
        NotifyPropertyChanged(nameof(PageLabel));
        _stateSubject.OnNext(Unit.Default);
    }

    // The composite owns the selection: re-raise its Current for this view-model's bindings.
    private void OnInnerPropertyChanged(object? sender, PropertyChangedEventArgs e)
    {
        if (e.PropertyName == nameof(Current)) NotifyPropertyChanged(nameof(Current));
    }

    // Copies the notes out, clears the composite, then disposes each copy. A
    // removal does not dispose a child (ch. 06 §5), so this is the dispose point.
    private void DisposeNotes()
    {
        var notes = _inner.Snapshot().ToArray();
        _inner.Clear();
        foreach (var note in notes) note.Dispose();
    }

    private void ReleaseChildren()
    {
        DisposeNotes();
        BoundNotebookId = null;
        _appliedNotes = null;
    }

    private NotesViewVM(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        INoteRepository repo,
        int pageSize,
        TimeSpan searchDebounce,
        IScheduler? searchScheduler,
        IDialogService? dialogService,
        INotificationHub? notificationHub,
        Func<NoteVM, Task>? saveNote)
        : base(name, hint, hub, dispatcher, onConstruct: null, onDestruct: null)
    {
        _repo = repo;
        _dialogService = dialogService;
        _notificationHub = notificationHub;
        _saveNote = saveNote;
        _hub = hub;
        _searchScheduler = searchScheduler ?? ImmediateScheduler.Instance;

        // Storage and selection: auto-construct on add, and a member of this VM
        // (constructed and disposed with it, ch. 06 §5, component-family §6.2.3.7).
        _inner = OwnMember(CompositeVM<NoteVM>.Builder()
            .Name($"{name}:inner")
            .Services(hub, dispatcher)
            .Children(() => Array.Empty<NoteVM>())
            .AutoConstructOnAdd(true)
            .Build());
        _inner.PropertyChanged += OnInnerPropertyChanged;
        Own(() => _inner.PropertyChanged -= OnInnerPropertyChanged);

        // The notes load needs no construct: its intents run from Idle (spec/23 §4).
        _notesLoad = Own(new AsyncResourceVM<NotebookNotes>(
            name: $"{name}:notes-load",
            loader: LoadRequestedNotesAsync,
            hub: hub,
            dispatcher: dispatcher));
        _notesLoad.PropertyChanged += OnNotesLoadPropertyChanged;
        Own(() => _notesLoad.PropertyChanged -= OnNotesLoadPropertyChanged);

        _search = new SearchableState<NoteVM>(
            items: () => _inner,
            // The debounced term emission (below) refreshes the view, which runs
            // this same term match through BuildPredicate().
            predicate: (n, term) => NoteSearch.Matches(n.Model, term),
            debounce: searchDebounce,
            scheduler: _searchScheduler);

        _view = Own(new FilteredCompositeVM<NoteVM>(_inner, BuildPredicate()));
        _view.Changed += OnViewChanged;

        _paged = new PagedComposition<NoteVM>(_view, pageSize);
        _visibleView = new System.Collections.ObjectModel.ReadOnlyObservableCollection<NoteVM>(_visible);
        _paged.PropertyChanged += OnPagedPropertyChanged;

        // Whenever the debounced search term changes, refresh the view. Marshalled
        // onto the dispatcher foreground: SearchableState throttles on a background
        // scheduler, and the view's refresh raises INPC into the UI-bound slice.
        _search.Filtered.ObserveOn(Dispatcher.Foreground).Subscribe(_ => RefreshView());

        IsEmptyDerived = DerivedProperty.From(
            _stateSubject,
            _ => _view.VisibleCount == 0);
        PageLabelDerived = DerivedProperty.From(
            _stateSubject,
            _ => PageLabel);
        IsEmptyBindable = new BindableDerived<bool>(IsEmptyDerived);
        PageLabelBindable = new BindableDerived<string>(PageLabelDerived);
    }

    private void OnPagedPropertyChanged(object? _, PropertyChangedEventArgs e)
    {
        // Re-broadcast paged changes through our own INPC + hub so subscribers
        // bound to NotesViewVM (not the inner PagedComposition) see them.
        var propertyName = e.PropertyName ?? string.Empty;
        if (propertyName.Length == 0)
            RaisePropertyChanged(propertyName);
        else
            NotifyPropertyChanged(propertyName);
        // Page index/size/count changes also change the "Page X of Y" label
        // and the visible-items slice. The pager raises "Items" on every view
        // refresh (a refilter), so the slice follows the view too.
        if (e.PropertyName is nameof(CurrentPageIndex) or nameof(PageCount) or nameof(PageSize) or "Items")
        {
            NotifyPropertyChanged(nameof(PageLabel));
            SyncVisible();
            _stateSubject.OnNext(Unit.Default);
        }
    }

    private void SyncVisible()
    {
        // Diff the page slice into the stable collection: remove items that
        // left the page, then insert/reorder so an item that stays on the page
        // is never removed (a bound selector keeps it selected).
        var target = _paged.Items.ToList();
        var keep = new HashSet<NoteVM>(target, ReferenceEqualityComparer.Instance);
        var current = _inner.Current;
        var currentWasVisible = current is not null && _visible.Any(n => ReferenceEquals(n, current));
        _syncingVisible = true;
        try
        {
            for (var i = _visible.Count - 1; i >= 0; i--)
            {
                if (!keep.Contains(_visible[i])) _visible.RemoveAt(i);
            }
            for (var i = 0; i < target.Count; i++)
            {
                if (i < _visible.Count && ReferenceEquals(_visible[i], target[i])) continue;
                var existing = _visible.IndexOf(target[i]);
                if (existing >= 0) _visible.Move(existing, i);
                else _visible.Insert(i, target[i]);
            }
        }
        finally
        {
            _syncingVisible = false;
        }
        NotifyPropertyChanged(nameof(VisibleItems));
        // ADR-0201 §2.1: when the current note goes back into the slice, a
        // bound list must select its row again. Current itself did not change,
        // so raise INPC only: a hub change would rebind the editor and discard
        // the draft. An Avalonia binding skips a re-raise with the value it
        // last read, so the getter reads null once and then the note again.
        if (current is not null && !currentWasVisible && keep.Contains(current))
        {
            _reselecting = true;
            try
            {
                RaisePropertyChanged(nameof(Current));
            }
            finally
            {
                _reselecting = false;
            }
            RaisePropertyChanged(nameof(Current));
        }
    }

    /// <inheritdoc/>
    protected override void OnConstruct() =>
        CompleteLifecycleHookAfter(TransitionChildrenAsync(new[] { _inner }, construct: true));

    /// <inheritdoc/>
    protected override void OnDestruct()
    {
        _notesLoad.Cancel();
        ReleaseChildren();
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            new[] { _inner }, construct: false, after: () => base.OnDestruct()));
    }

    /// <inheritdoc/>
    public override void Dispose()
    {
        if (_ownDisposed) { base.Dispose(); return; }
        _ownDisposed = true;
        // kept in the hook: the notes load is cancelled, and the paged source is
        // detached, before the members they feed are disposed.
        _notesLoad.Cancel();
        ReleaseChildren();
        _view.Changed -= OnViewChanged;
        _paged.PropertyChanged -= OnPagedPropertyChanged;
        _paged.Dispose();
        _search.Dispose();
        IsEmptyBindable.Dispose();
        PageLabelBindable.Dispose();
        IsEmptyDerived.Dispose();
        PageLabelDerived.Dispose();
        _showStarredOnly.OnCompleted();
        _showStarredOnly.Dispose();
        _stateSubject.OnCompleted();
        _stateSubject.Dispose();
        // The member _inner and the owned view are disposed by the base.
        base.Dispose();
    }

    /// <summary>Returns a new empty builder.</summary>
    public static NotesViewVMBuilder Builder() => NotesViewVMBuilder.Empty;

    /// <summary>Immutable fluent builder (spec ch. 10).</summary>
    public sealed class NotesViewVMBuilder
    {
        private readonly string? _name;
        private readonly string _hint;
        private readonly IMessageHub? _hub;
        private readonly IDispatcher? _dispatcher;
        private readonly INoteRepository? _repo;
        private readonly int _pageSize;
        private readonly TimeSpan _searchDebounce;
        private readonly IScheduler? _searchScheduler;
        private readonly IDialogService? _dialogService;
        private readonly INotificationHub? _notificationHub;
        private readonly Func<NoteVM, Task>? _saveNote;

        internal static readonly NotesViewVMBuilder Empty = new();
        private NotesViewVMBuilder()
        {
            _hint = "";
            _pageSize = 5;
            _searchDebounce = TimeSpan.FromMilliseconds(150);
        }
        private NotesViewVMBuilder(
            string? name, string hint,
            IMessageHub? hub, IDispatcher? dispatcher, INoteRepository? repo,
            int pageSize, TimeSpan searchDebounce, IScheduler? searchScheduler,
            IDialogService? dialogService, INotificationHub? notificationHub,
            Func<NoteVM, Task>? saveNote)
        {
            _name = name; _hint = hint; _hub = hub; _dispatcher = dispatcher;
            _repo = repo; _pageSize = pageSize;
            _searchDebounce = searchDebounce; _searchScheduler = searchScheduler;
            _dialogService = dialogService; _notificationHub = notificationHub;
            _saveNote = saveNote;
        }

        /// <summary>Sets the required Name.</summary>
        public NotesViewVMBuilder Name(string name)
            => new(name, _hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Sets the optional Hint.</summary>
        public NotesViewVMBuilder Hint(string hint)
            => new(_name, hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Sets the required Services.</summary>
        public NotesViewVMBuilder Services(IMessageHub hub, IDispatcher dispatcher)
            => new(_name, _hint, hub, dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Sets the required Repository.</summary>
        public NotesViewVMBuilder Repository(INoteRepository repo)
            => new(_name, _hint, _hub, _dispatcher, repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Overrides the optional page size (default 5 per plan §3.a.8).</summary>
        public NotesViewVMBuilder PageSize(int size)
            => new(_name, _hint, _hub, _dispatcher, _repo, size, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Overrides the optional search debounce (default 150 ms).</summary>
        public NotesViewVMBuilder SearchDebounce(TimeSpan debounce)
            => new(_name, _hint, _hub, _dispatcher, _repo, _pageSize, debounce, _searchScheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>Overrides the optional debounce scheduler (default Immediate).</summary>
        public NotesViewVMBuilder SearchScheduler(IScheduler scheduler)
            => new(_name, _hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, scheduler, _dialogService, _notificationHub, _saveNote);
        /// <summary>
        /// Sets the optional dialog service. When set, each <see cref="NoteVM"/>
        /// in the list wires its <see cref="NoteVM.DeleteCommand"/> through
        /// <see cref="VMx.Commands.ConfirmationDecoratorCommand"/> calling
        /// <see cref="IDialogService.Confirm"/> before deletion (spec §5.2.8).
        /// </summary>
        public NotesViewVMBuilder DialogService(IDialogService dialogService)
            => new(_name, _hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, dialogService, _notificationHub, _saveNote);
        /// <summary>
        /// Sets the optional notification hub. When set, each successful
        /// note-delete publishes a "Note deleted" notification (spec §6.2).
        /// </summary>
        public NotesViewVMBuilder NotificationHub(INotificationHub notificationHub)
            => new(_name, _hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, notificationHub, _saveNote);
        /// <summary>
        /// Sets the optional save-note hook. When set, each <see cref="NoteVM"/>
        /// save (<see cref="NoteVM.SaveCommand"/>, which the capability bar
        /// projects) runs it instead of saving the stored model (ADR-0201 §2.3).
        /// </summary>
        public NotesViewVMBuilder SaveNote(Func<NoteVM, Task> saveNote)
            => new(_name, _hint, _hub, _dispatcher, _repo, _pageSize, _searchDebounce, _searchScheduler, _dialogService, _notificationHub, saveNote);

        /// <summary>Builds the VM after validation.</summary>
        public NotesViewVM Build()
        {
            BuilderValidationException.Require(_name, "Name");
            BuilderValidationException.Require(_hub, "Hub");
            BuilderValidationException.Require(_dispatcher, "Dispatcher");
            BuilderValidationException.Require(_repo, "Repository");
            return new NotesViewVM(
                _name!, _hint, _hub!, _dispatcher!, _repo!,
                _pageSize, _searchDebounce, _searchScheduler,
                _dialogService, _notificationHub, _saveNote);
        }
    }
}
