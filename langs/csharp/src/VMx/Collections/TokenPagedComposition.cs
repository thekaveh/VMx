using System.Collections.Specialized;
using System.ComponentModel;
using System.Reactive;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Commands;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;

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
    IDisposable
{
    private readonly Func<TToken?, Task<TokenPage<TVM, TToken>>> _fetchNext;
    private readonly bool _autoConstructOnAdd;
    private readonly Func<IReadOnlyList<TVM>, IReadOnlyList<TVM>, bool> _pagesEqual;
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
    /// Creates a token-paged composition.
    /// </summary>
    /// <exception cref="NotSupportedException">
    /// <typeparamref name="TToken"/> is a non-nullable value type, which cannot
    /// represent the absent initial and terminal token.
    /// </exception>
    public TokenPagedComposition(
        Func<TToken?, Task<TokenPage<TVM, TToken>>> fetchNext,
        bool autoConstructOnAdd = false,
        Func<IReadOnlyList<TVM>, IReadOnlyList<TVM>, bool>? pagesEqual = null)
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
        LoadMoreCommand = AsyncRelayCommand.Builder()
            .Predicate(CanLoadMore)
            .Task(_ => LoadMoreAsync())
            .Triggers(_commandChanged)
            .Build();
        RefreshCommand = AsyncRelayCommand.Builder()
            .Predicate(IsLive)
            .Task(_ => RefreshAsync())
            .Triggers(_commandChanged)
            .Build();
    }

    /// <summary>Accumulated items loaded so far.</summary>
    public IReadOnlyList<TVM> Items
    {
        get
        {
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
        lock (_gate)
        {
            if (_disposed || generation != _operationGeneration) return;
        }
        ConstructIfNeeded(additions, generation);
        lock (_gate)
        {
            if (_disposed || generation != _operationGeneration) return;
            _items.AddRange(additions);
            _currentToken = page.NextToken;
            _loadedOnce = true;
        }
        // A page with no items mutates nothing, so it publishes no Reset; the
        // property notifications and the command signal still follow (spec/21 §6.2, ADR-0287).
        if (additions.Length == 0)
            NotifyPropertiesIfLive()?.Throw();
        else
            NotifyResetIfLive();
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
        TVM[] head;
        int retainedCount;
        lock (_gate)
        {
            if (_disposed || generation != _operationGeneration) return;
            head = _items.Take(fresh.Length).ToArray();
            retainedCount = _items.Count;
        }

        // Items and CurrentToken must describe one loaded prefix (spec 21 §6.2,
        // ADR-0136). A matching page as long as the accumulator refreshes its
        // continuation; a shorter matching non-terminal page keeps the prior one,
        // because its token addresses items the accumulator already holds.
        var headMatches = _pagesEqual(fresh, head) && head.Length == fresh.Length;
        var sameLength = fresh.Length == retainedCount;
        var retain = headMatches && (sameLength || (fresh.Length > 0 && page.NextToken is not null));
        if (!retain)
            ConstructIfNeeded(fresh, generation);

        lock (_gate)
        {
            if (_disposed || generation != _operationGeneration) return;
            if (!retain)
            {
                _items.Clear();
                _items.AddRange(fresh);
            }
            if (!retain || sameLength)
                _currentToken = page.NextToken;
            _loadedOnce = true;
        }

        if (retain)
            NotifyPropertiesIfLive()?.Throw();
        else
            NotifyResetIfLive();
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
        foreach (var name in new[] { nameof(Items), nameof(CurrentToken), nameof(HasMore) })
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

    private static bool DefaultPagesEqual(IReadOnlyList<TVM> left, IReadOnlyList<TVM> right) =>
        left.SequenceEqual(right, EqualityComparer<TVM>.Default);

    /// <inheritdoc/>
    public void Dispose()
    {
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
        }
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
}
