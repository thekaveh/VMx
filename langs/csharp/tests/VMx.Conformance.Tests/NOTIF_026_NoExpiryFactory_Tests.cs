using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Notifications;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: NOTIF-026 — a no-expiry NotificationVM never auto-dismisses
/// and keeps full opacity.
/// See spec/16-notifications.md §6 and ADR-0320.
/// </summary>
public class NOTIF_026_NoExpiryFactory_Tests
{
    /// <summary>
    /// NOTIF-026: a VM from <see cref="NotificationVM.WithoutExpiry"/> stays pending
    /// past its 60 s lifespan at full opacity, and DismissCommand resolves it with Approve.
    /// </summary>
    [Fact, Trait("Conformance", "NOTIF-026")]
    public async Task NOTIF_026_WithoutExpiry_Never_Auto_Dismisses_And_Keeps_Full_Opacity()
    {
        var scheduler = new TestScheduler();
        using var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Notification, "sticky");
        var posted = hub.Post(notification);
        IReadOnlyList<Notification> pending = [];
        using var pendingSubscription = hub.Pending.Subscribe(list => pending = list);
        using var sut = NotificationVM.WithoutExpiry(notification, hub, scheduler);

        scheduler.AdvanceBy(TimeSpan.FromSeconds(120).Ticks);

        pending.Should().Contain(notification, "a no-expiry VM does not resolve the notification");
        posted.IsCompleted.Should().BeFalse("the Post awaitable has not resolved");
        sut.IsResolved.Should().BeFalse();
        sut.Lifespan.Should().Be(TimeSpan.FromSeconds(60));
        sut.RemainingTime.Should().Be(TimeSpan.FromSeconds(60));
        sut.Opacity.Should().Be(1.0);

        sut.DismissCommand.Execute(null);

        posted.IsCompleted.Should().BeTrue("DismissCommand resolves the notification");
        (await posted).Should().Be(NotificationReaction.Approve);
        sut.IsResolved.Should().BeTrue();
        sut.RemainingTime.Should().Be(TimeSpan.FromSeconds(60));
        sut.Opacity.Should().Be(1.0);
    }
}
