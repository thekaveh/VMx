using System.Runtime.ExceptionServices;
using VMx.Commands;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Services;

namespace VMx.State;

/// <summary>The discriminant for <see cref="AsyncResourceState{T}"/>.</summary>
public enum AsyncResourceStatus
{
    /// <summary>No load has produced a current value or error.</summary>
    Idle,
    /// <summary>A loader is currently in flight.</summary>
    Loading,
    /// <summary>The current loader completed with an accepted value.</summary>
    Ready,
    /// <summary>The current loader completed with a captured failure.</summary>
    Error,
}

/// <summary>Controls whether a previously accepted value remains visible during reload.</summary>
public enum AsyncResourceRetention
{
    /// <summary>Relinquish an accepted value when reload begins.</summary>
    DiscardPrevious,
    /// <summary>Keep an accepted value visible while reload runs or fails.</summary>
    RetainPrevious,
}

/// <summary>Immutable, validated snapshot of one asynchronous resource.</summary>
public sealed class AsyncResourceState<T>
{
    private AsyncResourceState(
        AsyncResourceStatus status,
        bool hasValue,
        T? value,
        Exception? error)
    {
        Status = status;
        HasValue = hasValue;
        Value = value;
        Error = error;
    }

    /// <summary>Gets the state discriminant.</summary>
    public AsyncResourceStatus Status { get; }
    /// <summary>Gets whether this snapshot carries an accepted value.</summary>
    public bool HasValue { get; }
    /// <summary>Gets the accepted value when <see cref="HasValue"/> is true.</summary>
    public T? Value { get; }
    /// <summary>Gets the current loader failure in <see cref="AsyncResourceStatus.Error"/>.</summary>
    public Exception? Error { get; }

    /// <summary>Returns <see cref="Value"/> when <see cref="HasValue"/> is true; otherwise <paramref name="fallback"/>.</summary>
    public T ValueOr(T fallback) => HasValue ? Value! : fallback;

    internal static AsyncResourceState<T> Idle() =>
        new(AsyncResourceStatus.Idle, false, default, null);

    internal static AsyncResourceState<T> Loading() =>
        new(AsyncResourceStatus.Loading, false, default, null);

    internal static AsyncResourceState<T> Loading(T value) =>
        new(AsyncResourceStatus.Loading, true, value, null);

    internal static AsyncResourceState<T> Ready(T value) =>
        new(AsyncResourceStatus.Ready, true, value, null);

    internal static AsyncResourceState<T> Failed(Exception error) =>
        new(AsyncResourceStatus.Error, false, default, error);

    internal static AsyncResourceState<T> Failed(T value, Exception error) =>
        new(AsyncResourceStatus.Error, true, value, error);
}

/// <summary>
/// Component viewmodel for one cancellable asynchronously acquired presentation value.
/// See spec/23-async-resource-vm.md and ADR-0100.
/// </summary>
public sealed class AsyncResourceVM<T> : ComponentVMBase
{
    private readonly object _resourceGate = new();
    private readonly Func<CancellationToken, Task<T>> _loader;
    private readonly AsyncResourceRetention _retention;
    private readonly Action<T>? _cleanupValue;
    private AsyncResourceState<T> _state = AsyncResourceState<T>.Idle();
    private AsyncResourceState<T> _stableState = AsyncResourceState<T>.Idle();
    private ResourceOperation? _operation;
    private long _operationIdentity;
    private bool _resourceDisposed;

    /// <summary>Creates an async resource VM with explicit services and loader.</summary>
    public AsyncResourceVM(
        string name,
        Func<CancellationToken, Task<T>> loader,
        IMessageHub hub,
        IDispatcher dispatcher,
        string hint = "",
        AsyncResourceRetention retention = AsyncResourceRetention.DiscardPrevious,
        Action<T>? cleanupValue = null)
        : base(name, hint, hub, dispatcher, null, null)
    {
        _loader = loader ?? throw new ArgumentNullException(nameof(loader));
        _retention = retention;
        _cleanupValue = cleanupValue;

        LoadCommand = AsyncRelayCommand.Builder()
            .Task(LoadAsync)
            .Predicate(CanLoad)
            .Build();
        ReloadCommand = AsyncRelayCommand.Builder()
            .Task(ReloadAsync)
            .Predicate(CanReload)
            .Build();
        CancelCommand = RelayCommand.Builder()
            .Task(Cancel)
            .Predicate(CanCancel)
            .Build();
    }

