using VMx.Commands;
using VMx.Components;
using VMx.Internal;

namespace VMx.Reactive;

/// <summary>
/// The helpers that create a command and own it in one call (R10.1): the
/// command is built through its builder and registered with <c>Own()</c>, so
/// the disposal of the view-model disposes it (R10.9). A helper runs untracked,
/// and it throws <see cref="ReactiveWriteException"/> inside an evaluation
/// frame before it changes anything (R5.7, R16.7).
/// </summary>
internal static class ReactiveCommands
{
    /// <summary>A <see cref="RelayCommand"/> that <paramref name="owner"/> owns.</summary>
    internal static RelayCommand Relay(
        ComponentVMBase owner, Action task, Func<bool>? canExecute, CommandOptions? options)
    {
        ReactiveGraph.AssertWritable("Command()");
        ThrowHelper.ThrowIfNull(task, nameof(task));
        return ReactiveGraph.Untracked(() =>
        {
            var builder = RelayCommand.Builder().Task(task);
            if (canExecute is not null) builder = builder.Predicate(canExecute);
            foreach (var trigger in Triggers(options)) builder = builder.Triggers(trigger);
            var command = builder.Build();
            return Own(owner, command, command.Tracking, canExecute is not null);
        });
    }

    /// <summary>A <see cref="RelayCommand{T}"/> that <paramref name="owner"/> owns.</summary>
    internal static RelayCommand<T> RelayOf<T>(
        ComponentVMBase owner, Action<T> task, Func<T, bool>? canExecute, CommandOptions? options)
    {
        ReactiveGraph.AssertWritable("CommandOf()");
        ThrowHelper.ThrowIfNull(task, nameof(task));
        return ReactiveGraph.Untracked(() =>
        {
            var builder = RelayCommand<T>.Builder().Task(task);
            if (canExecute is not null) builder = builder.Predicate(canExecute);
            foreach (var trigger in Triggers(options)) builder = builder.Triggers(trigger);
            var command = builder.Build();
            return Own(owner, command, command.Tracking, canExecute is not null);
        });
    }

    /// <summary>An <see cref="AsyncRelayCommand"/> that <paramref name="owner"/> owns.</summary>
    internal static AsyncRelayCommand Async(
        ComponentVMBase owner, Func<CancellationToken, Task> task, Func<bool>? canExecute, AsyncCommandOptions? options)
    {
        ReactiveGraph.AssertWritable("AsyncCommand()");
        ThrowHelper.ThrowIfNull(task, nameof(task));
        return ReactiveGraph.Untracked(() =>
        {
            var builder = AsyncRelayCommand.Builder().Task(task).ThrowOnCancel(options?.ThrowOnCancel ?? false);
            if (canExecute is not null) builder = builder.Predicate(canExecute);
            foreach (var trigger in Triggers(options)) builder = builder.Triggers(trigger);
            var command = builder.Build();
            return Own(owner, command, command, canExecute is not null);
        });
    }

    private static IReadOnlyList<IObservable<System.Reactive.Unit>> Triggers(CommandOptions? options)
        => options?.Triggers ?? Array.Empty<IObservable<System.Reactive.Unit>>();

    /// <summary>
    /// Registers <paramref name="command"/> with <c>Own()</c>. With tracked
    /// predicates on, the frame of its predicate takes <paramref name="owner"/>
    /// as its owner: its queued raises are dropped once the owner published
    /// Disposed (R9.2), and the owner's graph release releases it (R10.9).
    /// </summary>
    private static TCommand Own<TCommand>(
        ComponentVMBase owner, TCommand command, ITrackedCommand tracked, bool hasPredicate)
        where TCommand : IDisposable
    {
        if (hasPredicate && ReactiveGraph.TrackedPredicates && tracked.Frame(owner) is { } frame)
            ((IReactiveHost)owner).EnsureRegistry().KeepCommandFrame(frame);
        return owner.OwnForAlias(command);
    }
}
