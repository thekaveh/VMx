using System.Reactive;
using System.Runtime.ExceptionServices;
using VMx.Internal;

namespace VMx.Commands;

/// <summary>
/// The body that <see cref="RelayCommand"/> and <see cref="RelayCommand{T}"/> share:
/// the task, the predicate, the trigger subscriptions and the disposed flag.
/// Spec: spec/04-commands.md §4.3 and §5; ADR-0068 (a disposed command is inert),
/// ADR-0191 (trigger-fed raises discard a handler failure, imperative raises rethrow it),
/// ADR-0222 (disposal notifies once).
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
    private readonly Func<ExceptionDispatchInfo?> _raiseToHandlers;
    private readonly List<IDisposable> _triggerSubscriptions = [];
    private int _disposed;

    internal RelayCore(
        Action<TParam>? task,
        Func<TParam, bool>? predicate,
        IReadOnlyList<IObservable<Unit>> triggers,
        Func<ExceptionDispatchInfo?> raiseToHandlers)
    {
        _task = task;
        _predicate = predicate;
        // Set before subscribing: a BehaviorSubject trigger emits during Subscribe.
        _raiseToHandlers = raiseToHandlers;
        foreach (var t in triggers)
            _triggerSubscriptions.Add(t.Subscribe(_ => RaiseFromTrigger()));
    }

    internal bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    /// <summary>
    /// Returns false when disposed. Otherwise returns true when no predicate is
    /// configured, or the predicate result. A predicate that throws is treated as false.
    /// </summary>
    internal bool CanExecute(TParam parameter)
    {
        if (IsDisposed) return false;
        if (_predicate is null) return true;
        try { return _predicate(parameter) && !IsDisposed; }
        catch { return false; }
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
