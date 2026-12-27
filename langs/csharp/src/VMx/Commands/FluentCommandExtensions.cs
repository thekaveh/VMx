using System.Reactive;
using System.Reactive.Linq;
using System.Windows.Input;
using VMx.Dialogs;

namespace VMx.Commands;

/// <summary>
/// Ergonomic fluent extension methods over <see cref="ICommand"/>.
/// These are pure syntactic shortcuts over the explicit decorator constructors —
/// they add no new behaviour. See spec/04-commands.md §9 and ADR-0027.
///
/// <para>
/// Each wrapper created here is <see cref="IDisposable"/> and owned by the
/// caller. A wrapper attaches to its inner command only while its own
/// <c>CanExecuteChanged</c> has a handler, so an undisposed wrapper does not leak.
/// Dispose it to make it inert and notify bound controls. The return type is
/// <see cref="ICommand"/> for ergonomic chaining, which hides that disposability.
/// <see cref="WithParameter"/> returns a relay command that attaches when it is
/// built, so dispose it too. To dispose a whole chain in one call, pass a
/// <c>track</c> collection (e.g. a
/// <see cref="System.Reactive.Disposables.CompositeDisposable"/>) that registers
/// each wrapper it receives.
/// </para>
/// </summary>
public static class FluentCommandExtensions
{
    /// <summary>
    /// Returns a <see cref="ConfirmationDecoratorCommand"/> that gates execution
    /// of <paramref name="command"/> on the supplied async <paramref name="confirm"/>
    /// delegate. Equivalent to <c>new ConfirmationDecoratorCommand(command, confirm)</c>.
    /// </summary>
    public static ICommand Confirm(
        this ICommand command,
        Func<Task<bool>> confirm,
        ICollection<IDisposable>? track = null)
        => Tracked(new ConfirmationDecoratorCommand(command, confirm), track);

    /// <summary>
    /// Returns a <see cref="ConfirmationDecoratorCommand"/> that gates execution
    /// of <paramref name="command"/> on <see cref="IDialogService.Confirm(string, string?)"/>
    /// called with <paramref name="prompt"/>.
    /// Equivalent to <c>command.Confirm(() => dialogService.Confirm(prompt))</c>.
    /// </summary>
    public static ICommand Confirm(
        this ICommand command,
        IDialogService dialogService,
        string prompt,
        ICollection<IDisposable>? track = null)
        => command.Confirm(() => dialogService.Confirm(prompt), track);

    /// <summary>
    /// Returns a <see cref="CompositeCommand"/> where <paramref name="other"/> executes
    /// <em>before</em> <paramref name="command"/>.
    /// Equivalent to <c>new CompositeCommand(other, command)</c>.
    /// </summary>
    public static ICommand PrecedeWith(
        this ICommand command,
        ICommand other,
        ICollection<IDisposable>? track = null)
        => Tracked(new CompositeCommand(other, command), track);

    /// <summary>
    /// Returns a <see cref="CompositeCommand"/> where <paramref name="other"/> executes
    /// <em>after</em> <paramref name="command"/>.
    /// Equivalent to <c>new CompositeCommand(command, other)</c>.
    /// </summary>
    public static ICommand SucceedWith(
        this ICommand command,
        ICommand other,
        ICollection<IDisposable>? track = null)
        => Tracked(new CompositeCommand(command, other), track);

    /// <summary>
    /// Returns a <see cref="DecoratorCommand"/> wrapping <paramref name="command"/> with
    /// an optional extra can-execute <paramref name="predicate"/> and optional
    /// <paramref name="pre"/>/<paramref name="post"/> hooks.
    /// Passing all nulls yields a semantically transparent decorator.
    /// Equivalent to <c>new DecoratorCommand(command, pre, post, predicate)</c>.
    /// </summary>
    public static ICommand WrapWith(
        this ICommand command,
        Func<bool>? predicate = null,
        Action? pre = null,
        Action? post = null,
        ICollection<IDisposable>? track = null)
        => Tracked(
            new DecoratorCommand(command, preExecute: pre, postExecute: post, extraPredicate: predicate),
            track);

    /// <summary>
    /// Returns a relay command that runs <paramref name="command"/> with the value
    /// that <paramref name="parameter"/> returns at each call (spec/04-commands.md §9.5,
    /// ADR-0329). Disposing the result does not dispose <paramref name="command"/>.
    /// </summary>
    public static ICommand WithParameter<T>(
        this RelayCommand<T> command,
        Func<T> parameter,
        ICollection<IDisposable>? track = null)
    {
        var changes = Observable
            .FromEventPattern<EventHandler, EventArgs>(
                handler => command.CanExecuteChanged += handler,
                handler => command.CanExecuteChanged -= handler)
            .Select(_ => Unit.Default);
        return Tracked(
            RelayCommand.Builder()
                .UntrackedPredicate()
                .Predicate(() => command.CanExecute(parameter()))
                .Task(() => command.Execute(parameter()))
                .Triggers(changes)
                .Build(),
            track);
    }

    /// <summary>
    /// Registers <paramref name="decorator"/> into <paramref name="track"/> (when
    /// supplied) so the caller can dispose every chained intermediate at once,
    /// then returns it as an <see cref="ICommand"/>.
    /// </summary>
    private static T Tracked<T>(T decorator, ICollection<IDisposable>? track)
        where T : ICommand, IDisposable
    {
        track?.Add(decorator);
        return decorator;
    }
}
