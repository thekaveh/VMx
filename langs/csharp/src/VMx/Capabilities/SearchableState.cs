using System.Reactive;
using System.Reactive.Concurrency;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Capabilities;

/// <summary>
/// Composition-friendly helper implementing <see cref="ISearchable"/> with
/// a debounced filter. See spec/06-composite-vm.md §Search / filter and
/// ADR-0014.
/// </summary>
public sealed class SearchableState<TItem> : ISearchable, IDisposable, INativeNodeSource
{
    private readonly Func<IEnumerable<TItem>> _itemsSource;
    private readonly Func<TItem, string, bool> _predicate;
    private readonly BehaviorSubject<string> _termSubject = new("");
    private readonly BehaviorSubject<IReadOnlyList<TItem>> _filteredSubject;
    private readonly IsolatedObservable<IReadOnlyList<TItem>> _filtered;
    private readonly Subject<Unit> _forceSearchSubject = new();
    private readonly IDisposable _subscription;
    private bool _disposed;

    /// <summary>Creates a new <see cref="SearchableState{TItem}"/>.</summary>
    /// <param name="items">Source of items to filter.</param>
    /// <param name="predicate">User-supplied filter: <c>(item, term) =&gt; bool</c>.</param>
    /// <param name="debounce">Search-term debounce (default 1s; pass <see cref="TimeSpan.Zero"/> to disable).</param>
    /// <param name="scheduler">Optional scheduler for the debounce (default:
    /// <see cref="DefaultScheduler.Instance"/> — required for real time
    /// delays without blocking the calling thread. Pass <see cref="ImmediateScheduler.Instance"/>
    /// or a <c>TestScheduler</c> in tests that need synchronous / virtual-time
    /// behaviour).</param>
    /// <param name="sourceChanged">Optional payload-free invalidation signal.
    /// Each value immediately re-reads <paramref name="items"/> with the current
    /// term. Completion or failure stops automatic source refresh without
    /// terminating <see cref="Filtered"/>.</param>
    public SearchableState(
        Func<IEnumerable<TItem>> items,
        Func<TItem, string, bool> predicate,
        TimeSpan? debounce = null,
        IScheduler? scheduler = null,
        IObservable<Unit>? sourceChanged = null)
    {
        _itemsSource = items;
        _predicate = predicate;
        var actualDebounce = debounce ?? TimeSpan.FromSeconds(1);
        var actualScheduler = scheduler ?? DefaultScheduler.Instance;

        _filteredSubject = new BehaviorSubject<IReadOnlyList<TItem>>(ApplyFilter(""));
        _filtered = new IsolatedObservable<IReadOnlyList<TItem>>(_filteredSubject.CompletesAfterDispose(), captureCompletionFailures: true);

        // Skip the seeded "" so construction starts no debounce (ADR-0198).
        var termChanges = _termSubject.Skip(1);
        var debouncedTerm = actualDebounce > TimeSpan.Zero
            ? termChanges.Throttle(actualDebounce, actualScheduler)
            : termChanges;

        var forceFilter = _forceSearchSubject.Select(_ => _termSubject.Value);
        var sourceFilter = sourceChanged is null
            ? Observable.Empty<string>()
            : sourceChanged
                .Select(_ => _termSubject.Value)
                .Catch<string, Exception>(_ => Observable.Empty<string>());
        var recomputeStream = debouncedTerm.Merge(forceFilter).Merge(sourceFilter);

        // A recompute runs untracked and holds the drain until Filtered has
        // delivered (R5.8, R15.2). It can come from the debounce or the source
        // signal, so a failure of the drain does not reach them.
        _subscription = recomputeStream.Subscribe(term => ReactiveGraph.LibraryOperation(
            null, LibraryOperationKind.Publication, (Self: this, Term: term),
            static s => s.Self.Recompute(s.Term), streamFed: true));

        // Close the initial snapshot/attach gap. No caller can observe the
        // constructor-only first value, while a signal arriving after the
        // subscription is installed is handled by the merged stream. A failure
        // here detaches from the signal before it reaches the caller, because
        // the caller never receives the helper to dispose (ADR-0232).
        if (sourceChanged is not null)
        {
            try
            {
                _filteredSubject.OnNext(ApplyFilter(_termSubject.Value));
            }
            catch
            {
                // Not Dispose(), which is refused inside an evaluation frame (R5.7).
                try { DisposeCore(); } catch { /* keep the original failure (ADR-0224 rule 3) */ }
                throw;
            }
        }
    }

