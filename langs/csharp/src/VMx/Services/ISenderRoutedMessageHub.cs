using VMx.Messages;

namespace VMx.Services;

/// <summary>
/// The sender-keyed route of a library hub (spec/03-messages.md §3.7). Only
/// <see cref="MessageHub"/> implements it. <see cref="MessageHubExtensions.MessagesFrom"/>
/// uses the route when the hub has it and filters <see cref="IMessageHub.Messages"/>
/// when it does not, so a custom <see cref="IMessageHub"/> needs no change.
/// </summary>
internal interface ISenderRoutedMessageHub
{
    /// <summary>
    /// Returns the messages whose sender has <paramref name="identity"/> as its
    /// canonical identity, matched by reference.
    /// </summary>
    /// <param name="identity">The canonical sender identity, resolved by the caller.</param>
    IObservable<IMessage> MessagesFrom(object identity);
}
