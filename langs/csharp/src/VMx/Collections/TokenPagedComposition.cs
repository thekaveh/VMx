using System.Collections.Specialized;
using System.ComponentModel;
using System.Reactive;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Commands;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Reactive;

namespace VMx.Collections;

/// <summary>A single page returned by <see cref="TokenPagedComposition{TVM,TToken}"/>.</summary>
public sealed record TokenPage<TVM, TToken>(IReadOnlyList<TVM> Items, TToken? NextToken);

/// <summary>
/// Accumulates pages fetched by an opaque forward-only token.
/// The caller owns the items: the composition never disposes an item (spec 21 §6.2, ADR-0273).
/// </summary>
/// <typeparam name="TVM">Item type.</typeparam>
/// <typeparam name="TToken">
/// Opaque cursor type. <c>null</c> is the initial and terminal token, so the type
/// must be able to hold <c>null</c>: a reference type such as <see cref="string"/>,
/// or <see cref="Nullable{T}"/> for value cursors (for example <c>int?</c>, where
/// <c>0</c> is a valid cursor). A non-nullable value type such as <c>int</c> cannot
/// represent "no next page" and is rejected at construction.
/// </typeparam>
public sealed class TokenPagedComposition<TVM, TToken> :
    INotifyCollectionChanged,
    INotifyPropertyChanged,
    IDisposable,
    INativeNodeSource
{
    // The announced properties, in order. Each is a native node of registered
    // reactive state (R15.1).
    private static readonly string[] s_properties = [nameof(Items), nameof(CurrentToken), nameof(HasMore)];

    private readonly Func<TToken?, Task<TokenPage<TVM, TToken>>> _fetchNext;
    private readonly bool _autoConstructOnAdd;
    private readonly Func<IReadOnlyList<TVM>, IReadOnlyList<TVM>, bool> _pagesEqual;
    private readonly Action<TVM>? _cleanupItem;
    private readonly object _gate = new();
    private readonly List<TVM> _items = [];
    // Shared re-signal for BOTH commands: a change driven by one command (e.g.
    // RefreshCommand flipping HasMore) must re-raise the other's CanExecuteChanged,
    // matching Python/TypeScript/Swift (a bound "Load More" re-enables immediately).
    private readonly ISubject<Unit> _commandChanged = Subject.Synchronize(new Subject<Unit>());
    private TToken? _currentToken;
    private bool _loadedOnce;
    private long _operationGeneration;
    private bool _disposed;

    /// <summary>
    /// Creates a token-paged composition. The optional <paramref name="cleanupItem"/> callback
    /// (ADR-0301) runs once for each item that the composition displaces, does not commit, or
    /// holds at <see cref="Dispose"/>. It runs outside the composition's lock, after the
    /// notifications of the releasing operation. A failing callback is isolated and skips no
    /// later item.
    /// </summary>
    /// <exception cref="NotSupportedException">
    /// <typeparamref name="TToken"/> is a non-nullable value type, which cannot
    /// represent the absent initial and terminal token.
    /// </exception>
    public TokenPagedComposition(
        Func<TToken?, Task<TokenPage<TVM, TToken>>> fetchNext,
        bool autoConstructOnAdd = false,
        Func<IReadOnlyList<TVM>, IReadOnlyList<TVM>, bool>? pagesEqual = null,
        Action<TVM>? cleanupItem = null)
    {
        if (typeof(TToken).IsValueType && Nullable.GetUnderlyingType(typeof(TToken)) is null)
        {
            throw new NotSupportedException(
                $"TokenPagedComposition cannot use the non-nullable value type {typeof(TToken).Name} as its " +
                $"token: null marks the first and last page. Use {typeof(TToken).Name}? instead, so a default " +
                "value stays a valid cursor and null means no next page.");
        }
        _fetchNext = fetchNext ?? throw new ArgumentNullException(nameof(fetchNext));
        _autoConstructOnAdd = autoConstructOnAdd;
        _pagesEqual = pagesEqual ?? DefaultPagesEqual;
        _cleanupItem = cleanupItem;
        LoadMoreCommand = AsyncRelayCommand.Builder()
            .UntrackedPredicate()
            .Predicate(CanLoadMore)
            .Task(_ => LoadMoreAsync())
            .Triggers(_commandChanged)
            .Build();
        RefreshCommand = AsyncRelayCommand.Builder()
            .UntrackedPredicate()
            .Predicate(IsLive)
            .Task(_ => RefreshAsync())
            .Triggers(_commandChanged)
            .Build();
    }

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && IsLive()) NativeNodes.Track(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (Array.IndexOf(s_properties, name) < 0) return false;
        TrackNative(name);
        return true;
    }

    /// <summary>Accumulated items loaded so far.</summary>
    public IReadOnlyList<TVM> Items
    {
        get
        {
            TrackNative(nameof(Items));
            lock (_gate)
            {
                return _items.ToArray();
            }
        }
    }

    /// <summary>The token to pass to the next load, or null after the terminal page.</summary>
    public TToken? CurrentToken
    {
        get
        {
            TrackNative(nameof(CurrentToken));
            lock (_gate)
            {
                return _currentToken;
            }
        }
    }

    /// <summary>True before the first fetch or while the current token is non-null.</summary>
    public bool HasMore
    {
        get
        {
            TrackNative(nameof(HasMore));
            lock (_gate)
            {
                return HasMoreLocked();
            }
        }
    }

    /// <summary>Loads the next page and appends it to <see cref="Items"/>.</summary>
    public AsyncRelayCommand LoadMoreCommand { get; }

    /// <summary>Refetches the first page, then replaces the accumulator or keeps it with a matching continuation (spec 21 §6.2).</summary>
    public AsyncRelayCommand RefreshCommand { get; }

    /// <summary>
    /// Replaces <see cref="Items"/> with a copy of <paramref name="items"/> and
    /// <see cref="CurrentToken"/> with <paramref name="nextToken"/>. It fetches nothing. The
    /// composition then counts as loaded, so <see cref="HasMore"/> tells whether
    /// <paramref name="nextToken"/> is a token. A load or refresh in flight is superseded: its
    /// page is not committed. The items are not auto-constructed. With a <c>cleanupItem</c>
    /// callback, the composition owns each given item as it owns a fetched one, so do not pass
    /// an item that it still holds. After <see cref="Dispose"/> nothing changes and the given
    /// items are only released (spec 21 §6.2, ADR-0454).
    /// </summary>
    public void Restore(IEnumerable<TVM> items, TToken? nextToken)
    {
        ThrowHelper.ThrowIfNull(items, nameof(items));
        // The copy comes first and outside the lock, so an enumerable that throws changes
        // nothing and runs under no lock.
        ReactiveGraph.LibraryOperation("Restore()", LibraryOperationKind.Publication,
            (Self: this, Items: items, NextToken: nextToken),
            static s => s.Self.Replace(s.Items.ToArray(), s.NextToken, loaded: true));
    }

    /// <summary>
    /// Returns to the never-loaded state: no items, no token, and <see cref="HasMore"/> is
    /// true. It fetches nothing, and it supersedes a load or refresh in flight as
    /// <see cref="Restore"/> does. After <see cref="Dispose"/> it does nothing (spec 21 §6.2,
    /// ADR-0454).
    /// </summary>
    public void Reset()
        => ReactiveGraph.LibraryOperation("Reset()", LibraryOperationKind.Publication, this,
            static self => self.Replace([], default, loaded: false));

    /// <inheritdoc/>
    public event NotifyCollectionChangedEventHandler? CollectionChanged;

    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged;

    private async Task LoadMoreAsync()
    {
        TToken? token;
        long generation;
        lock (_gate)
        {
            // A refresh or another load can commit a terminal token after this
            // command was admitted. Such a load is not an operation start: it
            // fetches nothing and supersedes nothing (spec 21 §6.2, ADR-0169).
            if (_disposed || !HasMoreLocked()) return;
            generation = ++_operationGeneration;
            token = _currentToken;
        }
        var page = await _fetchNext(token).ConfigureAwait(false);
        var additions = page.Items.ToArray();
        if (!IsCurrent(generation))
        {
            CleanupItems(additions);
            return;
        }
        try
        {
            ConstructIfNeeded(additions, generation);
        }
        catch
        {
            // The auto-construct rolled back, so the page was never committed (ADR-0301).
            CleanupItems(additions);
            throw;
        }
        bool committed;
        lock (_gate)
        {
            committed = !_disposed && generation == _operationGeneration;
            if (committed)
            {
                _items.AddRange(additions);
                _currentToken = page.NextToken;
                _loadedOnce = true;
            }
        }
        if (!committed)
        {
            CleanupItems(additions);
            return;
        }
        // A page with no items mutates nothing, so it publishes no Reset; the
        // property notifications and the command signal still follow (spec/21 §6.2, ADR-0287).
        Publish(reset: additions.Length > 0);
    }

    private async Task RefreshAsync()
    {
        long generation;
        lock (_gate)
        {
            if (_disposed) return;
            generation = ++_operationGeneration;
        }
        var page = await _fetchNext(default).ConfigureAwait(false);
        var fresh = page.Items.ToArray();
        TVM[] head = [];
        int retainedCount = 0;
        var current = false;
        lock (_gate)
        {
            if (!_disposed && generation == _operationGeneration)
            {
                current = true;
                head = _items.Take(fresh.Length).ToArray();
                retainedCount = _items.Count;
            }
        }
        if (!current)
        {
            CleanupItems(fresh);
            return;
        }

        // Items and CurrentToken must describe one loaded prefix (spec 21 §6.2,
        // ADR-0136). A matching page as long as the accumulator refreshes its
        // continuation; a shorter matching non-terminal page keeps the prior one,
        // because its token addresses items the accumulator already holds.
        bool retain;
        bool sameLength;
        try
        {
            var headMatches = _pagesEqual(fresh, head) && head.Length == fresh.Length;
            sameLength = fresh.Length == retainedCount;
            retain = headMatches && (sameLength || (fresh.Length > 0 && page.NextToken is not null));
            if (!retain)
                ConstructIfNeeded(fresh, generation);
        }
        catch
        {
            // The page was not committed: an equality hook or a rolled-back construct failed (ADR-0301).
            CleanupItems(fresh);
            throw;
        }

        TVM[] displaced = [];
        bool committed;
        lock (_gate)
        {
            committed = !_disposed && generation == _operationGeneration;
            if (committed)
            {
                if (!retain)
                {
                    displaced = _items.ToArray();
                    _items.Clear();
                    _items.AddRange(fresh);
                }
                if (!retain || sameLength)
                    _currentToken = page.NextToken;
                _loadedOnce = true;
            }
        }
        if (!committed)
        {
            CleanupItems(fresh);
            return;
        }

        // The released units leave only after the notifications that drop them (ADR-0301).
        if (retain)
        {
            try
            {
                Publish(reset: false);
            }
            finally
            {
                CleanupItems(fresh);
            }
        }
        else
        {
            try
            {
                Publish(reset: true);
            }
            finally
            {
                CleanupItems(displaced);
            }
        }
    }

    // The commit of Restore and Reset. The operation start and the state change are one step
    // under the lock, so no other operation comes between them.
    private void Replace(TVM[] items, TToken? nextToken, bool loaded)
    {
        // Released at the end: the displaced accumulator, or the given items when the
        // composition is disposed and holds none of them (ADR-0454).
        TVM[] released;
        bool committed;
        lock (_gate)
        {
            committed = !_disposed;
            released = committed ? _items.ToArray() : items;
            if (committed)
            {
                ++_operationGeneration;
                _items.Clear();
                _items.AddRange(items);
                _currentToken = nextToken;
                _loadedOnce = loaded;
            }
        }
        try
        {
            // An accumulator that was empty and stays empty is not mutated (ADR-0287).
            if (committed) Publish(reset: released.Length > 0 || items.Length > 0);
        }
        finally
        {
            CleanupItems(released);
        }
    }

    private void ConstructIfNeeded(IReadOnlyList<TVM> items, long generation)
    {
        if (!_autoConstructOnAdd) return;
        var constructed = new List<(ComponentVMBase Item, ConstructionStatus OriginalStatus)>();
        try
        {
            foreach (var item in items)
            {
                // A hook (PagesEqual or an item's construct) may dispose this
                // composition or start a newer operation; stale work stops before
                // it constructs anything else (spec/21 §6).
                lock (_gate)
                {
                    if (_disposed || generation != _operationGeneration) return;
                }
                if (item is ComponentVMBase vm && !vm.IsConstructed)
                {
                    var originalStatus = vm.Status;
                    vm.Construct();
                    constructed.Add((vm, originalStatus));
                }
            }
        }
        catch (Exception originalError)
        {
            // Destruct what this operation constructed, last first, back to
            // Destructed (spec/21 §6.2, ADR-0261). A failed compensation is the
            // rollback failure, which keeps the original failure (ADR-0123).
            var rollbackFailures = new List<Exception>();
            for (var index = constructed.Count - 1; index >= 0; index--)
                ContainerMembership.Compensate(
                    constructed[index].Item, constructed[index].OriginalStatus, rollbackFailures);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Auto-construct failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
    }

    // Publishes a committed operation as one library operation (R15.2): the native
    // nodes commit outside the lock and before the first delivery. A load
    // reports through its command's task, so a failure of an observer of a
    // dependent does not fail it.
    private void Publish(bool reset)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Publication, (Self: this, Reset: reset),
            static s =>
            {
                if (ReactiveGraph.NativeTracking) NativeNodes.Commit(s.Self, s_properties);
                if (s.Reset) s.Self.NotifyResetIfLive();
                else s.Self.NotifyPropertiesIfLive()?.Throw();
            }, streamFed: true);

    // Each step runs every handler it reaches, even when one throws, so a failing
    // subscriber skips no later step (spec/21 §6.2, ADR-0239, ADR-0220 rule 1). The
    // first failure is rethrown after the last step (ADR-0191 rule 5).
    private void NotifyResetIfLive()
    {
        if (!IsLive()) return;
        ExceptionDispatchInfo? firstFailure = FanOut.Raise(
            CollectionChanged,
            handler => handler(this, new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset)));
        ExceptionDispatchInfo? propertyFailure = NotifyPropertiesIfLive();
        (firstFailure ?? propertyFailure)?.Throw();
    }

    // Returns the first failure instead of rethrowing it, so that the caller can run
    // its own later step before it rethrows.
    private ExceptionDispatchInfo? NotifyPropertiesIfLive()
    {
        ExceptionDispatchInfo? firstFailure = null;
        foreach (var name in s_properties)
        {
            if (!IsLive()) return firstFailure;
            ExceptionDispatchInfo? failure = FanOut.Raise(
                PropertyChanged,
                handler => handler(this, new PropertyChangedEventArgs(name)));
            firstFailure ??= failure;
        }
        if (!IsLive()) return firstFailure;
        // Re-signal both commands' CanExecuteChanged (parity with Python/TS/Swift).
        ExceptionDispatchInfo? resignalFailure = null;
        FirstFailure.Capture(ref resignalFailure, () => _commandChanged.OnNext(Unit.Default));
        return firstFailure ?? resignalFailure;
    }

    private bool CanLoadMore()
    {
        lock (_gate)
        {
            return !_disposed && HasMoreLocked();
        }
    }

    // Caller holds _gate.
    private bool HasMoreLocked() => !_loadedOnce || _currentToken is not null;

    private bool IsLive()
    {
        lock (_gate)
        {
            return !_disposed;
        }
    }

    // An operation may commit only while it is the latest one and the composition is live.
    private bool IsCurrent(long generation)
    {
        lock (_gate)
        {
            return !_disposed && generation == _operationGeneration;
        }
    }

    // Best-effort like spec 23 §9 cleanup: a failing callback skips no later item and no
    // later step. Callers invoke this outside _gate, so the callback never runs under it.
    private void CleanupItems(IEnumerable<TVM> items)
    {
        if (_cleanupItem is null) return;
        foreach (var item in items)
        {
            try { _cleanupItem(item); }
            catch { /* best-effort ownership cleanup, matching AsyncResourceVM.Cleanup */ }
        }
    }

    private static bool DefaultPagesEqual(IReadOnlyList<TVM> left, IReadOnlyList<TVM> right) =>
        left.SequenceEqual(right, EqualityComparer<TVM>.Default);

    /// <inheritdoc/>
    public void Dispose()
        => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
            static self => self.DisposeCore());

    private void DisposeCore()
    {
        TVM[] held;
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            held = _items.ToArray();
        }
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        try
        {
            // Best-effort teardown: a throwing command dispose must not skip the
            // remaining command and the command-changed completion, leaking the
            // second command's trigger subscriptions and the subject. Capture the
            // first failure, run every step, then rethrow (mirrors FormVM.TearDown).
            ExceptionDispatchInfo? firstError = null;
            FirstFailure.Capture(ref firstError, LoadMoreCommand.Dispose);
            FirstFailure.Capture(ref firstError, RefreshCommand.Dispose);
            FirstFailure.Capture(ref firstError, _commandChanged.OnCompleted);
            firstError?.Throw();
        }
        finally
        {
            // The items held at disposal are released once, here (ADR-0301).
            CleanupItems(held);
        }
    }
}
