using System.Reactive.Subjects;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// Wraps a single inner <see cref="ICommand"/> with an async confirmation gate.
/// See spec/04-commands.md §Decorators and ADR-0012.
///
/// The confirm delegate is intentionally UI-agnostic: it returns a Task&lt;bool&gt;
/// that resolves to true if the user accepted, false otherwise. Bridge helpers
/// to a notification hub live in the optional VMx.Notifications assembly.
///
/// An inner command is asynchronous when it implements <see cref="IAsyncCommand"/>
/// or is another <see cref="ConfirmationDecoratorCommand"/> (spec §8.3.2,
/// ADR-0145). The awaitable <see cref="ExecuteAsync"/> awaits such an inner
/// operation to completion; the fire-and-forget <see cref="Execute"/> starts it
/// through the inner's own <see cref="ICommand.Execute"/>. The decorator adds no
/// admission or cancellation of its own beyond confirmation and disposal, and it
/// never owns, cancels, or disposes the inner command.
/// </summary>
public sealed class ConfirmationDecoratorCommand : ICommand, IReasonedCommand, IDisposable
{
    private readonly ICommand _inner;
    private readonly Func<Task<bool>> _confirm;
    private readonly ForwardedChangeEvent _changes;
    private readonly Subject<Exception> _errors = new();
    private readonly object _errorGate = new();
    // Read together with other state under _errorGate; see ADR-0068.
    private volatile bool _disposed;

