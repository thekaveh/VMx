using FluentAssertions;
using VMx.Notifications;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// A throwing <c>Pending</c> subscriber must not strand the waiters that
/// <c>Resolve</c> and <c>Dispose</c> have already removed from the hub.
/// </summary>
public sealed class NotificationHubSubscriberFailureConformanceTests
{
    [Fact]
    public async Task Resolve_completes_the_waiter_when_a_pending_subscriber_throws()
    {
        var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Notification, "saved");
        var post = hub.Post(notification);
        var armed = false;
        // Pending replays its current snapshot on subscribe; throw only on the
        // emission that Resolve publishes.
        using var subscription = hub.Pending.Subscribe(_ =>
        {
            if (armed) throw new InvalidOperationException("subscriber");
        });
        armed = true;

        var resolve = () => hub.Resolve(notification, NotificationReaction.Approve);

        resolve.Should().Throw<InvalidOperationException>();
        post.IsCompleted.Should().BeTrue();
        (await post).Should().Be(NotificationReaction.Approve);
    }

    [Fact]
    public async Task Dispose_completes_waiters_when_a_pending_subscriber_throws()
    {
        var hub = new NotificationHub();
        var post = hub.Post(new Notification(NotificationType.Notification, "saved"));
        using var subscription = hub.Pending.Subscribe(
            _ => { },
            () => throw new InvalidOperationException("subscriber"));

        var dispose = () => hub.Dispose();

        dispose.Should().Throw<InvalidOperationException>();
        post.IsCompleted.Should().BeTrue();
        (await post).Should().Be(NotificationReaction.Pending);
    }

    [Fact]
    public void Pending_completes_when_a_subscriber_disposes_the_hub_and_then_throws()
    {
        var hub = new NotificationHub();
        var completed = 0;
        var armed = false;
        using var failing = hub.Pending.Subscribe(_ =>
        {
            if (!armed) return;
            armed = false;
            hub.Dispose();
            throw new InvalidOperationException("subscriber");
        });
        using var observer = hub.Pending.Subscribe(_ => { }, () => completed++);
        armed = true;

        Action post = () => _ = hub.Post(new Notification(NotificationType.Notification, "saved"));

        post.Should().Throw<InvalidOperationException>();
        completed.Should().Be(1, "the reentrant Dispose still completes Pending");
    }

    [Fact]
    public void A_Subscriber_Whose_First_Snapshot_Throws_Is_Not_Left_Attached()
    {
        using var hub = new NotificationHub();
        var calls = 0;
        Action subscribe = () => hub.Pending.Subscribe(_ =>
        {
            calls++;
            if (calls == 1) throw new InvalidOperationException("replay failed");
        }).Dispose();

        subscribe.Should().Throw<InvalidOperationException>();
        Action post = () => _ = hub.Post(new Notification(NotificationType.Notification, "n1"));

        post.Should().NotThrow("the observer whose replay threw is no longer in the list");
        calls.Should().Be(1, "the observer whose replay threw gets no later snapshot");
    }

    [Fact]
    public void A_Snapshot_Delivered_During_A_Replay_Arrives_After_The_Replay()
    {
        using var hub = new NotificationHub();
        var recorded = new List<int>();
        using var inReplay = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        var first = true;
        IDisposable? subscription = null;
        var subscriber = new Thread(() => subscription = hub.Pending.Subscribe(list =>
        {
            if (first) { first = false; inReplay.Set(); release.Wait(TimeSpan.FromSeconds(5)); }
            lock (recorded) recorded.Add(list.Count);
        }));
        subscriber.Start();
        inReplay.Wait(TimeSpan.FromSeconds(5)).Should().BeTrue();
        var poster = new Thread(() => _ = hub.Post(new Notification(NotificationType.Notification, "n2")));
        poster.Start();
        poster.Join(TimeSpan.FromMilliseconds(300)); // let the post reach its delivery
        release.Set();
        subscriber.Join(TimeSpan.FromSeconds(5)).Should().BeTrue();
        poster.Join(TimeSpan.FromSeconds(5)).Should().BeTrue();
        recorded.Should().HaveCount(2, "the replay comes first and the newer snapshot last")
            .And.ContainInOrder(0, 1);
        subscription?.Dispose();
    }

    private sealed class CountingObserver : IObserver<IReadOnlyList<Notification>>
    {
        public int Count { get; private set; }

        public bool ThrowOnNext { get; set; }

        public void OnNext(IReadOnlyList<Notification> value)
        {
            Count++;
            if (ThrowOnNext) throw new InvalidOperationException("subscriber");
        }

        public void OnError(Exception error) { }

        public void OnCompleted() { }
    }

    [Fact]
    public void Disposing_One_Of_Two_Subscriptions_Of_One_Observer_Keeps_The_Other()
    {
        var hub = new NotificationHub();
        var observer = new CountingObserver();
        var first = hub.Pending.Subscribe(observer);
        using var second = hub.Pending.Subscribe(observer);
        observer.Count.Should().Be(2, "each subscription receives its replay");

        first.Dispose();
        first.Dispose();
        _ = hub.Post(new Notification(NotificationType.Notification, "saved"));

        observer.Count.Should().Be(3, "the second subscription still receives snapshots");
    }

    [Fact]
    public void A_Failed_Replay_Of_A_Second_Subscription_Keeps_The_First()
    {
        var hub = new NotificationHub();
        var observer = new CountingObserver();
        using var first = hub.Pending.Subscribe(observer);
        observer.ThrowOnNext = true;
        var subscribeAgain = () => hub.Pending.Subscribe(observer);
        subscribeAgain.Should().Throw<InvalidOperationException>();
        observer.ThrowOnNext = false;
        var before = observer.Count;

        _ = hub.Post(new Notification(NotificationType.Notification, "saved"));

        (observer.Count - before).Should().Be(1, "the first subscription stays attached");
    }
}
