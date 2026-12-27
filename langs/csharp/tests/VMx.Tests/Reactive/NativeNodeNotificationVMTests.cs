using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Notifications;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>
/// The native nodes of <see cref="NotificationVM"/> and
/// <see cref="ConfirmationVM"/> (R15.1, R15.2).
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeNotificationVMTests : NativeTrackingTests
{
    private static readonly TimeSpan s_lifespan = TimeSpan.FromSeconds(10);

    /// <summary>Gives a test the protected resolutions.</summary>
    private sealed class Resolvable(Notification notification, INotificationHub hub, TestScheduler scheduler)
        : NotificationVM(notification, hub, scheduler, s_lifespan)
    {
        internal void CallDismiss() => Dismiss();

        internal void CallResolveWith() => ResolveWith(NotificationReaction.Reject);
    }

    private static (NotificationHub Hub, Notification Item, TestScheduler Scheduler) Pending()
    {
        var hub = new NotificationHub();
        var item = new Notification(NotificationType.Confirmation, "message");
        hub.Post(item);
        return (hub, item, new TestScheduler());
    }

    private static Action<Action> Observe(NotificationVM vm)
        => callback => vm.PropertyChanged += (_, _) => callback();

    public static TheoryData<string> Paths()
        => new("dismiss command", "Dismiss", "ResolveWith", "hub", "NotifyExternalResolve", "expiry", "approve", "reject");

    /// <summary>A pending view-model and the resolution that <paramref name="path"/> names.</summary>
    private static (NotificationVM Vm, NotificationHub Hub, Action Resolve) Resolution(string path)
    {
        var (hub, item, scheduler) = Pending();
        if (path is "approve" or "reject")
        {
            var confirmation = new ConfirmationVM(item, hub, scheduler, s_lifespan);
            var command = path == "approve" ? confirmation.ApproveCommand : confirmation.RejectCommand;
            return (confirmation, hub, () => command.Execute(null));
        }
        var vm = new Resolvable(item, hub, scheduler);
        return (vm, hub, path switch
        {
            "dismiss command" => () => vm.DismissCommand.Execute(null),
            "Dismiss" => vm.CallDismiss,
            "ResolveWith" => vm.CallResolveWith,
            "hub" => () => hub.Resolve(item, NotificationReaction.Reject),
            "NotifyExternalResolve" => vm.NotifyExternalResolve,
            _ => () => scheduler.AdvanceBy(s_lifespan.Ticks),
        });
    }

    [Theory]
    [MemberData(nameof(Paths))]
    public void IsResolved_Is_Announced_Once_By_Each_Resolution(string path)
    {
        // R15.1, R15.2.
        var (vm, _, resolve) = Resolution(path);
        AssertFollowed(() => vm.IsResolved, Observe(vm), (resolve, true));
        var (held, _, resolveHeld) = Resolution(path);
        AssertHoldsTheDrain(Observe(held), resolveHeld);
    }

    [Fact]
    public void A_Resolution_Commits_Before_The_Hub_Publishes_The_Pending_List()
    {
        // R15.2.
        var (vm, hub, resolve) = Resolution("Dismiss");
        var resolved = new Watch<bool>(new MessageHub(), () => vm.IsResolved);
        var seen = new List<bool>();
        hub.Pending.Subscribe(_ => seen.Add(resolved.Value));

        resolve();
        seen.Should().Equal(false, true);
    }

    [Fact]
    public void RemainingTime_And_Opacity_Are_Announced_Once_Per_Decay_Tick()
    {
        // R15.1, R15.2.
        var (hub, item, scheduler) = Pending();
        var vm = new NotificationVM(item, hub, scheduler, s_lifespan, TimeSpan.FromSeconds(2));
        void Tick() => scheduler.AdvanceBy(TimeSpan.FromSeconds(2).Ticks);
        AssertFollowed(() => vm.RemainingTime.TotalSeconds, Observe(vm), (Tick, 8.0), (Tick, 6.0));
        AssertFollowed(() => vm.Opacity, Observe(vm), (Tick, 0.4), (Tick, 0.2));

        var (held, heldItem, clock) = Pending();
        AssertHoldsTheDrain(Observe(new NotificationVM(heldItem, held, clock, s_lifespan, TimeSpan.FromSeconds(2))),
            () => clock.AdvanceBy(TimeSpan.FromSeconds(2).Ticks));
    }

    [Fact]
    public void A_Resolution_Inside_A_Frame_Is_Refused_And_Changes_Nothing()
    {
        // R5.7, R16.7.
        foreach (var path in new[] { "Dismiss", "ResolveWith", "NotifyExternalResolve" })
        {
            var (vm, hub, resolve) = Resolution(path);
            Refused(resolve, path);
            Refused(vm.Dispose, "Dispose");
            vm.IsResolved.Should().BeFalse(path);
            vm.DismissCommand.CanExecute(null).Should().BeTrue(path);
            hub.PendingCount().Should().Be(1, path);
        }

        static void Refused(Action run, string because)
        {
            var reader = new Watch<bool>(new MessageHub(), () =>
            {
                run();
                return true;
            });
            ThrownBy(() => _ = reader.Value).Should().BeOfType<ReactiveWriteException>(because);
        }
    }

    [Fact]
    public void Every_Native_Name_Is_Read_And_Disposal_Drops_The_Nodes()
    {
        // R15.1, R15.3.
        var hub = new MessageHub();
        var (vm, _, _) = Resolution("Dismiss");
        foreach (var (name, node) in new[]
                 {
                     (nameof(vm.IsResolved), nameof(vm.IsResolved)), (nameof(vm.RemainingTime), nameof(vm.RemainingTime)),
                     (nameof(vm.Opacity), nameof(vm.RemainingTime)),
                 })
        {
            new Watch<int>(hub, () => ReactiveGraph.Read(vm, name, () => 1)).Sources().Should().Equal($"Native {node}");
        }

        vm.Dispose();
        NativeNodes.HasTable(vm).Should().BeFalse();
        new Watch<double>(hub, () => vm.Opacity).Sources().Should().BeEmpty();
    }
}

internal static class NotificationHubProbe
{
    /// <summary>The number of notifications that <paramref name="hub"/> publishes as pending now.</summary>
    internal static int PendingCount(this NotificationHub hub)
    {
        var count = -1;
        using var subscription = hub.Pending.Subscribe(list => count = list.Count);
        return count;
    }
}
