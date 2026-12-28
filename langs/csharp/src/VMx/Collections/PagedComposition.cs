using System.Collections.Specialized;
using System.ComponentModel;
using System.Reactive;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Collections;

/// <summary>
/// Decorates any <see cref="IEnumerable{TVM}"/> source with paged-view
/// semantics, implementing <see cref="IPageable"/>.
///
/// <para>
/// The underlying source is never mutated; this class computes a read-only
/// slice on demand. If the source also implements
/// <see cref="INotifyCollectionChanged"/>, mutations are observed and
/// <see cref="PageCount"/> / <see cref="Items"/> are updated automatically.
/// </para>
///
/// <para>
/// <see cref="PageSize"/> = 0 disables paging: all source items appear on a
/// single page (<see cref="PageCount"/> = 1, <see cref="IsPagingEnabled"/> = false).
/// </para>
///
/// <para>
/// Empty source with <see cref="PageSize"/> &gt; 0: <see cref="PageCount"/> = 0,
/// <see cref="CurrentPageIndex"/> is clamped to 0, <see cref="Items"/> is empty.
/// </para>
///
/// <para>
/// The four page moves are also available as <see cref="RelayCommand"/>s
/// (<see cref="MoveToFirstPageCommand"/> and its siblings). An unobserved source
/// is re-read by <see cref="Refresh"/>.
/// </para>
///
/// See spec/21-collections.md §5, ADR-0023 and ADR-0308.
/// </summary>
/// <typeparam name="TVM">Element type.</typeparam>
public sealed class PagedComposition<TVM> : IPageable, INotifyPropertyChanged, IDisposable, INativeNodeSource
{
    private readonly IEnumerable<TVM> _source;
    private int _pageSize;
    private int _currentPageIndex;
    private bool _disposed;

    // Feeds the page-command triggers: a CurrentPageIndex or PageCount change (ADR-0308).
    private readonly Subject<Unit> _pagerChanges = new();

    // Built on first read and cached (ADR-0159). The helper owns them: Dispose disposes them.
    private RelayCommand? _moveToFirstPageCommand;
    private RelayCommand? _moveToPreviousPageCommand;
    private RelayCommand? _moveToNextPageCommand;
    private RelayCommand? _moveToLastPageCommand;

    /// <summary>
    /// Creates a new <see cref="PagedComposition{TVM}"/> over
    /// <paramref name="source"/> with an initial <see cref="PageSize"/> of
    /// <paramref name="pageSize"/>.
    /// </summary>
    /// <param name="source">
    /// The source sequence to page over. It must support repeated
    /// enumeration, because each read enumerates it again. Materialize a
    /// one-shot source first, for example with <c>ToList()</c>; the pager then
    /// pages that copy. Consuming and reader-backed iterators are one-shot.
    /// </param>
    /// <param name="pageSize">
    /// Initial page size (default 0 = paging disabled).
    /// Negative values are clamped to 0.
    /// </param>
    public PagedComposition(IEnumerable<TVM> source, int pageSize = 0)
    {
        _source = source ?? throw new ArgumentNullException(nameof(source));
        _pageSize = pageSize < 0 ? 0 : pageSize;
        _currentPageIndex = 0;

        if (source is INotifyCollectionChanged ncc)
            ncc.CollectionChanged += OnSourceCollectionChanged;
    }

    // ── Native nodes (R15.1) ──────────────────────────────────────────────────
    // Each announced property is a native node of registered reactive state.
    // Count, which is not announced, reads the node of Items: both change
    // together. Each paging call is one library operation: it is refused inside
    // an evaluation frame (R5.7), and commits the nodes of the state that it
    // changes before it publishes (R15.2).

