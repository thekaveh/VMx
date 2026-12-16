using System.Windows.Input;

namespace VMx.Commands;

/// <summary>
/// An <see cref="ICommand"/> that also reports why it is blocked.
///
/// Spec: spec/04-commands.md §5.1, ADR-0330.
/// - A non-null reason always means <see cref="ICommand.CanExecute"/> is false; a null
///   reason says nothing.
/// - Consumers re-read the reason on <see cref="ICommand.CanExecuteChanged"/>, the only
///   notification. The text is application-supplied: VMx never formats or localizes it
///   (ADR-0019).
/// </summary>
public interface IReasonedCommand : ICommand
{
    /// <summary>
    /// Returns the application text that explains why the command is blocked, or null when
    /// no reason applies. Returns null while the command is disposed or in flight.
    /// </summary>
    /// <param name="parameter">The parameter of a parameterized command; ignored otherwise.</param>
    string? BlockedReason(object? parameter);
}

/// <summary>
/// A parameterized <see cref="IReasonedCommand"/> whose reason function receives a typed
/// parameter.
/// </summary>
/// <typeparam name="T">The parameter type that the reason function receives.</typeparam>
public interface IReasonedCommand<T> : IReasonedCommand
{
    /// <summary>
    /// Returns the application text that explains why the command is blocked for
    /// <paramref name="parameter"/>, or null when no reason applies.
    /// </summary>
    /// <param name="parameter">The parameter that the reason function receives.</param>
    string? BlockedReason(T parameter);
}
