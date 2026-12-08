using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Notifications;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// NOTIF-023: a failing <c>Pending</c> subscriber takes the call-fed route of
/// <c>Post</c>, <c>Resolve</c> and <c>Dispose</c>. C# rethrows the first failure
/// after the hub has committed the change and completed its waiters, and
/// <c>ConfirmationVM</c> raises its resolution change even when <c>Resolve</c>
/// throws (spec/03 §3.6, spec/16 §2.3, ADR-0278).
/// </summary>
public sealed class NOTIF_023_HubCallFailureRoute_Tests
{
    [Fact, Trait("Conformance", "NOTIF-023")]
    public async Task NOTIF_023_Failing_Pending_Subscriber_Takes_The_Call_Fed_Route_Of_Resolve()
    {
        var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Notification, "saved");
        var post = hub.Post(notification);
        var armed = false;
        using var failing = hub.Pending.Subscribe(_ =>
        {
            if (armed) throw new InvalidOperationException("subscriber");
        });
        IReadOnlyList<Notification> later = [notification];
        using var recording = hub.Pending.Subscribe(list => later = list);
        armed = true;

        var resolve = () => hub.Resolve(notification, NotificationReaction.Approve);

        resolve.Should().Throw<InvalidOperationException>();
        later.Should().BeEmpty("the later subscriber receives the empty list");
        post.IsCompleted.Should().BeTrue();
        (await post).Should().Be(NotificationReaction.Approve);
    }

    [Fact, Trait("Conformance", "NOTIF-023")]
    public void NOTIF_023_Confirmation_Raises_IsResolved_When_Resolve_Throws()
    {
        var hub = new NotificationHub();
        var notification = new Notification(NotificationType.Confirmation, "confirm?");
        _ = hub.Post(notification);
        var armed = false;
        using var failing = hub.Pending.Subscribe(_ =>
        {
            if (armed) throw new InvalidOperationException("subscriber");
        });
        var vm = new ConfirmationVM(notification, hub, new TestScheduler());
        var changed = new List<string?>();
        vm.PropertyChanged += (_, e) => changed.Add(e.PropertyName);
        armed = true;

        var approve = () => vm.ApproveCommand.Execute(null);

        approve.Should().Throw<InvalidOperationException>();
        changed.Should().Contain(nameof(ConfirmationVM.IsResolved),
            "the IsResolved change is raised whether or not the call raises");
        vm.IsResolved.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "NOTIF-023")]
    public async Task NOTIF_023_Failing_Pending_Completion_Is_Raised_From_Dispose()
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
}