    private static readonly string[] s_pageSizeNodes =
        [nameof(PageSize), nameof(IsPagingEnabled), nameof(PageCount), nameof(Items)];
    private static readonly string[] s_pageIndexNodes = [nameof(CurrentPageIndex), nameof(Items)];
    private static readonly string[] s_sourceNodes = [nameof(PageCount), nameof(Items)];

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, name);
    }

    private void CommitNative(string[] names)
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, names);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is nameof(Count)) name = nameof(Items);
        if (name is not nameof(CurrentPageIndex) && Array.IndexOf(s_pageSizeNodes, name) < 0) return false;
        TrackNative(name);
        return true;
    }

    // Runs body as one library operation unless this pager is disposed: after
    // Dispose, paging calls change no state and emit nothing (ADR-0214).
    private void Run(string operation, Action<PagedComposition<TVM>> body)
        => ReactiveGraph.LibraryOperation(operation, LibraryOperationKind.Publication, (Self: this, Body: body),
            static s =>
            {
                if (!s.Self._disposed) s.Body(s.Self);
            });

    // ── IPageable ─────────────────────────────────────────────────────────────

    /// <inheritdoc/>
    public int PageSize
    {
        get
        {
            TrackNative(nameof(PageSize));
            return _pageSize;
        }
        set => ReactiveGraph.LibraryOperation("PageSize assignment", LibraryOperationKind.Publication,
            (Self: this, Value: value), static s => s.Self.SetPageSize(s.Value));
    }

    private void SetPageSize(int value)
    {
        // After Dispose, paging calls change no state and emit nothing (ADR-0214).
        if (_disposed) return;
        var clamped = value < 0 ? 0 : value;
        if (_pageSize == clamped) return;
        _pageSize = clamped;
        // Before the clamp, which reads the source and can fail.
        CommitNative(s_pageSizeNodes);
        // Re-clamp CurrentPageIndex after page-size change
        ClampCurrentPage();
        OnPropertyChanged(nameof(PageSize));
        OnPropertyChanged(nameof(IsPagingEnabled));
        OnPropertyChanged(nameof(PageCount));
        OnPropertyChanged(nameof(CurrentPageIndex));
        OnPropertyChanged(nameof(Items));
    }

    /// <inheritdoc/>
    public int CurrentPageIndex
    {
        get
        {
            TrackNative(nameof(CurrentPageIndex));
            return _currentPageIndex;
        }
        set => ReactiveGraph.LibraryOperation("CurrentPageIndex assignment", LibraryOperationKind.Publication,
            (Self: this, Value: value), static s =>
            {
                if (!s.Self._disposed) s.Self.MoveTo(s.Self.ClampIndex(s.Value));
            });
    }

    /// <inheritdoc/>
    public int PageCount
    {
        get
        {
            TrackNative(nameof(PageCount));
            if (_pageSize == 0) return 1;
            var count = SourceCount();
            // Spec §5.4: empty source → PageCount == 0 (not max(1, …))
            return count == 0 ? 0 : (int)Math.Ceiling((double)count / _pageSize);
        }
    }

    /// <inheritdoc/>
    public bool IsPagingEnabled
    {
        get
        {
            TrackNative(nameof(IsPagingEnabled));
            return _pageSize > 0;
        }
    }

    /// <inheritdoc/>
    public void MoveToFirstPage() => Run("MoveToFirstPage()", static self => self.MoveTo(0));

    /// <inheritdoc/>
    public void MoveToPreviousPage() => Run("MoveToPreviousPage()", static self =>
    {
        // Clamp a stale index first (ADR-0251), so the target is on a page in range.
        var last = Math.Max(0, self.PageCount - 1);
        var current = Math.Min(Math.Max(self._currentPageIndex, 0), last);
        self.MoveTo(Math.Max(0, current - 1));
    });

    /// <inheritdoc/>
    public void MoveToNextPage() => Run("MoveToNextPage()", static self =>
    {
        // Clamp a stale index first (ADR-0251), so the target is on a page in range.
        var last = Math.Max(0, self.PageCount - 1);
        var current = Math.Min(Math.Max(self._currentPageIndex, 0), last);
        self.MoveTo(Math.Min(current + 1, last));
    });

    /// <inheritdoc/>
    public void MoveToLastPage() => Run("MoveToLastPage()", static self => self.MoveTo(Math.Max(0, self.PageCount - 1)));

    // ── Page commands (spec/21 §5.1, ADR-0308) ───────────────────────────────

    /// <summary>
    /// Runs <see cref="MoveToFirstPage"/> when <see cref="CurrentPageIndex"/> is past the first page.
    /// This pager owns the command: <see cref="Dispose"/> disposes it, and callers must not.
    /// </summary>
    public RelayCommand MoveToFirstPageCommand =>
        _moveToFirstPageCommand ??= BuildCommand(() => CurrentPageIndex > 0, MoveToFirstPage);

    /// <summary>
    /// Runs <see cref="MoveToPreviousPage"/> when <see cref="CurrentPageIndex"/> is past the first page.
    /// This pager owns the command: <see cref="Dispose"/> disposes it, and callers must not.
    /// </summary>
    public RelayCommand MoveToPreviousPageCommand =>
        _moveToPreviousPageCommand ??= BuildCommand(() => CurrentPageIndex > 0, MoveToPreviousPage);

    /// <summary>
    /// Runs <see cref="MoveToNextPage"/> when <see cref="CurrentPageIndex"/> is before the last page.
    /// This pager owns the command: <see cref="Dispose"/> disposes it, and callers must not.
    /// </summary>
    public RelayCommand MoveToNextPageCommand =>
        _moveToNextPageCommand ??= BuildCommand(() => CurrentPageIndex < PageCount - 1, MoveToNextPage);

    /// <summary>
    /// Runs <see cref="MoveToLastPage"/> when <see cref="CurrentPageIndex"/> is before the last page.
    /// This pager owns the command: <see cref="Dispose"/> disposes it, and callers must not.
    /// </summary>
    public RelayCommand MoveToLastPageCommand =>
        _moveToLastPageCommand ??= BuildCommand(() => CurrentPageIndex < PageCount - 1, MoveToLastPage);

    /// <summary>
    /// Re-reads an unobserved source and clamps <see cref="CurrentPageIndex"/> to it. Call it when the
    /// source changes without a change stream the pager can see. It publishes <see cref="PageCount"/>,
    /// <see cref="CurrentPageIndex"/> when the clamp moved it, and <see cref="Items"/>. After
    /// <see cref="Dispose"/> it changes nothing and publishes nothing (ADR-0308).
    /// </summary>
    public void Refresh() => Run("Refresh()", static self => self.RefreshFromSource());

    // ── PagedComposition-specific surface ─────────────────────────────────────

    /// <summary>The decorated source sequence (never mutated by this class).</summary>
    public IEnumerable<TVM> Source => _source;

    /// <summary>
    /// The items on the current page.  Re-enumerated on each access.
    /// Returns an empty sequence when the source is empty or
    /// <see cref="PageSize"/> is 0 but the source is also empty.
    /// </summary>
    public IEnumerable<TVM> Items
    {
        get
        {
            TrackNative(nameof(Items));
            if (_pageSize == 0) return _source;

            var count = SourceCount();
            if (count == 0) return Enumerable.Empty<TVM>();

            var skip = _currentPageIndex * _pageSize;
            return _source.Skip(skip).Take(_pageSize);
        }
    }

    /// <summary>
    /// The number of items on the current page (not the total source count).
    /// </summary>
    public int Count => Items.Count();

    // ── INotifyPropertyChanged ────────────────────────────────────────────────

    /// <summary>Fires when a property of this composition changes.</summary>
    public event PropertyChangedEventHandler? PropertyChanged;

    // ── Internal ──────────────────────────────────────────────────────────────

    // The source causes this, so a failure of an observer of a dependent does
    // not reach it or skip its later handlers.
    private void OnSourceCollectionChanged(object? sender, NotifyCollectionChangedEventArgs e)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Publication, this,
            static self => self.RefreshFromSource(), streamFed: true);

    // Re-clamps and publishes; shared by the observed handler and Refresh().
    private void RefreshFromSource()
    {
        // The source changed already, and the clamp reads it and can fail.
        CommitNative(s_sourceNodes);
        // Re-clamp: if CurrentPageIndex is now beyond the (possibly shrunken) PageCount
        var indexChanged = ClampCurrentPage();

        OnPropertyChanged(nameof(PageCount));
        if (indexChanged) OnPropertyChanged(nameof(CurrentPageIndex));
        OnPropertyChanged(nameof(Items));
    }

    private int SourceCount()
    {
        if (_source is IReadOnlyCollection<TVM> roc) return roc.Count;
        if (_source is ICollection<TVM> col) return col.Count;
        return _source.Count();
    }

    // Stores a page move and publishes it only when it changes the stored index (ADR-0251).
    private void MoveTo(int target)
    {
        if (_currentPageIndex == target) return;
        _currentPageIndex = target;
        CommitNative(s_pageIndexNodes);
        OnPropertyChanged(nameof(CurrentPageIndex));
        OnPropertyChanged(nameof(Items));
    }

    // Clamps the stored index to the pages of the source. Returns whether it changed.
    private bool ClampCurrentPage()
    {
        var clamped = ClampIndex(_currentPageIndex);
        if (clamped == _currentPageIndex) return false;
        _currentPageIndex = clamped;
        CommitNative(s_pageIndexNodes);
        return true;
    }

    private int ClampIndex(int index)
    {
        // When PageCount == 0 (empty source + paging enabled), index stays at 0
        var max = Math.Max(0, PageCount - 1);
        if (index < 0) return 0;
        if (index > max) return max;
        return index;
    }

    private void OnPropertyChanged(string name)
    {
        PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
        // The command predicates read only these two names, so only they re-evaluate the commands.
        // The guard keeps a handler that disposes the pager from reaching a disposed subject.
        if (!_disposed && name is nameof(CurrentPageIndex) or nameof(PageCount))
            _pagerChanges.OnNext(Unit.Default);
    }

    // A command read after disposal is built without the trigger subject and disposed at
    // once, so it is inert (ADR-0214, ADR-0068).
    private RelayCommand BuildCommand(Func<bool> predicate, Action task)
    {
        var builder = RelayCommand.Builder().UntrackedPredicate().Predicate(predicate).Task(task);
        if (!_disposed)
            builder = builder.Triggers(_pagerChanges);
        var command = builder.Build();
        if (_disposed) command.Dispose();
        return command;
    }

    /// <summary>
    /// Detaches from the source's <see cref="INotifyCollectionChanged"/> event and disposes the page
    /// commands that were read, then completes their trigger stream. After disposal,
    /// <see cref="PageSize"/> and <see cref="CurrentPageIndex"/> writes, the four move calls and
    /// <see cref="Refresh"/> change no state and raise no <see cref="PropertyChanged"/> event, and
    /// every page command is inert. Reads keep the last page size and page index (ADR-0214).
    /// </summary>
    public void Dispose() => Run("Dispose()", static self => self.DisposeCore());

    private void DisposeCore()
    {
        _disposed = true;
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        if (_source is INotifyCollectionChanged ncc)
            ncc.CollectionChanged -= OnSourceCollectionChanged;

        // A throwing step does not skip a later one; the first failure is rethrown (#768).
        ExceptionDispatchInfo? firstError = null;
        if (_moveToFirstPageCommand is not null)
            FirstFailure.Capture(ref firstError, _moveToFirstPageCommand.Dispose);
        if (_moveToPreviousPageCommand is not null)
            FirstFailure.Capture(ref firstError, _moveToPreviousPageCommand.Dispose);
        if (_moveToNextPageCommand is not null)
            FirstFailure.Capture(ref firstError, _moveToNextPageCommand.Dispose);
        if (_moveToLastPageCommand is not null)
            FirstFailure.Capture(ref firstError, _moveToLastPageCommand.Dispose);
        FirstFailure.Capture(ref firstError, _pagerChanges.OnCompleted);
        FirstFailure.Capture(ref firstError, _pagerChanges.Dispose);
        firstError?.Throw();
    }
}
