using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native nodes of <see cref="ChoiceState{T}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeChoiceStateTests : NativeTrackingTests
{
    private static Action<Action> Observe(ChoiceState<string> choice)
        => callback => choice.CurrentChanged.Subscribe(_ => callback());

    private static string Enabled(ChoiceState<string> choice)
        => string.Join(",", choice.Options.Where(row => row.IsEnabled).Select(row => row.Value));

    [Fact]
    public void Current_And_Options_Are_Announced_Once_Per_Effective_Change()
    {
        // R15.1, R15.2.
        var choice = new ChoiceState<string>(["a", "b", "c"]);
        AssertFollowed(() => choice.Current, Observe(choice),
            (() => choice.Select("b"), "b"), (() => choice.SelectCommand.Execute("a"), "a"));
        AssertFollowed(() => choice.Options.Single(row => row.IsCurrent).Label, Observe(choice),
            (() => choice.Select("c"), "c"), (() => choice.Select("a"), "a"));
        AssertHoldsTheDrain(Observe(choice), () => choice.Select("b"));
    }

    [Fact]
    public void A_Re_Entrant_Change_Commits_Where_It_Is_Made()
    {
        // R15.2: before its value, which waits behind the one being delivered.
        var choice = new ChoiceState<string>(["a", "b", "c"]);
        var current = new Watch<string>(new MessageHub(), () => choice.Current);
        var seen = new List<string>();
        choice.CurrentChanged.Subscribe(value =>
        {
            if (value != "b") return;
            choice.Select("c");
            seen.Add(current.Value);
        });

        choice.Select("b");
        seen.Should().Equal("c");
        current.Announced.Should().Equal("c");
    }

    [Fact]
    public void Disposal_Commits_The_Rows_And_Drops_The_Nodes()
    {
        // R15.1: no option is enabled any more, and the current value stays.
        var choice = new ChoiceState<string>(["a", "b"]);
        var enabled = new Watch<string>(new MessageHub(), () => Enabled(choice));
        var current = new Watch<string>(new MessageHub(), () => choice.Current);

        choice.Dispose();
        enabled.Announced.Should().Equal("");
        current.Evaluations.Should().Be(1);
        NativeNodes.HasTable(choice).Should().BeFalse();
    }
}