    /// <summary>Creates a new <see cref="ConfirmationDecoratorCommand"/>.</summary>
    public ConfirmationDecoratorCommand(ICommand inner, Func<Task<bool>> confirm)
    {
        _inner = inner ?? throw new ArgumentNullException(nameof(inner));
        _confirm = confirm ?? throw new ArgumentNullException(nameof(confirm));
        _changes = new ForwardedChangeEvent(this, new ICommand[] { _inner });
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged
    {
        add => _changes.Add(value);
        remove => _changes.Remove(value);
    }

    /// <summary>
    /// Observable that surfaces an error from the fire-and-forget <see cref="Execute"/>
    /// path — either the confirm delegate faulting or a synchronous inner command
    /// throwing from <see cref="ICommand.Execute"/>.
    /// <see cref="ICommand.Execute"/> is <c>void</c>, so it cannot propagate the
    /// failure across the async confirm gate the way <see cref="RelayCommand"/>'s
    /// task does; instead of swallowing it (a discarded faulted <see cref="Task"/>
    /// would otherwise surface only as an <c>UnobservedTaskException</c> at GC) the
    /// error is emitted here (spec/04-commands.md §8.3.1). An asynchronous inner command started on
    /// that path reports its own operation's faults on its own error channel, so
    /// they are not re-emitted here (spec §8.3.2, ADR-0145). The awaitable
    /// <see cref="ExecuteAsync"/> path keeps its throw behavior — await it directly
    /// to handle the error inline. Completes on <see cref="Dispose"/>.
    /// </summary>
    public IObservable<Exception> Errors => _errors.CompletesAfterDispose();

    /// <inheritdoc/>
    /// <remarks>Re-checks disposal after the call-out, because the inner predicate
    /// may dispose this wrapper (spec/04 §8.4).</remarks>
    public bool CanExecute(object? parameter)
    {
        _changes.RecordRaise();
        return !_disposed && _inner.CanExecute(parameter) && !_disposed;
    }

    /// <summary>
    /// Returns the inner command's blocked reason for <paramref name="parameter"/>, or null when
    /// the decorator is disposed (it reads no inner command then) or the inner command reports
    /// none. The confirm delegate gives no reason (spec/04 §8.3, ADR-0331).
    /// </summary>
    /// <param name="parameter">The parameter that the inner command's reason receives.</param>
    public string? BlockedReason(object? parameter)
    {
        _changes.RecordRaise();
        if (_disposed) return null;
        var reason = (_inner as IReasonedCommand)?.BlockedReason(parameter);
        // The inner reason function may dispose the decorator.
        return _disposed ? null : reason;
    }

    /// <inheritdoc/>
    /// <remarks>
    /// Synchronous <c>Execute</c> kicks off the confirmation flow and returns immediately.
    /// It returns before the inner command runs, also when the confirmation is already
    /// complete; the inner command then runs on a thread-pool thread (spec/04 §8.3.1,
    /// ADR-0195). VMx does not marshal it to the caller's context (spec/11 §3.1).
    /// Once confirmed, it invokes the inner command's own <see cref="ICommand.Execute"/>,
    /// which starts an asynchronous inner command without awaiting it; that inner
    /// command reports its operation's faults on its own error channel (spec §8.3.2,
    /// ADR-0145). A rejecting confirm delegate or a throwing synchronous inner command
    /// is routed to <see cref="Errors"/> rather than swallowed (spec/04-commands.md §8.3.1). Use
    /// <see cref="ExecuteAsync"/> to await the full sequence and observe the failure inline.
    /// </remarks>
    public void Execute(object? parameter) =>
        _ = StartAsync("Execute()", parameter, awaitInner: false).ContinueWith(
            t =>
            {
                EmitError(t.Exception!.GetBaseException());
            },
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);

    /// <summary>
    /// Awaits the confirm delegate and, if it resolves <c>true</c>, invokes the inner
    /// command exactly once: an <see cref="IAsyncCommand"/> or nested
    /// <see cref="ConfirmationDecoratorCommand"/> through its own <c>ExecuteAsync</c>,
    /// any other command through <see cref="ICommand.Execute"/>. The returned task
    /// completes when that invocation completes — for an asynchronous inner, when its
    /// operation finishes (spec §8.3.2, ADR-0145).
    /// </summary>
    /// <remarks>
    /// A confirm or inner failure propagates to the awaiter unchanged and is not
    /// emitted on <see cref="Errors"/>. The inner command applies its own admission
    /// and cancellation: a busy <see cref="AsyncRelayCommand"/> drops the call, and the
    /// inner's <see cref="IAsyncCommand.Cancel"/> outcome reaches the awaiter as the
    /// inner reports it. The decorator passes no cancellation token of its own, and
    /// disposing it neither cancels nor disposes an inner operation already started.
    /// </remarks>
    public Task ExecuteAsync(object? parameter = null) => StartAsync("ExecuteAsync()", parameter, awaitInner: true);

    // A library operation (R5.7): inside an evaluation frame it throws at the call, before the
    // confirm delegate runs.
    private Task StartAsync(string operation, object? parameter, bool awaitInner)
        => ReactiveGraph.CommandOperation(operation, (Self: this, Parameter: parameter, AwaitInner: awaitInner),
            static s => s.Self.RunAsync(s.Parameter, s.AwaitInner));

    private async Task RunAsync(object? parameter, bool awaitInner)
    {
        // The inner predicate may dispose the decorator.
        if (!CanExecute(parameter) || _disposed) return;
        var confirmation = _confirm();
        // Execute() never runs the inner command inside its own call (spec/04
        // §8.3.1, ADR-0195). A completed confirmation would continue inline, so
        // move to the thread pool first. The hop is unconditional: another thread
        // can complete the confirmation between an IsCompleted check and the await.
        // Task.Yield() is not used: it would post to the caller's
        // SynchronizationContext, and VMx does not marshal (spec/11 §3.1).
        if (!awaitInner)
            await ThreadPoolHop.Instance;
        var confirmed = await confirmation.ConfigureAwait(false);
        // A confirmation that resolves after disposal runs nothing (spec §8.4, ADR-0134).
        if (!confirmed || _disposed) return;
        if (awaitInner)
        {
            switch (_inner)
            {
                case IAsyncCommand asyncInner:
                    await asyncInner.ExecuteAsync(parameter).ConfigureAwait(false);
                    return;
                case ConfirmationDecoratorCommand nested:
                    await nested.ExecuteAsync(parameter).ConfigureAwait(false);
                    return;
            }
        }
        _inner.Execute(parameter);
    }

    // An awaitable that always continues on a thread-pool thread and never
    // captures the caller's SynchronizationContext or TaskScheduler.
    private sealed class ThreadPoolHop : ICriticalNotifyCompletion
    {
        public static readonly ThreadPoolHop Instance = new();

        public ThreadPoolHop GetAwaiter() => this;

        public bool IsCompleted => false;

        public void GetResult()
        {
        }

        public void OnCompleted(Action continuation) =>
            ThreadPool.QueueUserWorkItem(static state => ((Action)state!)(), continuation);

        public void UnsafeOnCompleted(Action continuation) =>
            ThreadPool.UnsafeQueueUserWorkItem(static state => ((Action)state!)(), continuation);
    }

    private void EmitError(Exception error)
    {
        lock (_errorGate)
        {
            if (_disposed) return;
            _errors.OnNext(error);
        }
    }

    /// <summary>
    /// Makes the decorator inert, detaches from the inner command's
    /// <c>CanExecuteChanged</c> if attached, raises this decorator's
    /// <see cref="CanExecuteChanged"/> once, and completes the
    /// <see cref="Errors"/> channel (spec §8.4, ADR-0134). Idempotent. A pending confirmation that resolves later
    /// runs no inner command and emits nothing; the inner command stays owned by its
    /// creator.
    /// </summary>
    public void Dispose() => ReactiveGraph.CommandOperation(null, this, static self => self.DisposeOnce());

    private void DisposeOnce()
    {
        EventHandler? handlers;
        lock (_errorGate)
        {
            if (_disposed) return;
            _disposed = true;
            handlers = _changes.Close();
        }

        // One change notification for this decorator's handlers (spec §8.4).
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, () => _changes.RaiseFinal(handlers));
        FirstFailure.Capture(ref firstError, _errors.OnCompleted);
        FirstFailure.Capture(ref firstError, _errors.Dispose);
        firstError?.Throw();
    }
}
