using System.Reactive.Linq;
using VMx.Internal;
using VMx.Messages;
using VMx.Reactive;

namespace VMx.Services;

/// <summary>
/// Ergonomic typed helpers over <see cref="IMessageHub"/> (spec/03-messages.md §7).
/// </summary>
public static class MessageHubExtensions
{
    /// <summary>
    /// Returns the stream of <see cref="IPropertyChangedMessage{TSender}"/> events
    /// published to <paramref name="hub"/> by <paramref name="sender"/> for the
    /// property named <paramref name="propertyName"/>.
    ///
    /// <para>
    /// Replaces the hand-wired
    /// <c>hub.Messages.OfType&lt;PropertyChangedMessage&lt;…&gt;&gt;().Where(m =&gt; ReferenceEquals(m.Sender, x) &amp;&amp; m.PropertyName == "P")</c>
    /// filter that otherwise gets copy-pasted into every cross-VM binding. The
    /// covariant <see cref="IPropertyChangedMessage{TSender}"/> match captures
    /// messages regardless of the concrete sender generic argument; sender
    /// identity is compared by reference. A subscriber that throws stays
    /// attached, and its failure is discarded (spec/03 §3.4 and §3.6, ADR-0191).
    /// </para>
    /// </summary>
    /// <param name="hub">The hub whose message stream to observe.</param>
    /// <param name="sender">The sender instance to match by reference.</param>
    /// <param name="propertyName">The property name to match (ordinal).</param>
    public static IObservable<IPropertyChangedMessage<object>> WhenPropertyChanged(
        this IMessageHub hub,
        object sender,
        string propertyName)
    {
        ThrowHelper.ThrowIfNull(hub, nameof(hub));
        ThrowHelper.ThrowIfNull(sender, nameof(sender));
        ThrowHelper.ThrowIfNull(propertyName, nameof(propertyName));

        return new ActivatingObservable<IPropertyChangedMessage<object>>(sender,
            new IsolatedObservable<IPropertyChangedMessage<object>>(hub.MessagesFrom(sender)
                .OfType<IPropertyChangedMessage<object>>()
                .Where(m => string.Equals(m.PropertyName, propertyName, StringComparison.Ordinal))));
    }

    /// <summary>
    /// Returns the stream of <see cref="IPropertyChangedMessage{TSender}"/> events
    /// published to <paramref name="hub"/> by <paramref name="sender"/> for any of
    /// the properties named in <paramref name="propertyNames"/> (spec/03 §7.2,
    /// ADR-0160).
    ///
    /// <para>
    /// Each subscription observes the sender's route on the hub (see <see cref="MessagesFrom"/>).
    /// Each matching message is emitted once, in hub order, even when its name
    /// appears more than once in <paramref name="propertyNames"/>. The names are
    /// matched by ordinal comparison and copied when the method is called, so a
    /// later change to the array has no effect. A call with one name behaves as
    /// <see cref="WhenPropertyChanged(IMessageHub, object, string)"/>, which a
    /// single string argument binds to. A call that passes the <c>null</c> literal
    /// as the only name is ambiguous between the two overloads; cast it to
    /// <see cref="string"/> or <c>string[]</c>.
    /// </para>
    /// </summary>
    /// <param name="hub">The hub whose message stream to observe.</param>
    /// <param name="sender">The sender instance to match by reference.</param>
    /// <param name="propertyNames">The property names to match (ordinal). At least one is required.</param>
    /// <exception cref="ArgumentNullException">
    /// <paramref name="hub"/>, <paramref name="sender"/> or <paramref name="propertyNames"/> is null.
    /// </exception>
    /// <exception cref="ArgumentException">
    /// <paramref name="propertyNames"/> is empty or contains a null name.
    /// </exception>
    public static IObservable<IPropertyChangedMessage<object>> WhenPropertyChanged(
        this IMessageHub hub,
        object sender,
        params string[] propertyNames)
    {
        ThrowHelper.ThrowIfNull(hub, nameof(hub));
        ThrowHelper.ThrowIfNull(sender, nameof(sender));
        ThrowHelper.ThrowIfNull(propertyNames, nameof(propertyNames));
        if (propertyNames.Length == 0)
            throw new ArgumentException("At least one property name is required.", nameof(propertyNames));

        var names = new HashSet<string>(StringComparer.Ordinal);
        foreach (var name in propertyNames)
        {
            if (name is null)
                throw new ArgumentException("Property names must not be null.", nameof(propertyNames));
            names.Add(name);
        }

        return new ActivatingObservable<IPropertyChangedMessage<object>>(sender,
            new IsolatedObservable<IPropertyChangedMessage<object>>(hub.MessagesFrom(sender)
                .OfType<IPropertyChangedMessage<object>>()
                .Where(m => names.Contains(m.PropertyName))));
    }

    /// <summary>
    /// Returns the stream of messages published to <paramref name="hub"/> by
    /// <paramref name="sender"/>, matched by the sender's canonical ownership identity
    /// (spec/03 §3.7, ADR-0233). A forwarding decorator matches the view-model it wraps.
    ///
    /// <para>
    /// A <see cref="MessageHub"/> routes each message to the subscribers keyed by its
    /// sender through one hub subscription, so a send costs one lookup however many
    /// senders are subscribed. Any other <see cref="IMessageHub"/> is filtered through
    /// <see cref="IMessageHub.Messages"/>. Either way each matching message is emitted
    /// once, in hub order, and a message from another sender runs no subscriber's code.
    /// </para>
    /// </summary>
    /// <param name="hub">The hub whose messages to observe.</param>
    /// <param name="sender">The sender instance, matched by its canonical identity (by reference).</param>
    /// <exception cref="ArgumentNullException"><paramref name="hub"/> or <paramref name="sender"/> is null.</exception>
    public static IObservable<IMessage> MessagesFrom(this IMessageHub hub, object sender)
    {
        ThrowHelper.ThrowIfNull(hub, nameof(hub));
        ThrowHelper.ThrowIfNull(sender, nameof(sender));

        var identity = SenderIdentity.Of(sender);
        if (hub is ISenderRoutedMessageHub routed) return routed.MessagesFrom(identity);
        return hub.Messages.Where(m => ReferenceEquals(m.SenderObject, identity));
    }
}