    /// <summary>
    /// Creates an async resource VM that starts in <c>Ready</c> with <paramref name="initialValue"/>
    /// as its accepted value (spec/23 §3, ARES-018, ARES-019). Construction calls no loader and
    /// publishes nothing. The seed is an ordinary accepted value: retention and cleanup treat it
    /// as they treat a loaded value, and the first new value comes from a reload.
    /// </summary>
    public AsyncResourceVM(
        string name,
        T initialValue,
        Func<CancellationToken, Task<T>> loader,
        IMessageHub hub,
        IDispatcher dispatcher,
        string hint = "",
        AsyncResourceRetention retention = AsyncResourceRetention.DiscardPrevious,
        Action<T>? cleanupValue = null)
        : this(name, loader, hub, dispatcher, hint, retention, cleanupValue)
    {
        _state = _stableState = AsyncResourceState<T>.Ready(initialValue);
    }

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Component;

    /// <summary>Gets the current immutable presentation snapshot.</summary>
    public AsyncResourceState<T> State
    {
        get
        {
            lock (_resourceGate) return _state;
        }
    }

    /// <summary>Gets the initial-load command.</summary>
    public AsyncRelayCommand LoadCommand { get; }
    /// <summary>Gets the retry/refresh command.</summary>
    public AsyncRelayCommand ReloadCommand { get; }
    /// <summary>Gets the active-operation cancellation command.</summary>
    public RelayCommand CancelCommand { get; }

    /// <summary>Starts the initial load when state is idle.</summary>
    public Task LoadAsync(CancellationToken cancellationToken = default) =>
        StartAsync(StartIntent.Load, cancellationToken);

    /// <summary>Starts or supersedes a reload when state is non-idle.</summary>
    public Task ReloadAsync(CancellationToken cancellationToken = default) =>
        StartAsync(StartIntent.Reload, cancellationToken);

    /// <summary>
    /// Loads from <c>Idle</c> and reloads from <c>Loading</c>, <c>Ready</c> or <c>Error</c>,
    /// superseding a current operation (spec/23 §4, ARES-014). Decided and admitted in one
    /// step under the resource gate. A disposed resource is a silent no-op.
    /// </summary>
    public Task RefreshAsync(CancellationToken cancellationToken = default) =>
        StartAsync(StartIntent.Refresh, cancellationToken);

    /// <summary>
    /// Loads from <c>Idle</c> and retries from <c>Error</c>. In <c>Loading</c> or <c>Ready</c>
    /// it starts nothing and completes at once without waiting for the current operation
    /// (spec/23 §4, ARES-015). A disposed resource is a silent no-op.
    /// </summary>
    public Task EnsureLoadedAsync(CancellationToken cancellationToken = default) =>
        StartAsync(StartIntent.EnsureLoaded, cancellationToken);

    /// <summary>Cancels the current operation and restores its stable baseline.</summary>
    public void Cancel()
    {
        ResourceOperation? operation;
        lock (_resourceGate)
        {
            if (!CanCancelUnsafe() || _operation is null) return;
            operation = _operation;
        }

        try { operation.Cancel(); }
        catch { /* Cancellation remains nonthrowing. */ }
        try { LoadCommand.Cancel(); }
        catch { /* Attempt every cancellation path. */ }
        try { ReloadCommand.Cancel(); }
        catch { /* Attempt every cancellation path. */ }
    }

