using FluentAssertions;
using VMx.Messages;
using VMx.Services;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// HUB-016 and HUB-017: the sender-keyed route of a library hub (spec/03-messages.md
/// §3.7). HUB-016 covers delivery to keyed subscribers. HUB-017 covers the release of
/// their entries and the router, and completion when the hub is disposed.
/// </summary>
public class HUB_016_017_SenderKeyedRoute_Tests
{
    private sealed record Note(object Sender) : IMessage
    {
        public string SenderName => "note";

        public object SenderObject => Sender;
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_Keyed_Subscribers_Get_Their_Senders_Messages_Once_And_Others_Nothing()
    {
        using var hub = new MessageHub();
        var a = new object();
        var b = new object();
        var firstA = new List<IMessage>();
        var secondA = new List<IMessage>();
        var forB = new List<IMessage>();
        var everything = new List<IMessage>();
        using var subscribeFirstA = hub.MessagesFrom(a).Subscribe(firstA.Add);
        using var subscribeSecondA = hub.MessagesFrom(a).Subscribe(secondA.Add);
        using var subscribeB = hub.MessagesFrom(b).Subscribe(forB.Add);
        using var subscribeAll = hub.Messages.Subscribe(everything.Add);
        var note = new Note(a);

        hub.Send(note);

        firstA.Should().ContainSingle().Which.Should().BeSameAs(note);
        secondA.Should().ContainSingle().Which.Should().BeSameAs(note);
        everything.Should().ContainSingle().Which.Should().BeSameAs(note);
        forB.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_A_Throwing_Keyed_Subscriber_Stays_Attached_And_Does_Not_Stop_Another()
    {
        using var hub = new MessageHub();
        var a = new object();
        var failures = 0;
        var seen = new List<IMessage>();
        using var failing = hub.MessagesFrom(a).Subscribe(_ =>
        {
            failures++;
            throw new InvalidOperationException("subscriber failure");
        });
        using var healthy = hub.MessagesFrom(a).Subscribe(seen.Add);

        hub.Send(new Note(a));
        hub.Send(new Note(a));

        failures.Should().Be(2, "the failing subscriber stays attached for the next send");
        seen.Should().HaveCount(2);
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_Null_Hub_Keyed_Stream_Emits_Nothing()
    {
        var a = new object();
        var seen = new List<IMessage>();
        using var subscription = NullMessageHub.Instance.MessagesFrom(a).Subscribe(seen.Add);

        NullMessageHub.Instance.Send(new Note(a));

        seen.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_Subscriber_Added_During_A_Delivery_Does_Not_Get_That_Message()
    {
        using var hub = new MessageHub();
        var sender = new object();
        var late = new List<IMessage>();
        var first = new Note(sender);
        var second = new Note(sender);
        IDisposable? lateSubscription = null;
        // Subscribed before the keyed route, so the hub hands the message to this
        // subscriber first, and the route delivers the same message after it.
        using var plain = hub.Messages.Subscribe(message =>
        {
            if (ReferenceEquals(message, first))
                lateSubscription ??= hub.MessagesFrom(sender).Subscribe(late.Add);
        });
        using var keyed = hub.MessagesFrom(sender).Subscribe(_ => { });

        hub.Send(first);
        hub.Send(second);
        lateSubscription?.Dispose();

        late.Should().ContainSingle().Which.Should().BeSameAs(second);
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_Messages_Subscriber_Added_By_A_Keyed_Subscriber_Does_Not_Get_That_Message()
    {
        using var hub = new MessageHub();
        var sender = new object();
        var late = new List<IMessage>();
        var first = new Note(sender);
        var second = new Note(sender);
        IDisposable? lateSubscription = null;
        using var keyed = hub.MessagesFrom(sender).Subscribe(message =>
        {
            if (ReferenceEquals(message, first)) lateSubscription ??= hub.Messages.Subscribe(late.Add);
        });

        hub.Send(first);
        hub.Send(second);
        lateSubscription?.Dispose();

        late.Should().ContainSingle().Which.Should().BeSameAs(second);
    }

    [Fact, Trait("Conformance", "HUB-016")]
    public void HUB_016_A_Thousand_Helper_Subscriptions_Deliver_Only_To_The_Sending_Sender()
    {
        using var hub = new MessageHub();
        var senders = Enumerable.Range(0, 1000).Select(_ => new object()).ToArray();
        var received = new int[senders.Length];
        var subscriptions = new List<IDisposable>();
        for (var index = 0; index < senders.Length; index++)
        {
            var slot = index;
            subscriptions.Add(hub.WhenPropertyChanged(senders[index], "value").Subscribe(_ => received[slot]++));
        }

        hub.KeyedSenderCountForTesting.Should().Be(1000);
        hub.IsRouteAttachedForTesting.Should().BeTrue();

        hub.Send(PropertyChangedMessage<object>.Create(senders[7], "sender-7", "value"));

        received.Should().Equal(Enumerable.Range(0, 1000).Select(index => index == 7 ? 1 : 0));
        foreach (var subscription in subscriptions) subscription.Dispose();
    }

    [Fact, Trait("Conformance", "HUB-017")]
    public void HUB_017_Disposing_The_Last_Keyed_Subscription_Of_A_Sender_Removes_Its_Entry()
    {
        using var hub = new MessageHub();
        var a = new object();
        var b = new object();
        using var firstA = hub.MessagesFrom(a).Subscribe(_ => { });
        using var secondA = hub.MessagesFrom(a).Subscribe(_ => { });
        using var forB = hub.MessagesFrom(b).Subscribe(_ => { });
        hub.KeyedSenderCountForTesting.Should().Be(2);

        firstA.Dispose();
        hub.KeyedSenderCountForTesting.Should().Be(2, "A keeps its second subscription");

        secondA.Dispose();
        hub.KeyedSenderCountForTesting.Should().Be(1, "A's entry goes with its last subscription");
        hub.IsRouteAttachedForTesting.Should().BeTrue("B still has a subscription");

        forB.Dispose();
        hub.KeyedSenderCountForTesting.Should().Be(0);
        hub.IsRouteAttachedForTesting.Should().BeFalse("no entry remains, so the router detaches");
    }

    [Fact, Trait("Conformance", "HUB-017")]
    public void HUB_017_A_Detached_Route_Attaches_Again_On_A_Later_Call()
    {
        using var hub = new MessageHub();
        var a = new object();
        var seen = new List<IMessage>();
        using var first = hub.MessagesFrom(a).Subscribe(_ => { });
        first.Dispose();
        hub.IsRouteAttachedForTesting.Should().BeFalse();

        using var second = hub.MessagesFrom(a).Subscribe(seen.Add);
        hub.IsRouteAttachedForTesting.Should().BeTrue();

        var note = new Note(a);
        hub.Send(note);

        seen.Should().ContainSingle().Which.Should().BeSameAs(note);
    }

    [Fact, Trait("Conformance", "HUB-017")]
    public void HUB_017_Disposing_A_Thousand_Helper_Subscriptions_Empties_The_Route()
    {
        using var hub = new MessageHub();
        var subscriptions = Enumerable.Range(0, 1000)
            .Select(index => hub.WhenPropertyChanged(new object(), "value").Subscribe(_ => { }))
            .ToList();
        hub.KeyedSenderCountForTesting.Should().Be(1000);

        foreach (var subscription in subscriptions) subscription.Dispose();

        hub.KeyedSenderCountForTesting.Should().Be(0);
        hub.IsRouteAttachedForTesting.Should().BeFalse();
    }

    [Fact, Trait("Conformance", "HUB-017")]
    public void HUB_017_Disposing_The_Hub_Completes_Every_Keyed_Subscriber()
    {
        using var hub = new MessageHub();
        var a = new object();
        var b = new object();
        var completed = 0;
        using var firstA = hub.MessagesFrom(a).Subscribe(_ => { }, () => completed++);
        using var secondA = hub.MessagesFrom(a).Subscribe(_ => { }, () => completed++);
        using var forB = hub.MessagesFrom(b).Subscribe(_ => { }, () => completed++);

        hub.Dispose();

        completed.Should().Be(3);
    }

    [Fact, Trait("Conformance", "HUB-017")]
    public void HUB_017_A_Keyed_Call_On_A_Disposed_Hub_Completes_At_Once()
    {
        using var hub = new MessageHub();
        hub.Dispose();
        var completed = false;

        using var subscription = hub.MessagesFrom(new object()).Subscribe(_ => { }, () => completed = true);

        completed.Should().BeTrue();
        hub.IsRouteAttachedForTesting.Should().BeFalse();
    }
}
