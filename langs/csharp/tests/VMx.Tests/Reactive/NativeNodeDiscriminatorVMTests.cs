using FluentAssertions;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native nodes of <see cref="DiscriminatorVM{TKey}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeDiscriminatorVMTests : NativeTrackingTests
{
    private static Action<Action> Observe(DiscriminatorVM<string> tabs)
        => callback => tabs.ActiveChanged.Subscribe(_ => callback());

    [Fact]
    public void ActiveKey_Is_Announced_Once_Per_Change()
    {
        // R15.1, R15.2.
        var tabs = new DiscriminatorVM<string>("a");
        AssertFollowed(() => tabs.ActiveKey, Observe(tabs),
            (() => tabs.SetActiveKey("b"), "b"), (() => tabs.ModalOpen("m"), "m"), (tabs.ModalClose, "b"));
        AssertFollowed(() => tabs.IsActive("a"), Observe(tabs), (() => tabs.SetActiveKey("a"), true));
    }

    [Fact]
    public void ModalDepth_Is_Announced_At_Every_Change_Of_The_Stack()
    {
        // R15.1: also when the key stays and ActiveChanged emits nothing.
        var tabs = new DiscriminatorVM<string>("a");
        AssertFollowed(() => tabs.ModalDepth, Observe(tabs),
            (() => tabs.ModalOpen("m"), 1),
            (() => tabs.ModalOpen("m"), 2),
            (tabs.ModalClose, 1),
            (tabs.ClearModals, 0),
            (() => tabs.ModalOpen("n"), 1),
            (() => tabs.SetActiveKey("n"), 0));
    }

    [Fact]
    public void Each_Call_Is_One_Write_Of_Both_Nodes_And_Holds_The_Drain()
    {
        // R15.2.
        var tabs = new DiscriminatorVM<string>("a");
        AssertFollowed(() => $"{tabs.ActiveKey}{tabs.ModalDepth}", Observe(tabs),
            (() => tabs.ModalOpen("m"), "m1"), (tabs.ModalClose, "a0"));
        AssertHoldsTheDrain(Observe(tabs), () => tabs.SetActiveKey("b"), () => tabs.ModalOpen("m"), tabs.ModalClose);

        var depth = new Watch<int>(new MessageHub(), () => tabs.ModalDepth);
        tabs.ClearModals();
        tabs.ModalClose();
        depth.Evaluations.Should().Be(1, "an empty stack does not change");
    }

    [Fact]
    public void Disposal_Commits_The_Emptied_Stack_And_Drops_The_Nodes()
    {
        // R15.1.
        var tabs = new DiscriminatorVM<string>("a");
        tabs.ModalOpen("m");
        var depth = new Watch<int>(new MessageHub(), () => tabs.ModalDepth);

        tabs.Dispose();
        depth.Announced.Should().Equal(0);
        NativeNodes.HasTable(tabs).Should().BeFalse();
    }
}