    /// <summary>
    /// Returns a loaded, failed or loading resource to <c>Idle</c>, releases its accepted or
    /// retained value once, and makes in-flight work stale (spec/23 §4, ARES-016, ARES-017).
    /// It never calls the loader and has no command. From <c>Idle</c> or after disposal it is a
    /// silent no-op. Like <see cref="Cancel"/>, it does not throw. If the cleanup callback
    /// starts an operation or disposes the resource, the reset publishes nothing further
    /// (ADR-0410, ARES-021).
    /// </summary>
    public void Reset()
    {
        ResourceOperation? operation;
        bool hasAccepted;
        T? accepted;
        long identity;
        lock (_resourceGate)
        {
            if (_resourceDisposed || Status == ConstructionStatus.Disposed) return;
            if (_state.Status == AsyncResourceStatus.Idle) return;
            unchecked { _operationIdentity++; }
            identity = _operationIdentity;
            operation = _operation;
            _operation = null;
            hasAccepted = TryGetValue(_stableState, out accepted);
            _stableState = AsyncResourceState<T>.Idle();
            _state = _stableState;
        }

        try { operation?.Cancel(); }
        catch { /* Reset remains nonthrowing. */ }
        try { LoadCommand.Cancel(); }
        catch { /* Attempt every cancellation path. */ }
        try { ReloadCommand.Cancel(); }
        catch { /* Attempt every cancellation path. */ }
        if (hasAccepted) Cleanup(accepted!);
        // The cleanup callback may have started an operation or disposed the resource;
        // that change publishes on its own, so the reset adds nothing (ADR-0410).
        bool publish;
        lock (_resourceGate)
            publish = !_resourceDisposed && _operationIdentity == identity;
        if (!publish) return;
        try { NotifyStateChanged(); }
        catch { /* Reset remains nonthrowing. */ }
    }

    /// <inheritdoc/>
    protected override void OnDispose()
    {
        ResourceOperation? operation;
        bool hasAccepted;
        T? accepted;
        lock (_resourceGate)
        {
            if (_resourceDisposed) return;
            _resourceDisposed = true;
            unchecked { _operationIdentity++; }
            operation = _operation;
            _operation = null;
            hasAccepted = TryGetValue(_stableState, out accepted);
            _stableState = AsyncResourceState<T>.Idle();
        }

        ExceptionDispatchInfo? firstError = null;
        if (operation is not null)
            FirstFailure.Capture(ref firstError, operation.Cancel);
        FirstFailure.Capture(ref firstError, LoadCommand.Cancel);
        FirstFailure.Capture(ref firstError, ReloadCommand.Cancel);
        FirstFailure.Capture(ref firstError, LoadCommand.Dispose);
        FirstFailure.Capture(ref firstError, ReloadCommand.Dispose);
        FirstFailure.Capture(ref firstError, CancelCommand.Dispose);
        if (hasAccepted)
            FirstFailure.Capture(ref firstError, () => Cleanup(accepted!));
        firstError?.Throw();
    }

    private bool CanLoad()
    {
        lock (_resourceGate)
            return !_resourceDisposed && _state.Status == AsyncResourceStatus.Idle;
    }

    private bool CanReload()
    {
        lock (_resourceGate)
            return !_resourceDisposed && _state.Status != AsyncResourceStatus.Idle;
    }

    private bool CanCancel()
    {
        lock (_resourceGate) return CanCancelUnsafe();
    }

    private bool CanCancelUnsafe() =>
        !_resourceDisposed && _state.Status == AsyncResourceStatus.Loading;

