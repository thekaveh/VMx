using System.Reactive;

namespace VMx.Commands;

/// <summary>
/// Built-in immutable builder for <see cref="RelayCommand"/>. Its concrete
/// <see cref="Build"/> return preserves access to relay-specific capabilities while
/// explicit interface members retain the existing <see cref="ICommandBuilder"/> contract.
/// </summary>
public sealed class RelayCommandBuilder : ICommandBuilder
{
    private readonly Action? _task;
    private readonly Func<bool>? _predicate;
    private readonly Func<string?>? _blockedReason;
    private readonly IReadOnlyList<IObservable<Unit>> _triggers;
    private readonly bool _untrackedPredicate;

    /// <summary>Creates an empty builder.</summary>
    [Obsolete("Use RelayCommand.Builder(). The public constructor is removed in the next major version (#1586).")]
    public RelayCommandBuilder()
        : this(null, null, null, Array.Empty<IObservable<Unit>>(), false)
    {
    }

    // The static Builder() entry point uses this, not the obsolete public constructor.
    internal static RelayCommandBuilder CreateEmpty() => new(null, null, null, Array.Empty<IObservable<Unit>>(), false);

    private RelayCommandBuilder(
        Action? task,
        Func<bool>? predicate,
        Func<string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers,
        bool untrackedPredicate)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        _triggers = triggers;
        _untrackedPredicate = untrackedPredicate;
    }

    /// <summary>Sets the action and returns a new builder.</summary>
    public RelayCommandBuilder Task(Action task) => new(task, _predicate, _blockedReason, _triggers, _untrackedPredicate);

    /// <summary>Sets the predicate and returns a new builder.</summary>
    public RelayCommandBuilder Predicate(Func<bool> predicate) => new(_task, predicate, _blockedReason, _triggers, _untrackedPredicate);

    /// <summary>
    /// Sets the reason function and returns a new builder. A non-null result makes
    /// <c>CanExecute</c> false and is returned by <c>BlockedReason()</c> (spec/04 §5.1, ADR-0330).
    /// </summary>
    public RelayCommandBuilder BlockedReason(Func<string?> blockedReason) =>
        new(_task, _predicate, blockedReason, _triggers, _untrackedPredicate);

    /// <summary>Adds one trigger and returns a new builder.</summary>
    public RelayCommandBuilder Triggers(IObservable<Unit> trigger) =>
        new(_task, _predicate, _blockedReason, _triggers.Append(trigger).ToArray(), _untrackedPredicate);

    /// <summary>
    /// Returns a new builder whose command runs its predicate untracked and keeps
    /// no dependency set: a command that a VMx library class builds for itself
    /// (R10.10). Its raises stay the ones that its chapter names.
    /// </summary>
    internal RelayCommandBuilder UntrackedPredicate() =>
        new(_task, _predicate, _blockedReason, _triggers, untrackedPredicate: true);

    /// <summary>Builds a concrete relay command.</summary>
    public RelayCommand Build() => new(_task, _predicate, _blockedReason, _triggers, _untrackedPredicate);

    ICommandBuilder ICommandBuilder.Task(Action task) => Task(task);
    ICommandBuilder ICommandBuilder.Predicate(Func<bool> predicate) => Predicate(predicate);
    ICommandBuilder ICommandBuilder.Triggers(IObservable<Unit> trigger) => Triggers(trigger);
    System.Windows.Input.ICommand ICommandBuilder.Build() => Build();
}
