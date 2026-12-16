using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Notifications;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// NOTIF-025: the NotificationVM change stream and tick interval (spec/16-notifications.md §6,
/// ADR-0009 §2.9). The first resolution raises IsResolved, then RemainingTime, then Opacity.
/// With a positive tickInterval each decay tick raises RemainingTime, then Opacity, while the VM
/// is neither resolved nor disposed. The default zero interval raises no tick change. A VM built
/// after its notification was resolved reports IsResolved false and resolves at expiry.
/// </summary>
public sealed class NOTIF_025_ChangeStreamAndTick_Tests
{
    private static readonly string[] ResolvedChanges =
    [
        nameof(NotificationVM.IsResolved),
        nameof(NotificationVM.RemainingTime),
        nameof(NotificationVM.Opacity),
    ];

    private static readonly string[] TickChanges =
    [
        nameof(NotificationVM.RemainingTime),
        nameof(NotificationVM.Opacity),
    ];

    [Fact, Trait("Conformance", "NOTIF-025")]
    public void NOTIF_025_Change_Stream_Orders_Resolution_And_Decay_Ticks()
    {
        // A positive tick interval: each tick raises RemainingTime, then Opacity.
        var tickScheduler = new TestScheduler();
        using var tickHub = new NotificationHub();
        var ticked = new Notification(NotificationType.Notification, "tick");
        _ = tickHub.Post(ticked);
        using var ticking = new NotificationVM(
            ticked, tickHub, tickScheduler, TimeSpan.FromSeconds(10), TimeSpan.FromSeconds(1));
        var tickChanges = new List<string?>();
        ticking.PropertyChanged += (_, e) => tickChanges.Add(e.PropertyName);

        tickScheduler.AdvanceBy(TimeSpan.FromSeconds(1).Ticks);
        tickChanges.Should().Equal(TickChanges, "the first tick raises RemainingTime, then Opacity");
        tickChanges.Clear();
        tickScheduler.AdvanceBy(TimeSpan.FromSeconds(1).Ticks);
        tickChanges.Should().Equal(TickChanges, "the second tick raises the same pair");
        tickChanges.Clear();

        // The first resolution raises IsResolved, then RemainingTime, then Opacity; no tick follows it.
        tickHub.Resolve(ticked, NotificationReaction.Approve);
        tickChanges.Should().Equal(ResolvedChanges, "resolution raises IsResolved, RemainingTime, then Opacity");
        tickChanges.Clear();
        tickScheduler.AdvanceBy(TimeSpan.FromSeconds(1).Ticks);
        tickChanges.Should().BeEmpty("a resolved VM raises no tick change");

        // The default (zero) tick interval raises no tick change before resolution.
        var plainScheduler = new TestScheduler();
        using var plainHub = new NotificationHub();
        var plain = new Notification(NotificationType.Notification, "no tick");
        _ = plainHub.Post(plain);
        using var untick = new NotificationVM(plain, plainHub, plainScheduler, TimeSpan.FromSeconds(10));
        var plainChanges = new List<string?>();
        untick.PropertyChanged += (_, e) => plainChanges.Add(e.PropertyName);

        plainScheduler.AdvanceBy(TimeSpan.FromSeconds(3).Ticks);
        plainChanges.Should().BeEmpty("the default zero tick interval raises no tick change");

        untick.DismissCommand.Execute(null);
        plainChanges.Should().Equal(ResolvedChanges, "the first resolution raises IsResolved, RemainingTime, then Opacity");

        // A VM built after the hub resolved its notification reports IsResolved false
        // and resolves at expiry.
        var lateScheduler = new TestScheduler();
        using var lateHub = new NotificationHub();
        var early = new Notification(NotificationType.Notification, "late");
        _ = lateHub.Post(early);
        lateHub.Resolve(early, NotificationReaction.Approve);
        using var late = new NotificationVM(early, lateHub, lateScheduler, TimeSpan.FromSeconds(10));
        late.IsResolved.Should().BeFalse("a VM built after the hub resolved the notification reports IsResolved false");

        lateScheduler.AdvanceBy(TimeSpan.FromSeconds(10).Ticks);
        late.IsResolved.Should().BeTrue("the VM resolves at lifespan expiry");
    }
}
