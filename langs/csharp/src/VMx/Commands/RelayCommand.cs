using System.Reactive;
using System.Windows.Input;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.Commands;

/// <summary>
/// Non-parameterized <see cref="ICommand"/> implementation.
///
/// Spec: spec/04-commands.md
/// - Predicate null → CanExecute returns true unconditionally.
/// - Task null → Execute is a no-op (no exception raised).
/// - Execute is GATED on CanExecute: if CanExecute() returns false, Execute returns immediately
///   without invoking the task (matches fixture row "predicate-false").
/// - Predicate that throws → treated as false (exception does NOT propagate).
/// - Reason function (spec/04 §5.1, ADR-0330): a non-null reason makes CanExecute false and
///   BlockedReason() returns it; a reason function that throws is treated as a throwing predicate.
/// - Task that throws → exception propagates to the caller of Execute.
/// - Trigger emissions fire CanExecuteChanged.
/// - RaiseCanExecuteChanged emits one imperative re-evaluation notification.
/// - Disposed commands are inert: CanExecute returns false and Execute is a no-op.
/// - Builder is IMMUTABLE (BLD-001): every setter returns a NEW builder instance.
/// - Triggers are additive: multiple .Triggers(...) calls combine into the trigger set.
/// </summary>
public sealed class RelayCommand : ICommand, IReasonedCommand, IDisposable
{
    private readonly RelayCore<Unit> _core;

    internal RelayCommand(
        Action? task,
        Func<bool>? predicate,
        Func<string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers,
        bool untrackedPredicate)
    {
        _core = new RelayCore<Unit>(
            task is null ? null : _ => task(),
            predicate is null ? null : _ => predicate(),
            blockedReason is null ? null : _ => blockedReason(),
            triggers,
            () => FanOut.Raise(CanExecuteChanged, handler => handler(this, EventArgs.Empty)),
            untrackedPredicate ? PredicateTracking.Untracked : PredicateTracking.Tracked);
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
    /// Returns true if no predicate or reason function is configured. Otherwise returns true
    /// only when the predicate holds and the reason function returns null. If either throws,
    /// returns false (defensive — exception does not propagate).
    /// </summary>
    public bool CanExecute(object? parameter) => _core.CanExecute(Unit.Default);

    /// <summary>
    /// Returns the application text that explains why the command is blocked, or null when no
    /// reason applies. A non-null reason makes <see cref="CanExecute"/> false. Returns null when no
    /// reason function is configured, when the command is disposed (the function is not called),
    /// or when the function throws.
    /// </summary>
    public string? BlockedReason() => _core.BlockedReason(Unit.Default);

    string? IReasonedCommand.BlockedReason(object? parameter) => BlockedReason();

    /// <summary>
    /// Invokes the configured task if (and only if) CanExecute() returns true.
    /// If no task was configured, Execute is a no-op.
    /// </summary>
    public void Execute(object? parameter) => _core.Execute(Unit.Default);

    /// <summary>Disposes all trigger subscriptions.</summary>
    public void Dispose() => _core.Dispose();

    /// <summary>Returns a new immutable builder for <see cref="RelayCommand"/>.</summary>
    public static RelayCommandBuilder Builder() => RelayCommandBuilder.CreateEmpty();

    internal bool IsDisposed => _core.IsDisposed;

    /// <summary>The part of the command that tracks its predicate (R10.2).</summary>
    internal ITrackedCommand Tracking => _core;
}
