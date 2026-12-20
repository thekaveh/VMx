using FluentAssertions;
using VMx.Internal;
using VMx.Messages;
using VMx.Notifications;
using VMx.Services;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// NOTIF-024: a cross-thread notification-hub wait joins the wait-for graph
/// (spec/03 §4.1, spec/16 §2, ADR-0280). A drainer's delivery that sends on a
/// message hub, while another thread holds that hub's batch and resolves a
/// notification, is a cycle: the refused wait returns at once and the snapshots
/// still arrive in order. A wait that closes no cycle returns after its snapshot.
/// </summary>
public sealed class NOTIF_024_CrossThreadDeliveryWait_Tests
{
    [Fact, Trait("Conformance", "NOTIF-024")]
    public async Task NOTIF_024_Cross_Thread_Cycle_Finishes_And_Snapshots_Stay_In_Order()
    {
        // Not disposed with `using`: a regression leaves the drainer blocked, and disposal
        // would then block the test too. Disposal runs only after both threads finish.
        var messages = new MessageHub();
        var hub = new NotificationHub();
        var n1 = new Notification(NotificationType.Notification, "n1");
        var n2 = new Notification(NotificationType.Notification, "n2");
        _ = hub.Post(n1);
        _ = hub.Post(n2);
        var snapshots = new List<IReadOnlyList<Notification>>();
        var subscription = hub.Pending.Subscribe(list =>
        {
            lock (snapshots) snapshots.Add(list);
            if (list.Count == 1 && ReferenceEquals(list[0], n2))
                messages.Send(PropertyChangedMessage<object>.Create(new object(), "pending", "delivery"));
        });
        var batchOpen = new ManualResetEventSlim(false);
        var drainerId = 0;

        var owner = Task.Run(() => messages.Batch(() =>
        {
            batchOpen.Set();
            // The drainer's send must wait on this batch before this Resolve (#2749).
            SpinWait.SpinUntil(
                () => WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref drainerId)),
                TimeSpan.FromSeconds(5)).Should().BeTrue("the drainer waits on the batch");
            hub.Resolve(n2, NotificationReaction.Approve);
        }));
        var drainer = Task.Run(() =>
        {
            Volatile.Write(ref drainerId, Environment.CurrentManagedThreadId);
            batchOpen.Wait();
            hub.Resolve(n1, NotificationReaction.Approve);
        });

        await Task.WhenAll(owner, drainer).WaitAsync(TimeSpan.FromSeconds(3));

        lock (snapshots)
        {
            snapshots.Should().HaveCount(3);
            snapshots[1].Should().ContainSingle().Which.Should().BeSameAs(n2);
            snapshots[2].Should().BeEmpty();
        }
        subscription.Dispose();
        hub.Dispose();
        messages.Dispose();
    }

    [Fact, Trait("Conformance", "NOTIF-024")]
    public async Task NOTIF_024_Non_Cyclic_Cross_Thread_Wait_Returns_After_Its_Snapshot_Is_Delivered()
    {
        var hub = new NotificationHub();
        var n1 = new Notification(NotificationType.Notification, "n1");
        var n2 = new Notification(NotificationType.Notification, "n2");
        _ = hub.Post(n1);
        _ = hub.Post(n2);
        var firstDelivering = new ManualResetEventSlim(false);
        var delivered = new List<IReadOnlyList<Notification>>();
        var waiterId = 0;
        var subscription = hub.Pending.Subscribe(list =>
        {
            lock (delivered) delivered.Add(list);
            if (list.Count == 1 && ReferenceEquals(list[0], n2))
            {
                firstDelivering.Set();
                // The waiter's Resolve must queue behind this delivery (#2749).
                SpinWait.SpinUntil(
                    () => WaitForGraph.Shared.IsWaitingForTesting(Volatile.Read(ref waiterId)),
                    TimeSpan.FromSeconds(5)).Should().BeTrue("the waiter waits for the drainer");
            }
        });

        var drainer = Task.Run(() => hub.Resolve(n1, NotificationReaction.Approve));
        var waiter = Task.Run(() =>
        {
            Volatile.Write(ref waiterId, Environment.CurrentManagedThreadId);
            firstDelivering.Wait();
            hub.Resolve(n2, NotificationReaction.Approve);
            lock (delivered) return delivered.Count > 0 && delivered[^1].Count == 0;
        });

        await Task.WhenAll(drainer, waiter).WaitAsync(TimeSpan.FromSeconds(3));
        (await waiter).Should().BeTrue("the wait returned only after its snapshot was delivered");
        subscription.Dispose();
        hub.Dispose();
    }
}