    private async Task StartAsync(StartIntent intent, CancellationToken externalToken)
    {
        ResourceOperation operation;
        ResourceOperation? previousOperation;
        bool cleanupDiscarded;
        T? discarded;

        lock (_resourceGate)
        {
            // The base publishes Disposed before OnDispose sets
            // _resourceDisposed; an observer of that publication must not start
            // a load either (spec/23 §4, ARES-011).
            if (_resourceDisposed || Status == ConstructionStatus.Disposed) return;
            if (externalToken.IsCancellationRequested) return;
            if (intent == StartIntent.Load && _state.Status != AsyncResourceStatus.Idle) return;
            if (intent == StartIntent.Reload && _state.Status == AsyncResourceStatus.Idle) return;
            // Refresh loads from Idle and reloads otherwise, so it is always admitted here.
            if (intent == StartIntent.EnsureLoaded &&
                (_state.Status == AsyncResourceStatus.Loading || _state.Status == AsyncResourceStatus.Ready))
                return;

            previousOperation = _operation;
            unchecked { _operationIdentity++; }

            cleanupDiscarded = false;
            discarded = default;
            if (_retention == AsyncResourceRetention.DiscardPrevious &&
                TryGetValue(_stableState, out discarded))
            {
                cleanupDiscarded = true;
                _stableState = AsyncResourceState<T>.Idle();
            }

            var baseline = _stableState;
            var cts = CancellationTokenSource.CreateLinkedTokenSource(externalToken);
            operation = new ResourceOperation(_operationIdentity, baseline, cts);
            _operation = operation;

            _state = _retention == AsyncResourceRetention.RetainPrevious &&
                     TryGetValue(baseline, out var retained)
                ? AsyncResourceState<T>.Loading(retained!)
                : AsyncResourceState<T>.Loading();
        }

        try
        {
            previousOperation?.Cancel();
        }
        catch (Exception error)
        {
            RollBackStart(operation, error).Throw();
            throw;
        }
        if (cleanupDiscarded)
        {
            Cleanup(discarded!);
            if (!IsOperationCurrent(operation))
            {
                operation.Dispose();
                return;
            }
        }
        // The Loading publication is stream-fed: a failing observer is discarded and
        // the loader still runs (spec/03 §3.6, ADR-0276).
        try
        {
            NotifyStateChanged();
        }
        catch (Exception)
        {
            // stream-fed route: discard
        }
        // An observer of the Loading publication may have disposed the VM or
        // started a newer operation; a stale start never calls the loader.
        if (!IsOperationCurrent(operation))
        {
            operation.Dispose();
            return;
        }
        // An observer of the Loading publication may have called Cancel(), which
        // cancels the token but leaves the operation current until its handler
        // runs: restore the baseline and never call the loader (#729).
        if (operation.Cancellation.IsCancellationRequested)
        {
            try { HandleCancellation(operation); }
            finally { operation.Dispose(); }
            return;
        }
        Task<T> loaderTask;
        try
        {
            // A null task is a loader failure, like a synchronous throw (ARES-003).
            loaderTask = _loader(operation.Cancellation.Token)
                ?? Task.FromException<T>(new InvalidOperationException("The loader returned a null task."));
        }
        catch (Exception error)
        {
            loaderTask = Task.FromException<T>(error);
        }
        operation.LoaderTask = loaderTask;

        // Register after the loader has installed its own token callbacks. .NET
        // invokes cancellation callbacks in LIFO order, so VMx must invalidate
        // and restore the operation before a loader callback can complete a
        // value that would otherwise race into the accepted state.
        operation.Registration = operation.Cancellation.Token.Register(
            () => HandleCancellation(operation));

        if (operation.Cancelled.Task.IsCompleted)
        {
            ObserveLate(operation, loaderTask);
            return;
        }

        var completed = await Task.WhenAny(loaderTask, operation.Cancelled.Task)
            .ConfigureAwait(false);
        if (ReferenceEquals(completed, operation.Cancelled.Task))
        {
            ObserveLate(operation, loaderTask);
            return;
        }

        T value;
        try
        {
            value = await loaderTask.ConfigureAwait(false);
        }
        catch (Exception error)
        {
            if (!IsOperationCurrent(operation))
            {
                operation.Dispose();
                return;
            }
            // A current loader's own cancellation, from any token, restores the
            // baseline as Cancel does. A timeout stays a failure (ADR-0199, ARES-012).
            if (error is OperationCanceledException { InnerException: not TimeoutException })
            {
                try { HandleCancellation(operation); }
                finally { operation.Dispose(); }
                return;
            }
            try { CompleteFailure(operation, error); }
            finally { operation.Dispose(); }
            return;
        }

        try
        {
            if (!CompleteSuccess(operation, value)) Cleanup(value);
        }
        finally
        {
            operation.Dispose();
        }
    }

    private void HandleCancellation(ResourceOperation operation)
    {
        var notify = false;
        lock (_resourceGate)
        {
            operation.Cancelled.TrySetResult(true);
            if (IsCurrentUnsafe(operation))
            {
                unchecked { _operationIdentity++; }
                _operation = null;
                _state = operation.Baseline;
                notify = true;
            }
        }
        if (notify)
        {
            try { NotifyStateChanged(); }
            catch { /* Cancellation rollback remains authoritative and nonthrowing. */ }
        }
    }

    private bool CompleteSuccess(ResourceOperation operation, T value)
    {
        bool hasPrevious;
        T? previous;
        AsyncResourceState<T> committedState;
        long committedIdentity;
        lock (_resourceGate)
        {
            if (!IsCurrentUnsafe(operation)) return false;
            _operation = null;
            hasPrevious = TryGetValue(_stableState, out previous);
            committedState = AsyncResourceState<T>.Ready(value);
            _stableState = committedState;
            _state = committedState;
            committedIdentity = _operationIdentity;
        }
        if (hasPrevious) Cleanup(previous!);
        bool notify;
        lock (_resourceGate)
        {
            notify = !_resourceDisposed &&
                     _operationIdentity == committedIdentity &&
                     ReferenceEquals(_state, committedState);
        }
        if (notify) NotifyStateChanged();
        return true;
    }

