using System.Reactive;
using System.Runtime.ExceptionServices;
using VMx.Internal;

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
/// never touches the public event itself.
/// </remarks>
/// <typeparam name="TParam">The parameter passed to the task and the predicate.</typeparam>
internal sealed class RelayCore<TParam>
{
    private readonly Action<TParam>? _task;
    private readonly Func<TParam, bool>? _predicate;
    private readonly Func<TParam, string?>? _blockedReason;
    private readonly Func<ExceptionDispatchInfo?> _raiseToHandlers;
    private readonly List<IDisposable> _triggerSubscriptions = [];
    private int _disposed;

    internal RelayCore(
        Action<TParam>? task,
        Func<TParam, bool>? predicate,
        Func<TParam, string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers,
        Func<ExceptionDispatchInfo?> raiseToHandlers)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        // Set before subscribing: a BehaviorSubject trigger emits during Subscribe.
        _raiseToHandlers = raiseToHandlers;
        foreach (var t in triggers)
            _triggerSubscriptions.Add(t.Subscribe(_ => RaiseFromTrigger()));
    }

    internal bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    /// <summary>
    /// Returns false when disposed. Otherwise returns true when neither a predicate nor a
    /// reason function is configured. Otherwise the predicate must hold, and then the reason
    /// function must return null (spec/04 §5.1, rule 2). A predicate or reason function that
    /// throws makes the result false (spec/04 §2, §5.1 rule 4).
    /// </summary>
    internal bool CanExecute(TParam parameter)
    {
        if (IsDisposed) return false;
        if (_predicate is null && _blockedReason is null) return true;
        try
        {
            if (_predicate is not null && !_predicate(parameter)) return false;
            if (_blockedReason is not null && _blockedReason(parameter) is not null) return false;
            return !IsDisposed;
        }
        catch { return false; }
    }

    /// <summary>
    /// Returns the reason function's result, or null when disposed (the function is not
    /// called), when no reason function is configured, or when the function throws
    /// (spec/04 §5.1, rules 3 and 4).
    /// </summary>
    internal string? BlockedReason(TParam parameter)
    {
        if (IsDisposed || _blockedReason is null) return null;
        try
        {
            var reason = _blockedReason(parameter);
            return IsDisposed ? null : reason;
        }
        catch { return null; }
    }

    /// <summary>Invokes the task if (and only if) <see cref="CanExecute"/> is true.</summary>
    internal void Execute(TParam parameter)
    {
        if (IsDisposed) return;
        if (!CanExecute(parameter)) return;
        _task?.Invoke(parameter);
    }

    /// <summary>
    /// Imperative raise. Returns the first handler failure for the owner to rethrow
    /// (ADR-0191); returns null when disposed.
    /// </summary>
    internal ExceptionDispatchInfo? Raise()
    {
        if (IsDisposed) return null;
        return _raiseToHandlers();
    }

    // A trigger emission is stream-fed: a handler failure is discarded so it
    // never reaches the trigger publisher (spec/03 §3.6, ADR-0191).
    private void RaiseFromTrigger()
    {
        if (IsDisposed) return;
        _ = _raiseToHandlers();
    }

    /// <summary>
    /// Sets the disposed flag, raises once, disposes each trigger subscription and
    /// rethrows the first failure. Idempotent.
    /// </summary>
    internal void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        ExceptionDispatchInfo? firstError = _raiseToHandlers();
        foreach (var subscription in _triggerSubscriptions)
            FirstFailure.Capture(ref firstError, subscription.Dispose);
        firstError?.Throw();
    }
}
