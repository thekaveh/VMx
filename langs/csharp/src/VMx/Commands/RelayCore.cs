using System.Reactive;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// The body that <see cref="RelayCommand"/> and <see cref="RelayCommand{T}"/> share:
/// the task, the predicate, the reason function, the trigger subscriptions and the disposed flag.
/// Spec: spec/04-commands.md §4.3, §5 and §5.1; ADR-0068 (a disposed command is inert),
/// ADR-0191 (trigger-fed raises discard a handler failure, imperative raises rethrow it),
/// ADR-0222 (disposal notifies once), ADR-0330 (blocked reason).
/// </summary>
/// <remarks>
/// The owning command supplies <c>raiseToHandlers</c>, which runs its
/// <c>CanExecuteChanged</c> handlers and returns the first failure. The core
/// never touches the public event itself. With tracked predicates on, the
/// predicate and the reason function run together in the command's frame, and a
/// change of a node that they read raises the command once (R10.2, R10.3; see
/// <see cref="CommandTracking"/>).
/// </remarks>
/// <typeparam name="TParam">The parameter passed to the task and the predicate.</typeparam>
internal sealed class RelayCore<TParam> : ITrackedCommand
{
    private readonly Action<TParam>? _task;
    private readonly Func<TParam, bool>? _predicate;
    private readonly Func<TParam, string?>? _blockedReason;
    private readonly Func<ExceptionDispatchInfo?> _raiseToHandlers;
    private readonly PredicateTracking _tracking;
    private readonly List<IDisposable> _triggerSubscriptions = [];
    private CommandFrame? _frame;
    private int _disposed;

    internal RelayCore(
        Action<TParam>? task,
        Func<TParam, bool>? predicate,
        Func<TParam, string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers,
        Func<ExceptionDispatchInfo?> raiseToHandlers,
        PredicateTracking tracking)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        _tracking = tracking;
        // Set before subscribing: a BehaviorSubject trigger emits during Subscribe.
        _raiseToHandlers = raiseToHandlers;
        foreach (var t in triggers)
            _triggerSubscriptions.Add(t.Subscribe(_ => RaiseFromTrigger()));
    }

    public bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    string ITrackedCommand.ClassName => nameof(RelayCommand);

    CommandFrame? ITrackedCommand.Frame(INodeOwner? owner) => CommandTracking.FrameOf(this, _tracking, ref _frame, owner);

    void ITrackedCommand.RaiseTracked() => Raise();

    /// <summary>
    /// Returns false when disposed. Otherwise returns true when neither a predicate nor a
    /// reason function is configured. Otherwise the predicate must hold, and then the reason
    /// function must return null (spec/04 §5.1, rule 2). A predicate or reason function that
    /// throws makes the result false (spec/04 §2, §5.1 rule 4).
    /// </summary>
    internal bool CanExecute(TParam parameter)
    {
        CommandTracking.RecordRaise(this);
        if (IsDisposed) return false;
        if (_predicate is null && _blockedReason is null) return true;
        var allowed = CommandTracking.Check(this, (Core: this, Parameter: parameter),
            static s => s.Core.PassesPredicateAndReason(s.Parameter));
        return allowed && !IsDisposed;
    }

    private bool PassesPredicateAndReason(TParam parameter) =>
        (_predicate is null || _predicate(parameter)) &&
        (_blockedReason is null || _blockedReason(parameter) is null);

    /// <summary>
    /// Returns the reason function's result, or null when disposed (the function is not
    /// called), when no reason function is configured, or when the function throws
    /// (spec/04 §5.1, rules 3 and 4).
    /// </summary>
    internal string? BlockedReason(TParam parameter)
    {
        CommandTracking.RecordRaise(this);
        if (IsDisposed || _blockedReason is null) return null;
        try
        {
            var reason = _blockedReason(parameter);
            return IsDisposed ? null : reason;
        }
        catch { return null; }
    }

    /// <summary>Invokes the task if (and only if) <see cref="CanExecute"/> is true. A library operation (R5.7); its task is no change scope (R10.6).</summary>
    internal void Execute(TParam parameter)
        => ReactiveGraph.CommandOperation("Execute()", (Core: this, Parameter: parameter), static s =>
        {
            if (s.Core.IsDisposed) return;
            if (!s.Core.CanExecute(s.Parameter)) return;
            s.Core._task?.Invoke(s.Parameter);
        });

    /// <summary>
    /// Imperative raise. Rethrows the first handler failure (ADR-0191). Does
    /// nothing when disposed.
    /// </summary>
    internal void Raise()
    {
        if (IsDisposed) return;
        CommandTracking.Publish(this, this, static core => core._raiseToHandlers()?.Throw());
    }

    // A trigger emission is stream-fed: a handler failure is discarded so it
    // never reaches the trigger publisher (spec/03 §3.6, ADR-0191).
    private void RaiseFromTrigger()
    {
        if (IsDisposed) return;
        CommandTracking.Publish(this, this, static core => _ = core._raiseToHandlers(), streamFed: true);
    }

    /// <summary>
    /// Sets the disposed flag, raises once, disposes each trigger subscription and
    /// rethrows the first failure. Idempotent. It runs untracked, and it takes
    /// effect inside an evaluation frame too (ADR-0479).
    /// </summary>
    internal void Dispose() => ReactiveGraph.CommandOperation(null, this, static core => core.DisposeOnce());

    private void DisposeOnce()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, this, static core => CommandTracking.PublishFinal(
            core, Volatile.Read(ref core._frame), core, static c => c._raiseToHandlers()?.Throw()));
        foreach (var subscription in _triggerSubscriptions)
            FirstFailure.Capture(ref firstError, subscription.Dispose);
        firstError?.Throw();
    }
}
