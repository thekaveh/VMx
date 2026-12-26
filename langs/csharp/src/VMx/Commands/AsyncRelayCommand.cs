using System.Reactive;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// Concrete cancellable async <see cref="IAsyncCommand"/> implementation.
///
/// Spec: spec/04-commands.md §10, ADR-0056.
/// - Task receives a <see cref="CancellationToken"/> linked to both the in-flight
///   <see cref="Cancel"/> source and any token supplied to <see cref="ExecuteAsync"/>.
/// - Predicate null → <see cref="CanExecute"/> returns true when idle.
/// - Reason function (spec/04 §5.1, ADR-0330): a non-null reason makes <see cref="CanExecute"/>
///   false and <see cref="BlockedReason"/> returns it; a reason function that throws is treated as
///   a throwing predicate. <see cref="BlockedReason"/> returns null while disposed or in flight.
/// - While an execution is in flight, <see cref="CanExecute"/> returns false (so the
///   command cannot double-run), and <see cref="CanExecuteChanged"/> fires when the
///   in-flight state flips on start and on completion.
/// - Cancellation is NON-THROWING by default (DIA-007 alignment): the awaited
///   <see cref="ExecuteAsync"/> completes normally on cancel. Opt into the throwing
///   mode via the builder's <c>ThrowOnCancel()</c>.
/// - A faulted task (non-cancellation) propagates to the awaiter of
///   <see cref="ExecuteAsync"/>; on the fire-and-forget <see cref="Execute"/> path —
///   which has no caller to propagate to — it is routed to <see cref="Errors"/>
///   instead of being swallowed (mirrors ConfirmationDecoratorCommand, ADR-0049).
/// - <see cref="WhenIdleAsync"/> waits until the run in flight has settled: its body has
///   ended, the in-flight state is clear and the completion <see cref="CanExecuteChanged"/>
///   was raised (spec/04 §10.7, ADR-0468).
/// - Builder is IMMUTABLE (BLD-001): every setter returns a NEW builder instance.
/// </summary>
public sealed class AsyncRelayCommand
    : IAsyncCommand, IReasonedCommand, IDisposable, INativeNodeSource, ITrackedCommand
{
    private readonly Func<CancellationToken, Task>? _task;
    private readonly Func<bool>? _predicate;
    private readonly Func<string?>? _blockedReason;
    private readonly bool _throwOnCancel;
    private readonly PredicateTracking _tracking;
    private readonly List<IDisposable> _triggerSubscriptions = [];
    private readonly Subject<Exception> _errors = new();
    private readonly object _gate = new();
    private CancellationTokenSource? _cts;
    private bool _isAdmitting;
    private bool _isExecuting;
    // Read together with other state under _gate; see ADR-0068.
    private bool _disposed;
    // First cancellation channel to affect the current execution. Interlocked
    // ordering prevents a later command cancel from hiding an external one.
    private int _cancellationOrigin;
    private const int NoCancellation = 0;
    private const int CommandCancellation = 1;
    private const int ExternalCancellation = 2;
    // The settlement of the run that was admitted last (spec/04 §10.7). Each run has
    // its own: a CanExecuteChanged handler of the completion can start the next run.
    private TaskCompletionSource<bool>? _settled;
    // The frame of the predicate, made with tracked predicates on (R10.2).
    private CommandFrame? _frame;

    internal AsyncRelayCommand(
        Func<CancellationToken, Task>? task,
        Func<bool>? predicate,
        Func<string?>? blockedReason,
        bool throwOnCancel,
        IReadOnlyList<IObservable<Unit>> triggers,
        bool untrackedPredicate)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        _throwOnCancel = throwOnCancel;
        _tracking = untrackedPredicate ? PredicateTracking.Untracked : PredicateTracking.Tracked;
        foreach (var t in triggers)
            _triggerSubscriptions.Add(t.Subscribe(_ => RaiseFromTrigger()));
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged;

    /// <inheritdoc/>
    public bool IsExecuting
    {
        get
        {
            TrackIsExecuting();
            lock (_gate)
            {
                return _isExecuting;
            }
        }
    }

    // IsExecuting is a native node of registered reactive state (R10.5, R15.1).
    // A command that is disposed while it runs keeps the node until the run
    // completes, because IsExecuting changes then.
    private void TrackIsExecuting()
    {
        if (!ReactiveGraph.NativeTracking) return;
        bool released;
        lock (_gate) released = _disposed && !_isExecuting;
        if (!released) NativeNodes.Track(this, nameof(IsExecuting));
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not nameof(IsExecuting)) return false;
        TrackIsExecuting();
        return true;
    }

    // One change of IsExecuting: its commit, outside the gate, then the raise
    // that follows it (R10.5, R15.2), in one publication. The execution reports
    // through its task, so a failure of an observer of a dependent does not fail it.
    private void PublishIsExecuting(Action<AsyncRelayCommand> raise)
    {
        if (!ReactiveGraph.TracksCommands)
        {
            raise(this);
            return;
        }
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, (Self: this, Raise: raise),
            static s =>
            {
                if (ReactiveGraph.NativeTracking) NativeNodes.Commit(s.Self, nameof(IsExecuting));
                s.Raise(s.Self);
            }, streamFed: true);
    }

    string ITrackedCommand.ClassName => nameof(AsyncRelayCommand);

    bool ITrackedCommand.IsDisposed
    {
        get { lock (_gate) return _disposed; }
    }

    CommandFrame? ITrackedCommand.Frame(INodeOwner? owner) => CommandTracking.FrameOf(this, _tracking, ref _frame, owner);

    void ITrackedCommand.RaiseTracked() => RaiseCanExecuteChanged();

    /// <summary>
    /// Surfaces a fault from the fire-and-forget <see cref="Execute"/> path (a throwing
    /// task that is not a cancellation). The awaitable <see cref="ExecuteAsync"/> path
    /// keeps its throw behavior — await it directly to handle the error inline.
    /// Cancellations never reach this channel. Completes on <see cref="Dispose"/>.
    /// </summary>
    public IObservable<Exception> Errors => _errors.CompletesAfterDispose();

    /// <summary>
    /// Returns false while an execution is in flight; otherwise true if neither a predicate nor
    /// a reason function is configured, or the predicate holds and the reason function returns
    /// null. A throwing predicate or reason function returns false.
    /// </summary>
    public bool CanExecute(object? parameter)
    {
        CommandTracking.RecordRaise(this);
        lock (_gate)
        {
            if (_disposed || _isAdmitting || _isExecuting) return false;
        }
        var allowed = PassesPredicateAndReason();
        lock (_gate)
        {
            return allowed && !_disposed && !_isAdmitting && !_isExecuting;
        }
    }

    /// <summary>
    /// Returns the application text that explains why the command is blocked, or null when no
    /// reason applies. Returns null when no reason function is configured, while the command is
    /// disposed or in flight (the function is not called), or when the function throws.
    /// </summary>
    public string? BlockedReason()
    {
        CommandTracking.RecordRaise(this);
        if (_blockedReason is null) return null;
        lock (_gate)
        {
            if (_disposed || _isAdmitting || _isExecuting) return null;
        }
        string? reason;
        try { reason = _blockedReason(); }
        catch { return null; }
        lock (_gate)
        {
            return _disposed || _isAdmitting || _isExecuting ? null : reason;
        }
    }

    /// <summary>Returns <see cref="BlockedReason()"/>.</summary>
    /// <param name="parameter">Ignored; the reason function takes no argument (spec 04 §10.1).</param>
    string? IReasonedCommand.BlockedReason(object? parameter) => BlockedReason();

    // The predicate gates first. The reason function runs only once the predicate holds, and a
    // non-null reason blocks the command (spec/04 §5.1, rule 2). A throw reads false. Both run in
    // the command's frame (R10.2), which leaves out the in-flight state.
    private bool PassesPredicateAndReason() =>
        (_predicate is null && _blockedReason is null) ||
        CommandTracking.Check(this, this, static self =>
            (self._predicate is null || self._predicate()) &&
            (self._blockedReason is null || self._blockedReason() is null));

    /// <summary>
    /// Fire-and-forget entry-point: starts <see cref="ExecuteAsync"/> and returns
    /// immediately. A faulting task is routed to <see cref="Errors"/> (cancellation is
    /// already swallowed by the non-throwing default).
    /// </summary>
    /// <param name="parameter">Ignored; the task receives only the cancellation token (spec 04 §10.1).</param>
    public void Execute(object? parameter) => ReportFaultOf(StartAsync("Execute()", default));

    /// <summary>
    /// Routes a fault of <paramref name="run"/>, which nobody awaits, to
    /// <see cref="Errors"/>: a run of this command, or an intent that a keyed
    /// driver started in its place (R14.7).
    /// </summary>
    internal void ReportFaultOf(Task run) =>
        _ = run.ContinueWith(
            t => EmitError(t.Exception!.GetBaseException()),
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);

    // Routes a fire-and-forget fault to the Errors channel. The disposed check
    // is taken under _gate — the continuation runs on TaskScheduler.Default,
    // concurrently with a possible Dispose() (whose _disposed write is gated).
    // Reading _disposed off-gate was a data race on a non-volatile field. The
    // try/catch closes the residual window where Dispose() completes+disposes
    // _errors between the gated check and the emit: System.Reactive's
    // Subject.OnNext throws ObjectDisposedException post-dispose, whereas the
    // other flavors' subjects no-op — dropping the fault here restores parity
    // rather than surfacing an unobserved task exception.
    private void EmitError(Exception error)
    {
        lock (_gate)
        {
            if (_disposed) return;
        }
        try
        {
            _errors.OnNext(error);
        }
        catch (ObjectDisposedException)
        {
            // Concurrent Dispose() tore down the error subject; drop the fault.
        }
    }

    /// <inheritdoc/>
    /// <param name="parameter">Ignored; the task receives only the cancellation token (spec 04 §10.1).</param>
    /// <param name="cancellationToken">A caller token linked to the task's token (spec 04 §10.1).</param>
    public Task ExecuteAsync(object? parameter = null, CancellationToken cancellationToken = default)
        => StartAsync("ExecuteAsync()", cancellationToken);

    // A library operation (R5.7): inside an evaluation frame it throws at the call, before the
    // admission. The writes of the task settle as they happen (R10.6).
    private Task StartAsync(string operation, CancellationToken cancellationToken)
        => ReactiveGraph.CommandOperation(operation, (Self: this, Token: cancellationToken),
            static s => s.Self.RunAsync(s.Token));

    private async Task RunAsync(CancellationToken cancellationToken)
    {
        if (_task is null) return;
        var cts = TryBeginExecution(cancellationToken, out var externalRegistration);
        if (cts is null) return;

        ExceptionDispatchInfo? firstError = null;
        try
        {
            PublishIsExecuting(static self => self.RaiseStartNotification());
            try
            {
                await _task(cts.Token).ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (
                !_throwOnCancel
                && Volatile.Read(ref _cancellationOrigin) == CommandCancellation)
            {
                // Non-throwing cancellation (DIA-007 alignment): the cancel was requested
                // through this command's own channel (Cancel()/Dispose()), so complete
                // normally. An externally-supplied token remains the first recorded
                // origin even if Cancel() follows, and is re-raised (spec/04 §10.3,
                // parity with Python/Swift).
            }
        }
        catch (Exception error)
        {
            firstError = ExceptionDispatchInfo.Capture(error);
        }

        FirstFailure.Capture(ref firstError, externalRegistration.Dispose);
        FirstFailure.Capture(ref firstError, cts.Dispose);
        bool disposed;
        TaskCompletionSource<bool>? settled;
        lock (_gate)
        {
            settled = _settled;
            if (ReferenceEquals(_cts, cts))
                _cts = null;
            _isExecuting = false;
            _cancellationOrigin = NoCancellation;
            disposed = _disposed;
        }
        FirstFailure.Capture(ref firstError, this,
            static self => self.PublishIsExecuting(static command => command.RaiseCanExecuteChanged()));
        if (disposed && ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        settled?.TrySetResult(true);
        firstError?.Throw();
    }

    /// <summary>
    /// Waits until the run in flight has settled (spec/04 §10.7, ADR-0468): its body has
    /// ended, <see cref="IsExecuting"/> is false and the completion
    /// <see cref="CanExecuteChanged"/> was raised.
    /// </summary>
    /// <remarks>
    /// The wait covers the run that was admitted last before this call. A run admitted
    /// later is not waited for, so the command can be executing again when the task
    /// completes. The call cancels nothing: to stop a run and wait for it, call
    /// <see cref="Cancel"/> first. The body of the run must not await it, and a
    /// <see cref="CanExecuteChanged"/> handler of the start or the completion must not block
    /// its thread on it, because the run cannot settle before both have returned.
    /// </remarks>
    /// <returns>
    /// A task that never faults and is never cancelled. It is already complete on an idle
    /// command, also after <see cref="Dispose"/>.
    /// </returns>
    public Task WhenIdleAsync()
    {
        lock (_gate)
        {
            return _settled?.Task ?? Task.CompletedTask;
        }
    }

    /// <inheritdoc/>
    public void Cancel() => ReactiveGraph.CommandOperation("Cancel()", this, static self => self.CancelRun());

    private void CancelRun()
    {
        CancellationTokenSource? cts;
        lock (_gate)
        {
            cts = _cts;
            // Tag the origin under the gate that swaps executions, so a cancel
            // racing completion cannot tag the next execution.
            if (cts is not null)
                Interlocked.CompareExchange(
                    ref _cancellationOrigin,
                    CommandCancellation,
                    NoCancellation);
        }
        AfterCancelReleasesGateForTesting?.Invoke();
        if (cts is not null)
            CancelIgnoringDisposed(cts);
    }

    // Test-only probe: runs in Cancel() after it releases _gate and before it
    // cancels the captured source (#1342). Production code never sets it.
    internal Action? AfterCancelReleasesGateForTesting { get; set; }

    // ExecuteAsync's finally disposes the CTS off-gate right after nulling _cts.
    // Cancel()/Dispose() capture _cts under the gate but must invoke Cancel()
    // off-gate; a concurrently-completing execution can dispose the CTS in that
    // window, and System.Reactive-era CancellationTokenSource.Cancel() throws
    // ObjectDisposedException post-dispose. Cancelling a finished operation is a
    // no-op, so drop that fault (mirrors AsyncResourceVM.ResourceOperation.Cancel).
    private static void CancelIgnoringDisposed(CancellationTokenSource cts)
    {
        try { cts.Cancel(); }
        catch (ObjectDisposedException) { }
    }

    /// <summary>
    /// Cancels any in-flight execution, sends one <see cref="CanExecuteChanged"/>
    /// notification once the command is inert, disposes trigger subscriptions, and
    /// completes the <see cref="Errors"/> channel. Idempotent: a repeated disposal
    /// sends no notification (spec/04 §10.2, ADR-0311).
    /// </summary>
    public void Dispose() => ReactiveGraph.CommandOperation(null, this, static self => self.DisposeOnce());

    private void DisposeOnce()
    {
        CancellationTokenSource? cts;
        bool executing;
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            executing = _isExecuting;
            cts = _cts;
            if (cts is not null)
                Interlocked.CompareExchange(
                    ref _cancellationOrigin,
                    CommandCancellation,
                    NoCancellation);
        }
        ExceptionDispatchInfo? firstError = null;
        if (cts is not null)
            FirstFailure.Capture(ref firstError, () => CancelIgnoringDisposed(cts));
        // Raised directly, not through RaiseCanExecuteChanged, which returns early
        // once _disposed is set. Mirrors RelayCore.Dispose (ADR-0222, ADR-0311).
        FirstFailure.Capture(ref firstError, this, static self => CommandTracking.PublishFinal(
            self, Volatile.Read(ref self._frame), self, static command => command.RaiseToHandlers()));
        if (!executing && ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        foreach (var subscription in _triggerSubscriptions)
            FirstFailure.Capture(ref firstError, subscription.Dispose);
        FirstFailure.Capture(ref firstError, _errors.OnCompleted);
        FirstFailure.Capture(ref firstError, _errors.Dispose);
        firstError?.Throw();
    }

    private CancellationTokenSource? TryBeginExecution(
        CancellationToken cancellationToken,
        out CancellationTokenRegistration externalRegistration)
    {
        externalRegistration = default;
        lock (_gate)
        {
            if (_disposed || _isAdmitting || _isExecuting) return null;
            _isAdmitting = true;
        }

        var allowed = PassesPredicateAndReason();

        lock (_gate)
        {
            _isAdmitting = false;
            if (!allowed || _disposed || _isExecuting) return null;
            _cancellationOrigin = NoCancellation;
            var cts = new CancellationTokenSource();
            externalRegistration = cancellationToken.Register(() =>
            {
                Interlocked.CompareExchange(
                    ref _cancellationOrigin,
                    ExternalCancellation,
                    NoCancellation);
                CancelIgnoringDisposed(cts);
            });
            _cts = cts;
            _settled = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            _isExecuting = true;
            return cts;
        }
    }

    /// <summary>
    /// Notifies subscribers that <see cref="CanExecute"/> may have changed without
    /// evaluating the predicate or invoking the task. A no-op after disposal and
    /// valid both while idle and while an execution is in flight. Every handler
    /// runs, even when an earlier one throws; the first failure is then
    /// rethrown (spec/03 §3.6, ADR-0191).
    /// </summary>
    public void RaiseCanExecuteChanged() => Raise(streamFed: false);

    private void Raise(bool streamFed)
    {
        lock (_gate)
        {
            if (_disposed) return;
        }
        CommandTracking.Publish(this, this, static self => self.RaiseToHandlers(), streamFed);
    }

    // Every handler runs; the first failure is then rethrown.
    private void RaiseToHandlers()
        => FanOut.Raise(CanExecuteChanged, handler => handler(this, EventArgs.Empty))?.Throw();

    // A trigger emission is stream-fed: a handler failure is discarded so it
    // never reaches the trigger publisher (spec/03 §3.6, ADR-0191).
    private void RaiseFromTrigger()
    {
        try { Raise(streamFed: true); }
        catch { /* stream-fed route: discard (spec/03 §3.6) */ }
    }

    // The execution-start notification is stream-fed: a failing observer is
    // discarded and the run still starts (spec/03 §3.6, ADR-0276).
    private void RaiseStartNotification()
    {
        try { Raise(streamFed: true); }
        catch { /* stream-fed route: discard (spec/03 §3.6, ADR-0276) */ }
    }

    /// <summary>Returns a new immutable builder for <see cref="AsyncRelayCommand"/>.</summary>
    public static AsyncRelayCommandBuilder Builder() => AsyncRelayCommandBuilder.CreateEmpty();
}

/// <summary>
/// Immutable fluent builder for <see cref="AsyncRelayCommand"/> (BLD-001). Each setter
/// returns a NEW builder instance; the original is unchanged.
/// </summary>
public sealed class AsyncRelayCommandBuilder
{
    private readonly Func<CancellationToken, Task>? _task;
    private readonly Func<bool>? _predicate;
    private readonly Func<string?>? _blockedReason;
    private readonly bool _throwOnCancel;
    private readonly IReadOnlyList<IObservable<Unit>> _triggers;
    private readonly bool _untrackedPredicate;

    /// <summary>Creates an empty builder (no task, predicate, reason, or triggers).</summary>
    [Obsolete("Use AsyncRelayCommand.Builder(). The public constructor is removed in the next major version (#1586).")]
    public AsyncRelayCommandBuilder()
        : this(null, null, null, false, Array.Empty<IObservable<Unit>>(), false)
    {
    }

    // The static Builder() entry point uses this, not the obsolete public constructor.
    internal static AsyncRelayCommandBuilder CreateEmpty() => new(null, null, null, false, Array.Empty<IObservable<Unit>>(), false);

    private AsyncRelayCommandBuilder(
        Func<CancellationToken, Task>? task,
        Func<bool>? predicate,
        Func<string?>? blockedReason,
        bool throwOnCancel,
        IReadOnlyList<IObservable<Unit>> triggers,
        bool untrackedPredicate)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        _throwOnCancel = throwOnCancel;
        _triggers = triggers;
        _untrackedPredicate = untrackedPredicate;
    }

    /// <summary>Sets the cancellable async task. Returns a new builder.</summary>
    public AsyncRelayCommandBuilder Task(Func<CancellationToken, Task> task)
        => new(task, _predicate, _blockedReason, _throwOnCancel, _triggers, _untrackedPredicate);

    /// <summary>Sets the predicate gating <c>CanExecute</c>. Returns a new builder.</summary>
    public AsyncRelayCommandBuilder Predicate(Func<bool> predicate)
        => new(_task, predicate, _blockedReason, _throwOnCancel, _triggers, _untrackedPredicate);

    /// <summary>
    /// Sets the reason function gating <c>CanExecute</c> and returned by <c>BlockedReason()</c>.
    /// A non-null result blocks the command (spec/04 §5.1, ADR-0330). Returns a new builder.
    /// </summary>
    public AsyncRelayCommandBuilder BlockedReason(Func<string?> blockedReason)
        => new(_task, _predicate, blockedReason, _throwOnCancel, _triggers, _untrackedPredicate);

    /// <summary>Adds a trigger observable (additive). Returns a new builder.</summary>
    public AsyncRelayCommandBuilder Triggers(IObservable<Unit> trigger)
        => new(_task, _predicate, _blockedReason, _throwOnCancel, _triggers.Append(trigger).ToArray(), _untrackedPredicate);

    /// <summary>
    /// Opts into the throwing-on-cancel mode (default off): when enabled, a cancelled
    /// execution surfaces the <see cref="OperationCanceledException"/> to the awaiter of
    /// <c>ExecuteAsync</c> rather than completing normally. Returns a new builder.
    /// </summary>
    public AsyncRelayCommandBuilder ThrowOnCancel(bool throwOnCancel = true)
        => new(_task, _predicate, _blockedReason, throwOnCancel, _triggers, _untrackedPredicate);

    /// <summary>
    /// Returns a new builder whose command runs its predicate untracked and keeps
    /// no dependency set: a command that a VMx library class builds for itself
    /// (R10.10). Its raises stay the ones that its chapter names.
    /// </summary>
    internal AsyncRelayCommandBuilder UntrackedPredicate()
        => new(_task, _predicate, _blockedReason, _throwOnCancel, _triggers, untrackedPredicate: true);

    /// <summary>Builds the <see cref="AsyncRelayCommand"/> (succeeds even with no task).</summary>
    public AsyncRelayCommand Build()
        => new(_task, _predicate, _blockedReason, _throwOnCancel, _triggers, _untrackedPredicate);
}
