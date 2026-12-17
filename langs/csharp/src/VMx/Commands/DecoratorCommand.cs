using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Internal;

namespace VMx.Commands;

/// <summary>
/// Wraps a single inner <see cref="ICommand"/> with optional pre/post actions and
/// an optional extra can-execute predicate. See spec/04-commands.md §Decorators
/// and ADR-0012.
/// </summary>
public sealed class DecoratorCommand : ICommand, IReasonedCommand, IDisposable
{
    private readonly ICommand _inner;
    private readonly Action? _preExecute;
    private readonly Action? _postExecute;
    private readonly Func<bool>? _extraPredicate;
    private readonly EventHandler _innerHandler;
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
        _innerHandler = (sender, args) =>
            FanOut.Raise(CanExecuteChanged, handler => handler(this, args))?.Throw();
        _inner.CanExecuteChanged += _innerHandler;
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged;

    private bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    /// <inheritdoc/>
    public bool CanExecute(object? parameter)
    {
        if (IsDisposed || !_inner.CanExecute(parameter)) return false;
        if (_extraPredicate is null) return !IsDisposed;
        bool allowed;
        try { allowed = _extraPredicate(); }
        catch { return false; }
        // The extra predicate may dispose the decorator.
        return allowed && !IsDisposed;
    }

    /// <summary>
    /// Returns the inner command's blocked reason for <paramref name="parameter"/>, or null when
    /// the decorator is disposed (it reads no inner command then) or the inner command reports
    /// none. The extra predicate gives no reason (spec/04 §8.2, ADR-0331).
    /// </summary>
    /// <param name="parameter">The parameter that the inner command's reason receives.</param>
    public string? BlockedReason(object? parameter)
    {
        if (IsDisposed) return null;
        var reason = (_inner as IReasonedCommand)?.BlockedReason(parameter);
        // The inner reason function may dispose the decorator.
        return IsDisposed ? null : reason;
    }

    /// <inheritdoc/>
    public void Execute(object? parameter)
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
    /// Makes the decorator inert, unsubscribes from the inner command's
    /// <c>CanExecuteChanged</c>, and raises this decorator's
    /// <see cref="CanExecuteChanged"/> once (spec §8.4, ADR-0134). Idempotent.
    /// The inner command stays owned by its creator, and its own handlers
    /// receive nothing. Every handler runs; the first failure is rethrown.
    /// </summary>
    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        _inner.CanExecuteChanged -= _innerHandler;
        FanOut.Raise(CanExecuteChanged, handler => handler(this, EventArgs.Empty))?.Throw();
    }
}
