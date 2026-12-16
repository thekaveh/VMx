using System.Windows.Input;
using VMx.Internal;

namespace VMx.Commands;

/// <summary>
/// Aggregates N inner <see cref="ICommand"/> instances. See spec/04-commands.md
/// §Decorators and ADR-0012.
///
/// <list type="bullet">
/// <item><c>CanExecute</c> returns true iff at least one inner returns true.</item>
/// <item><c>Execute</c> invokes every inner whose <c>CanExecute</c> is true.</item>
/// <item><c>CanExecuteChanged</c> fires when any inner's CanExecuteChanged fires.</item>
/// </list>
/// </summary>
public sealed class CompositeCommand : ICommand, IReasonedCommand, IDisposable
{
    private readonly ICommand[] _inner;
    private readonly List<EventHandler> _innerHandlers = new();
    private int _disposed;

    /// <summary>Creates a new <see cref="CompositeCommand"/> over the given inner commands.</summary>
    public CompositeCommand(params ICommand[] inner)
        : this((IReadOnlyList<ICommand>)inner)
    {
    }

    /// <summary>Creates a new <see cref="CompositeCommand"/> over the given inner commands.</summary>
    public CompositeCommand(IReadOnlyList<ICommand> inner)
    {
        ThrowHelper.ThrowIfNull(inner, nameof(inner));
        // Copy, so later changes to the caller's list cannot desynchronise
        // execution and unsubscription, and validate before subscribing.
        var commands = inner.ToArray();
        if (Array.IndexOf(commands, null) >= 0)
            throw new ArgumentException("Inner commands must not be null.", nameof(inner));
        _inner = commands;
        foreach (var c in _inner)
        {
            EventHandler handler = (sender, args) =>
                FanOut.Raise(CanExecuteChanged, h => h(this, args))?.Throw();
            _innerHandlers.Add(handler);
            c.CanExecuteChanged += handler;
        }
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged;

    private bool IsDisposed => Volatile.Read(ref _disposed) != 0;

    /// <inheritdoc/>
    public bool CanExecute(object? parameter)
    {
        if (IsDisposed) return false;
        foreach (var c in _inner)
            if (c.CanExecute(parameter))
                return !IsDisposed;
        return false;
    }

    /// <summary>
    /// Returns the first non-null reason of the inner commands, in child order, while
    /// <see cref="CanExecute"/> is false, and null otherwise (spec/04 §8.1, ADR-0331). Returns
    /// null when the composite is disposed, before it reads any inner command.
    /// </summary>
    /// <param name="parameter">The parameter that each inner command's reason receives, as
    /// <see cref="CanExecute"/> passes it to each inner command.</param>
    public string? BlockedReason(object? parameter)
    {
        if (IsDisposed) return null;
        // An inner predicate may dispose the composite during CanExecute.
        if (CanExecute(parameter) || IsDisposed) return null;
        foreach (var c in _inner)
        {
            var reason = (c as IReasonedCommand)?.BlockedReason(parameter);
            // An inner reason function may dispose the composite: read no later child then.
            if (IsDisposed) return null;
            if (reason is not null) return reason;
        }
        return null;
    }

    /// <inheritdoc/>
    public void Execute(object? parameter)
    {
        // A child's predicate or action may dispose the composite; no later
        // child runs once disposal is observed (spec §8.4, ADR-0134).
        foreach (var c in _inner)
        {
            if (IsDisposed) return;
            if (c.CanExecute(parameter) && !IsDisposed)
                c.Execute(parameter);
        }
    }

    /// <summary>
    /// Makes the composite inert, unsubscribes from inner <c>CanExecuteChanged</c>
    /// events, and raises this composite's <see cref="CanExecuteChanged"/> once
    /// (spec §8.4, ADR-0134). Idempotent. The inner commands stay owned by
    /// their creator, and their own handlers receive nothing. Every handler
    /// runs; the first failure is rethrown.
    /// </summary>
    public void Dispose()
    {
        if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
        for (var i = 0; i < _inner.Length; i++)
            _inner[i].CanExecuteChanged -= _innerHandlers[i];
        FanOut.Raise(CanExecuteChanged, handler => handler(this, EventArgs.Empty))?.Throw();
    }
}
