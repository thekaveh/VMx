using FluentAssertions;
using VMx.Capabilities;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests;

/// <summary>The edges of the ordered delivery of <see cref="ExpandableState"/> beside EXP-011 (spec/05 §8, ADR-0474).</summary>
public sealed class ExpandableStateTests
{
    [Fact]
    public void A_Disposal_During_A_Delivery_Drops_The_Waiting_Change_And_Completes_Once()
    {
        var state = new ExpandableState();
        var first = new List<bool>();
        var second = new List<bool>();
        var completions = new List<string>();
        using var disposing = state.IsExpandedChanged.Subscribe(
            expanded =>
            {
                first.Add(expanded);
                state.Collapse();
                state.Dispose();
            },
            () => completions.Add("first"));
        using var recording = state.IsExpandedChanged.Subscribe(second.Add, () => completions.Add("second"));

        state.Expand();
        state.Dispose();

        first.Should().Equal(true);
        second.Should().NotContain(false);
        completions.Should().Equal("first", "second");
        state.IsExpanded.Should().BeFalse();
    }

    [Fact]
    public async Task A_Change_On_Another_Thread_During_A_Delivery_Waits_And_Is_Not_Lost()
    {
        using var state = new ExpandableState();
        using var delivering = new ManualResetEventSlim();
        using var release = new ManualResetEventSlim();
        using var holding = state.IsExpandedChanged.Subscribe(expanded =>
        {
            if (!expanded) return;
            delivering.Set();
            release.Wait(Liveness.HangGuard).Should().BeTrue();
        });
        var seen = new List<bool>();
        using var recording = state.IsExpandedChanged.Subscribe(seen.Add);

        var expand = Task.Run(state.Expand);
        try
        {
            delivering.Wait(Liveness.HangGuard).Should().BeTrue();
            state.Collapse();
            state.IsExpanded.Should().BeFalse();
        }
        finally
        {
            release.Set();
        }

        await expand.WaitAsync(Liveness.HangGuard);
        seen.Should().Equal(true, false);
    }
}
