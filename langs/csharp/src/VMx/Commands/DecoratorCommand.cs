using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// Wraps a single inner <see cref="ICommand"/> with optional pre/post actions and
/// an optional extra can-execute predicate. See spec/04-commands.md §Decorators
/// and ADR-0012.
/// </summary>
/// <remarks>
/// With tracked predicates on, the extra predicate runs in the decorator's own
/// frame and raises the decorator when a node that it read changes. The inner
/// command is evaluated untracked, because the decorator forwards its raises.
/// </remarks>
public sealed class DecoratorCommand : ICommand, IReasonedCommand, IDisposable
{
    private readonly ICommand _inner;
    private readonly Action? _preExecute;
    private readonly Action? _postExecute;
    private readonly Func<bool>? _extraPredicate;
    private readonly ForwardedChangeEvent _changes;
    private int _disposed;

    /// <summary>Creates a new <see cref="DecoratorCommand"/>.</summary>
    public DecoratorCommand(
        ICommand inner,
        Action? preExecute = null,
        Action? postExecute = null,
        Func<bool>? extraPredicate = null)
    {
        _inner = inner ?? throw new ArgumentNullException(nameof(inner));
        _preExecute = preExecute;
        _postExecute = postExecute;
        _extraPredicate = extraPredicate;
        _changes = new ForwardedChangeEvent(this, new ICommand[] { _inner });
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged
    {
        add => _changes.Add(value);
        remove => _changes.Remove(value);
    }

    private bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    /// <inheritdoc/>
    public bool CanExecute(object? parameter)
    {
        _changes.RecordRaise();
        if (IsDisposed || !ReadInner(parameter, static (inner, value) => inner.CanExecute(value))) return false;
        if (_extraPredicate is null) return !IsDisposed;
        // The extra predicate may dispose the decorator.
        return _changes.Check(_extraPredicate) && !IsDisposed;
    }

    // The decorator forwards the raises of the inner command, so a frame that
    // reads the decorator records no read of the inner command (R10.8).
    private T ReadInner<T>(object? parameter, Func<ICommand, object?, T> read)
        => ReactiveGraph.TrackedPredicates
            ? ReactiveGraph.Untracked((Inner: _inner, Parameter: parameter, Read: read), static s => s.Read(s.Inner, s.Parameter))
            : read(_inner, parameter);

    /// <summary>
    /// Returns the inner command's blocked reason for <paramref name="parameter"/>, or null when
    /// the decorator is disposed (it reads no inner command then) or the inner command reports
    /// none. The extra predicate gives no reason (spec/04 §8.2, ADR-0331).
    /// </summary>
    /// <param name="parameter">The parameter that the inner command's reason receives.</param>
    public string? BlockedReason(object? parameter)
    {
        _changes.RecordRaise();
        if (IsDisposed) return null;
        var reason = ReadInner(parameter, static (inner, value) => (inner as IReasonedCommand)?.BlockedReason(value));
        // The inner reason function may dispose the decorator.
        return IsDisposed ? null : reason;
    }

    /// <inheritdoc/>
    public void Execute(object? parameter)
        => ReactiveGraph.CommandOperation("Execute()", (Self: this, Parameter: parameter), static s => s.Self.Run(s.Parameter));

    private void Run(object? parameter)
    {
        if (!CanExecute(parameter)) return;
        _preExecute?.Invoke();
        ExceptionDispatchInfo? innerFailure = null;
        try
        {
            // The pre-action may dispose the decorator: skip the inner command but
            // keep the admitted pre/post pair balanced (spec §8.4, ADR-0134).
            if (!IsDisposed) _inner.Execute(parameter);
        }
        catch (Exception ex)
        {
            innerFailure = ExceptionDispatchInfo.Capture(ex);
        }
        // postExecute runs once on every exit path, so that a "busy" flag set in
        // preExecute always gets cleared; the inner failure wins (spec §8.4).
        try
        {
            _postExecute?.Invoke();
        }
        catch (Exception) when (innerFailure is not null)
        {
            // Discarded: the inner failure propagates instead.
        }
        innerFailure?.Throw();
    }

    /// <summary>
    /// Makes the decorator inert, detaches from the inner command's
    /// <c>CanExecuteChanged</c> if attached, and raises this decorator's
    /// <see cref="CanExecuteChanged"/> once (spec §8.4, ADR-0134). Idempotent.
    /// The inner command stays owned by its creator, and its own handlers
    /// receive nothing. Every handler runs; the first failure is rethrown.
    /// </summary>
    public void Dispose() => ReactiveGraph.CommandOperation(null, this, static self =>
    {
        if (Interlocked.Exchange(ref self._disposed, 1) != 0) return;
        self._changes.RaiseFinal(self._changes.Close());
    });
}
