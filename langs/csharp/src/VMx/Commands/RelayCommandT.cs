using System.Reactive;
using System.Windows.Input;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// Parameterized <see cref="ICommand"/> implementation whose task and predicate
/// receive a typed parameter.
///
/// Spec: spec/04-commands.md (same rules as <see cref="RelayCommand"/>, parameterized by T).
/// - Parameter that is not a T → CanExecute returns false and Execute is a no-op.
///   A <see langword="null"/> is a T only when T is a <see cref="Nullable{T}"/> value
///   type, such as <c>int?</c>; the delegates then receive <see langword="null"/>.
///   For any other T, including a reference type written <c>string?</c>, a
///   <see langword="null"/> is rejected, because a nullable reference annotation does
///   not exist at run time (ADR-0312; ADR-0009 §2.41). The command never fabricates a
///   <c>default(T)</c> to hand to the user's delegate.
/// - Predicate null → CanExecute returns true for any T-typed parameter.
/// - Task null → Execute is a no-op (no exception raised).
/// - Execute is GATED on CanExecute: if CanExecute(parameter) returns false, Execute
///   returns immediately without invoking the task.
/// - Predicate that throws → treated as false (exception does NOT propagate).
/// - Reason function (spec/04 §5.1, ADR-0330) receives the same typed parameter as the predicate.
///   A non-null reason makes CanExecute false; a reason function that throws is treated as a
///   throwing predicate.
/// - Task that throws → exception propagates to the caller of Execute.
/// - Trigger emissions fire CanExecuteChanged.
/// - RaiseCanExecuteChanged emits one imperative re-evaluation notification.
/// - Disposed commands are inert: CanExecute returns false and Execute is a no-op.
/// - Builder is IMMUTABLE (BLD-001): every setter returns a NEW builder instance.
/// - Triggers are additive: multiple .Triggers(...) calls combine into the trigger set.
/// </summary>
/// <typeparam name="T">The parameter type threaded through Execute and CanExecute.</typeparam>
public sealed class RelayCommand<T> : ICommand, IReasonedCommand<T>, IDisposable
{
    private readonly RelayCore<T> _core;
    // A null is a real value of T only for a Nullable<V> type argument (ADR-0312).
    private static readonly bool AcceptsNull = Nullable.GetUnderlyingType(typeof(T)) is not null;

    internal RelayCommand(
        Action<T>? task,
        Func<T, bool>? predicate,
        Func<T, string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers,
        bool untrackedPredicate)
    {
        _core = new RelayCore<T>(
            task,
            predicate,
            blockedReason,
            triggers,
            () => FanOut.Raise(CanExecuteChanged, handler => handler(this, EventArgs.Empty)),
            untrackedPredicate ? PredicateTracking.Untracked : PredicateTracking.Union);
    }

    /// <inheritdoc/>
    public event EventHandler? CanExecuteChanged;

    /// <summary>
    /// Notifies subscribers that <see cref="CanExecute"/> may have changed without
    /// evaluating the predicate or invoking the task. A no-op after disposal.
    /// Every handler runs, even when an earlier one throws; the first failure
    /// is then rethrown (spec/03 §3.6, ADR-0191).
    /// </summary>
    public void RaiseCanExecuteChanged() => _core.Raise();

    /// <summary>
    /// Returns false when <paramref name="parameter"/> is not a T (a non-T command
    /// cannot act on a foreign parameter). Otherwise returns true when no predicate or reason
    /// function is configured, or when the predicate holds for the typed parameter and the
    /// reason function returns null. A predicate or reason function that throws is treated as
    /// false (defensive).
    /// </summary>
    public bool CanExecute(object? parameter) => TryGetParameter(parameter, out T typed) && _core.CanExecute(typed);

    /// <summary>
    /// Returns the application text that explains why the command is blocked for
    /// <paramref name="parameter"/>, or null when no reason applies. A non-null reason makes
    /// <see cref="CanExecute"/> false. Returns null when no reason function is configured, when
    /// the command is disposed (the function is not called), or when the function throws.
    /// </summary>
    /// <param name="parameter">The parameter that the reason function receives.</param>
    public string? BlockedReason(T parameter) => _core.BlockedReason(parameter);

    // A parameter that is not a T has no reason; CanExecute is already false for it.
    string? IReasonedCommand.BlockedReason(object? parameter) =>
        TryGetParameter(parameter, out T typed) ? _core.BlockedReason(typed) : null;

    /// <summary>
    /// Invokes the configured task with the typed parameter if (and only if) CanExecute
    /// returns true. If <paramref name="parameter"/> is not a T, or no task was configured,
    /// Execute is a no-op.
    /// </summary>
    public void Execute(object? parameter)
    {
        if (TryGetParameter(parameter, out T typed)) _core.Execute(typed);
    }

    // Returns true when parameter is a T. A null is a T only when AcceptsNull holds.
    private static bool TryGetParameter(object? parameter, out T typed)
    {
        if (parameter is T value)
        {
            typed = value;
            return true;
        }
        typed = default!;
        return parameter is null && AcceptsNull;
    }

    /// <summary>Disposes all trigger subscriptions.</summary>
    public void Dispose() => _core.Dispose();

    /// <summary>Returns a new immutable builder for <see cref="RelayCommand{T}"/>.</summary>
    public static RelayCommandBuilder<T> Builder() => RelayCommandBuilder<T>.CreateEmpty();

    internal bool IsDisposed => _core.IsDisposed;

    /// <summary>The part of the command that tracks its predicate (R10.2).</summary>
    internal ITrackedCommand Tracking => _core;
}
