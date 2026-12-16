using System.Reactive;

namespace VMx.Commands;

/// <summary>
/// Built-in immutable builder for <see cref="RelayCommand{T}"/> with a concrete
/// build result and source-compatible explicit <see cref="ICommandBuilder{T}"/> members.
/// </summary>
public sealed class RelayCommandBuilder<T> : ICommandBuilder<T>
{
    private readonly Action<T>? _task;
    private readonly Func<T, bool>? _predicate;
    private readonly Func<T, string?>? _blockedReason;
    private readonly IReadOnlyList<IObservable<Unit>> _triggers;

    /// <summary>Creates an empty builder.</summary>
    [Obsolete("Use RelayCommand<T>.Builder(). The public constructor is removed in the next major version (#1586).")]
    public RelayCommandBuilder()
        : this(null, null, null, Array.Empty<IObservable<Unit>>())
    {
    }

    // The static Builder() entry point uses this, not the obsolete public constructor.
    internal static RelayCommandBuilder<T> CreateEmpty() => new(null, null, null, Array.Empty<IObservable<Unit>>());

    private RelayCommandBuilder(
        Action<T>? task,
        Func<T, bool>? predicate,
        Func<T, string?>? blockedReason,
        IReadOnlyList<IObservable<Unit>> triggers)
    {
        _task = task;
        _predicate = predicate;
        _blockedReason = blockedReason;
        _triggers = triggers;
    }

    /// <summary>Sets the action and returns a new builder.</summary>
    public RelayCommandBuilder<T> Task(Action<T> task) => new(task, _predicate, _blockedReason, _triggers);

    /// <summary>Sets the predicate and returns a new builder.</summary>
    public RelayCommandBuilder<T> Predicate(Func<T, bool> predicate) => new(_task, predicate, _blockedReason, _triggers);

    /// <summary>
    /// Sets the reason function, which receives the same parameter as the predicate, and
    /// returns a new builder. A non-null result makes <c>CanExecute</c> false and is returned
    /// by <c>BlockedReason(parameter)</c> (spec/04 §5.1, ADR-0330).
    /// </summary>
    public RelayCommandBuilder<T> BlockedReason(Func<T, string?> blockedReason) =>
        new(_task, _predicate, blockedReason, _triggers);

    /// <summary>Adds one trigger and returns a new builder.</summary>
    public RelayCommandBuilder<T> Triggers(IObservable<Unit> trigger) =>
        new(_task, _predicate, _blockedReason, _triggers.Append(trigger).ToArray());

    /// <summary>Builds a concrete parameterized relay command.</summary>
    public RelayCommand<T> Build() => new(_task, _predicate, _blockedReason, _triggers);

    ICommandBuilder<T> ICommandBuilder<T>.Task(Action<T> task) => Task(task);
    ICommandBuilder<T> ICommandBuilder<T>.Predicate(Func<T, bool> predicate) => Predicate(predicate);
    ICommandBuilder<T> ICommandBuilder<T>.Triggers(IObservable<Unit> trigger) => Triggers(trigger);
    System.Windows.Input.ICommand ICommandBuilder<T>.Build() => Build();
}
