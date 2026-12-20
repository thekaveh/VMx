using FluentAssertions;
using VMx.Internal;
using VMx.Notifications;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: NOTIF-022 — a failing Pending subscriber drops no snapshot.
/// See spec/16-notifications.md §2.3, spec/03-messages.md §3.6 and ADR-0274.
/// </summary>
public class NOTIF_022_PendingSubscriberFailure_Tests
{
    /// <summary>NOTIF-022: every subscriber receives each snapshot in order; a failure drops none.</summary>
    [Fact, Trait("Conformance", "NOTIF-022")]
    public async Task NOTIF_022_Failing_Pending_Subscriber_Drops_No_Snapshot()
    {
        using var hub = new NotificationHub();
        var n1 = new Notification(NotificationType.Notification, "n1");
        var n2 = new Notification(NotificationType.Notification, "n2");
        var first = hub.Post(n1);
        static string Name(Notification n, Notification one) => ReferenceEquals(n, one) ? "n1" : "n2";
        var s0 = new List<string>();
        var s3 = new List<string>();
        var armed = true;
        using var sub0 = hub.Pending.Subscribe(list =>
            s0.Add(string.Join(",", list.Select(n => Name(n, n1)))));
        using var sub1 = hub.Pending.Subscribe(list =>
        {
            if (list.Contains(n2)) hub.Resolve(n1, NotificationReaction.Approve);
        });
        using var sub2 = hub.Pending.Subscribe(list =>
        {
            if (armed && list.Contains(n2))
            {
                armed = false;
                throw new InvalidOperationException("subscriber failure");
            }
        });
        using var sub3 = hub.Pending.Subscribe(list =>
            s3.Add(string.Join(",", list.Select(n => Name(n, n1)))));

        Action post = () => hub.Post(n2);

        post.Should().Throw<InvalidOperationException>().WithMessage("subscriber failure");
        first.IsCompleted.Should().BeTrue();
        (await first).Should().Be(NotificationReaction.Approve);
        s0.Should().Equal("n1", "n1,n2", "n2");
        s3.Should().Equal("n1", "n1,n2", "n2");
        var late = new List<string>();
        using var lateSub = hub.Pending.Subscribe(list =>
            late.Add(string.Join(",", list.Select(n => Name(n, n1)))));
        // A later subscriber receives the current snapshot.
        late.Should().Equal("n2");
    }

    /// <summary>NOTIF-022: a Post queued behind a failing delivery does not raise that failure.</summary>
    [Fact, Trait("Conformance", "NOTIF-022")]
    public async Task NOTIF_022_Queued_Post_Does_Not_Raise_An_Earlier_Delivery_Failure()
    {
        using var hub = new NotificationHub();
        var n1 = new Notification(NotificationType.Notification, "n1");
        var n2 = new Notification(NotificationType.Notification, "n2");
        using var entered = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        using var sub = hub.Pending.Subscribe(list =>
        {
            if (list.Count == 1 && ReferenceEquals(list[0], n1) && !entered.IsSet)
            {
                entered.Set();
                release.Wait(TimeSpan.FromSeconds(5));
                throw new InvalidOperationException("delivery failed");
            }
        });
        Exception? postAError = null;
        var threadA = new Thread(() =>
        {
            try
            {
                hub.Post(n1);
            }
            catch (Exception error)
            {
                postAError = error;
            }
        });
        threadA.Start();
        entered.Wait(TimeSpan.FromSeconds(5)).Should().BeTrue("thread A entered its delivery");
        var threadBId = 0;
        var postB = Task.Run(() =>
        {
            Volatile.Write(ref threadBId, Environment.CurrentManagedThreadId);
            hub.Post(n2);
        });
        SpinWait.SpinUntil(
            () => WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref threadBId)),
            TimeSpan.FromSeconds(5)).Should().BeTrue("thread B queues behind thread A's delivery");
        release.Set();
        threadA.Join(TimeSpan.FromSeconds(5)).Should().BeTrue();
        var finished = await Task.WhenAny(postB, Task.Delay(TimeSpan.FromSeconds(5)));
        finished.Should().BeSameAs(postB, "thread B's Post returns once thread A's delivery ends");
        postAError.Should().BeOfType<InvalidOperationException>("thread A raises its own failure");
        postB.IsFaulted.Should().BeFalse("thread B does not raise thread A's failure");
    }

    /// <summary>NOTIF-022: a subscriber that throws stays attached and receives later snapshots.</summary>
    [Fact, Trait("Conformance", "NOTIF-022")]
    public void NOTIF_022_Failing_Pending_Subscriber_Stays_Attached()
    {
        using var hub = new NotificationHub();
        var seen = new List<int>();
        var armed = true;
        using var sub = hub.Pending.Subscribe(list =>
        {
            seen.Add(list.Count);
            if (armed && list.Count == 1) { armed = false; throw new InvalidOperationException("boom"); }
        });
        Action post1 = () => _ = hub.Post(new Notification(NotificationType.Notification, "n1"));
        post1.Should().Throw<InvalidOperationException>();
        _ = hub.Post(new Notification(NotificationType.Notification, "n2"));
        string.Join(",", seen).Should().Be("0,1,2");
    }
}
