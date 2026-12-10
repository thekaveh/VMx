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
    private readonly IReadOnlyList<IObservable<Unit>> _triggers;

    /// <summary>Creates an empty builder.</summary>
    [Obsolete("Use RelayCommand.Builder(). The public constructor is removed in the next major version (#1586).")]
    public RelayCommandBuilder()
        : this(null, null, Array.Empty<IObservable<Unit>>())
    {
    }

    // The static Builder() entry point uses this, not the obsolete public constructor.
    internal static RelayCommandBuilder CreateEmpty() => new(null, null, Array.Empty<IObservable<Unit>>());

    private RelayCommandBuilder(
        Action? task,
        Func<bool>? predicate,
        IReadOnlyList<IObservable<Unit>> triggers)
    {
        _task = task;
        _predicate = predicate;
        _triggers = triggers;
    }

    /// <summary>Sets the action and returns a new builder.</summary>
    public RelayCommandBuilder Task(Action task) => new(task, _predicate, _triggers);

    /// <summary>Sets the predicate and returns a new builder.</summary>
    public RelayCommandBuilder Predicate(Func<bool> predicate) => new(_task, predicate, _triggers);

    /// <summary>Adds one trigger and returns a new builder.</summary>
    public RelayCommandBuilder Triggers(IObservable<Unit> trigger) =>
        new(_task, _predicate, _triggers.Append(trigger).ToArray());

    /// <summary>Builds a concrete relay command.</summary>
    public RelayCommand Build() => new(_task, _predicate, _triggers);

    ICommandBuilder ICommandBuilder.Task(Action task) => Task(task);
    ICommandBuilder ICommandBuilder.Predicate(Func<bool> predicate) => Predicate(predicate);
    ICommandBuilder ICommandBuilder.Triggers(IObservable<Unit> trigger) => Triggers(trigger);
    System.Windows.Input.ICommand ICommandBuilder.Build() => Build();
}