    private void CompleteFailure(ResourceOperation operation, Exception error)
    {
        lock (_resourceGate)
        {
            if (!IsCurrentUnsafe(operation)) return;
            _operation = null;
            _stableState = _retention == AsyncResourceRetention.RetainPrevious &&
                           TryGetValue(_stableState, out var previous)
                ? AsyncResourceState<T>.Failed(previous!, error)
                : AsyncResourceState<T>.Failed(error);
            _state = _stableState;
        }
        NotifyStateChanged();
    }

    private bool IsOperationCurrent(ResourceOperation operation)
    {
        lock (_resourceGate) return IsCurrentUnsafe(operation);
    }

    private bool IsCurrentUnsafe(ResourceOperation operation) =>
        !_resourceDisposed && _operationIdentity == operation.Identity &&
        ReferenceEquals(_operation, operation);

    private void ObserveLate(ResourceOperation operation, Task<T> loaderTask) =>
        _ = loaderTask.ContinueWith(
            task =>
            {
                try
                {
                    if (task.Status == TaskStatus.RanToCompletion) Cleanup(task.Result);
                    _ = task.Exception;
                }
                finally
                {
                    operation.Dispose();
                }
            },
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);

    private void NotifyStateChanged()
    {
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, () => NotifyPropertyChanged(nameof(State)));
        FirstFailure.Capture(ref firstError, LoadCommand.RaiseCanExecuteChanged);
        FirstFailure.Capture(ref firstError, ReloadCommand.RaiseCanExecuteChanged);
        FirstFailure.Capture(ref firstError, CancelCommand.RaiseCanExecuteChanged);
        firstError?.Throw();
    }

    private ExceptionDispatchInfo RollBackStart(ResourceOperation operation, Exception error)
    {
        ExceptionDispatchInfo? firstError = ExceptionDispatchInfo.Capture(error);
        bool rollback;
        lock (_resourceGate)
        {
            rollback = IsCurrentUnsafe(operation);
            if (rollback)
            {
                unchecked { _operationIdentity++; }
                _operation = null;
                _state = operation.Baseline;
            }
        }
        FirstFailure.Capture(ref firstError, operation.Cancel);
        FirstFailure.Capture(ref firstError, operation.Dispose);
        if (rollback)
            FirstFailure.Capture(ref firstError, NotifyStateChanged);
        return firstError!;
    }

    private void Cleanup(T value)
    {
        try { _cleanupValue?.Invoke(value); }
        catch { /* best-effort ownership cleanup, matching ComponentVMBase.Own */ }
    }

    private static bool TryGetValue(AsyncResourceState<T> state, out T? value)
    {
        value = state.Value;
        return state.HasValue;
    }

    private enum StartIntent
    {
        Load,
        Reload,
        Refresh,
        EnsureLoaded,
    }

    private sealed class ResourceOperation : IDisposable
    {
        public ResourceOperation(
            long identity,
            AsyncResourceState<T> baseline,
            CancellationTokenSource cancellation)
        {
            Identity = identity;
            Baseline = baseline;
            Cancellation = cancellation;
            Cancelled = new TaskCompletionSource<bool>(
                TaskCreationOptions.RunContinuationsAsynchronously);
        }

        public long Identity { get; }
        public AsyncResourceState<T> Baseline { get; }
        public CancellationTokenSource Cancellation { get; }
        public TaskCompletionSource<bool> Cancelled { get; }
        public CancellationTokenRegistration Registration { get; set; }
        public Task<T>? LoaderTask { get; set; }

        public void Cancel()
        {
            try { Cancellation.Cancel(); }
            catch (ObjectDisposedException) { }
            // The token callback restores the stable baseline before the
            // prompt-return sentinel can release StartAsync. Otherwise a fast
            // loader cancellation can dispose this registration first.
            Cancelled.TrySetResult(true);
        }

        public void Dispose()
        {
            Registration.Dispose();
            Cancellation.Dispose();
        }
    }
}
