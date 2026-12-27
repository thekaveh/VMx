using FluentAssertions;
using VMx.Dialogs;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="ModalVM{T}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeModalVMTests : NativeTrackingTests
{
    private static Action<Action> Observe(ModalVM<string> modal)
        => callback => modal.Dismissed.Subscribe(_ => callback());

    [Fact]
    public void IsDismissed_And_Result_Are_Announced_Once_At_The_Dismissal()
    {
        // R15.1, R15.2: by Dismiss, and by Dispose with the cancellation result.
        var dismissed = new ModalVM<string>("cancelled");
        AssertFollowed(() => dismissed.IsDismissed, Observe(dismissed), (() => dismissed.Dismiss("ok"), true));
        var cancelled = new ModalVM<string>("cancelled");
        AssertFollowed(() => cancelled.Result, Observe(cancelled), (cancelled.Dispose, "cancelled"));
        var held = new ModalVM<string>("cancelled");
        AssertHoldsTheDrain(Observe(held), () => held.Dismiss("ok"));
    }

    [Fact]
    public void The_Dismissal_Drops_The_Node_And_A_Second_One_Changes_Nothing()
    {
        // R15.1.
        var modal = new ModalVM<string>("cancelled");
        var result = new Watch<string?>(new MessageHub(), () => modal.Result);

        modal.Dismiss("ok");
        modal.Dismiss("late");
        modal.Dispose();
        result.Announced.Should().Equal("ok");
        NativeNodes.HasTable(modal).Should().BeFalse();
        new Watch<bool>(new MessageHub(), () => modal.IsDismissed).Sources().Should().BeEmpty();
    }
}
