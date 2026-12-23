using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="ExpandableState"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeExpandableStateTests : NativeTrackingTests
{
    [Fact]
    public void IsExpanded_Is_Announced_Once_Per_Change()
    {
        // R15.1, R15.2.
        var state = new ExpandableState();
        AssertFollowed(() => state.IsExpanded, Observe(state),
            (state.Expand, true), (state.Collapse, false), (state.ToggleExpansion, true), (() => state.SetExpanded(false), false));
    }

    [Fact]
    public void The_Queries_Read_The_Same_Node()
    {
        // R5.7: queries stay transparent.
        var state = new ExpandableState();
        AssertFollowed(state.CanExpand, Observe(state), (state.Expand, false), (state.Collapse, true));
        AssertFollowed(state.CanCollapse, Observe(state), (state.Expand, true), (state.Collapse, false));
    }

    [Fact]
    public void Each_Change_Holds_The_Drain_And_A_Call_Without_A_Change_Commits_Nothing()
    {
        // R15.2.
        var state = new ExpandableState();
        AssertHoldsTheDrain(Observe(state), state.Expand, state.Collapse);

        var open = new Watch<bool>(new MessageHub(), () => state.IsExpanded);
        state.Collapse();
        open.Evaluations.Should().Be(1);
    }

    [Fact]
    public void A_Disposed_State_Keeps_No_Node_And_A_Read_Records_Nothing()
    {
        // R15.1, R5.6.
        var state = new ExpandableState(initiallyExpanded: true);
        _ = new Watch<bool>(new MessageHub(), () => state.IsExpanded);
        NativeNodes.HasTable(state).Should().BeTrue();

        state.Dispose();
        NativeNodes.HasTable(state).Should().BeFalse();
        var late = new Watch<bool>(new MessageHub(), () => state.IsExpanded);
        late.Value.Should().BeTrue();
        late.Sources().Should().BeEmpty();
        NativeNodes.HasTable(state).Should().BeFalse();
    }

    private static Action<Action> Observe(ExpandableState state)
        => callback => state.IsExpandedChanged.Subscribe(_ => callback());
}