    private void Recompute(string term)
    {
        // The debounce runs on DefaultScheduler; Dispose() can dispose
        // _filteredSubject while a recompute is between ApplyFilter and
        // OnNext (subscription disposal does not wait for an in-flight
        // callback on another thread). Post-dispose Subject.OnNext throws
        // ObjectDisposedException, so drop that fault — a disposed searchable
        // has no observers to notify (mirrors AsyncRelayCommand.EmitError).
        // A failing predicate or item supplier stops this recompute only:
        // Filtered keeps its last snapshot and the failure is discarded, so
        // it never reaches the term setter, Search() or the debounce timer
        // (spec/03 §3.6 and spec/06 §8.2, ADR-0191).
        List<TItem> snapshot;
        try
        {
            snapshot = ApplyFilter(term);
        }
        catch
        {
            return;
        }

        try
        {
            _filteredSubject.OnNext(snapshot);
        }
        catch (ObjectDisposedException)
        {
        }
    }

    // SearchTerm is a native node of registered reactive state (R15.1).
    // Filtered is a stream, not a node.

    private void TrackTerm()
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, nameof(SearchTerm));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not nameof(SearchTerm)) return false;
        TrackTerm();
        return true;
    }

    /// <inheritdoc/>
    public string SearchTerm
    {
        get
        {
            TrackTerm();
            return _disposed ? string.Empty : _termSubject.Value;
        }
        // R5.7, R15.2: one library operation, with the recompute that it causes.
        set => ReactiveGraph.LibraryOperation("SearchTerm assignment", LibraryOperationKind.Publication,
            (Self: this, Value: value), static s => s.Self.SetTerm(s.Value));
    }

    private void SetTerm(string value)
    {
        if (_disposed) return;
        // Spec wording is "emission on a new value" — guard against no-op
        // re-sets so debounce + recompute don't fire when nothing changed.
        if (string.Equals(_termSubject.Value, value, StringComparison.Ordinal)) return;
        // Committed here, because the subject stores the term and delivers it in one call.
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, nameof(SearchTerm));
        _termSubject.OnNext(value);
    }

    /// <summary>Observable of the current filtered snapshot. A subscriber that
    /// throws stays attached, and its failure is discarded (spec/03 §3.6,
    /// ADR-0191).</summary>
    public IObservable<IReadOnlyList<TItem>> Filtered => _filtered;

    /// <inheritdoc/>
    public bool CanSearch() => _itemsSource().Any();

    /// <inheritdoc/>
    public void Search()
        => ReactiveGraph.LibraryOperation("Search()", LibraryOperationKind.Publication, this, static self =>
        {
            if (!self._disposed) self._forceSearchSubject.OnNext(Unit.Default);
        });

    private List<TItem> ApplyFilter(string term)
    {
        var list = new List<TItem>();
        foreach (var item in _itemsSource())
            if (_predicate(item, term))
                list.Add(item);
        return list;
    }

    /// <summary>Completes <see cref="Filtered"/> and tears down internal subscriptions.</summary>
    public void Dispose()
        => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
            static self => self.DisposeCore());

    private void DisposeCore()
    {
        if (_disposed) return;
        _disposed = true;
        if (ReactiveGraph.NativeTracking)
        {
            // The term reads empty from here.
            if (!string.IsNullOrEmpty(_termSubject.Value)) NativeNodes.Commit(this, nameof(SearchTerm));
            NativeNodes.Drop(this);
        }
        // Best-effort teardown: a throwing completion observer must not skip the
        // remaining subjects. Run every step, then rethrow the first failure.
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, _subscription.Dispose);
        FirstFailure.Capture(ref firstError, _termSubject.OnCompleted);
        FirstFailure.Capture(ref firstError, _termSubject.Dispose);
        FirstFailure.Capture(ref firstError, _filteredSubject.OnCompleted);
        firstError ??= _filtered.TakeCompletionFailure();
        FirstFailure.Capture(ref firstError, _filteredSubject.Dispose);
        FirstFailure.Capture(ref firstError, _forceSearchSubject.OnCompleted);
        FirstFailure.Capture(ref firstError, _forceSearchSubject.Dispose);
        firstError?.Throw();
    }
}
