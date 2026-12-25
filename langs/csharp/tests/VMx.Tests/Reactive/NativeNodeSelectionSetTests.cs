using FluentAssertions;
using VMx.Collections;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="SelectionSet{TKey}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeSelectionSetTests : NativeTrackingTests
{
    private static Action<Action> Observe(SelectionSet<string> set)
        => callback => set.Changed.Subscribe(_ => callback());

    [Fact]
    public void Items_Is_Announced_Once_Per_Operation()
    {
        // R15.1, R15.2.
        var set = new SelectionSet<string>();
        AssertFollowed(() => string.Join(",", set.Items), Observe(set),
            (() => set.Add("a"), "a"),
            (() => set.Toggle("b"), "a,b"),
            (() => set.Toggle("a"), "b"),
            (() => set.AddRange(["c", "d"]), "b,c,d"),
            (() => set.Replace(["d", "e"]), "d,e"),
            (() => set.Retain(key => key == "e"), "e"),
            (() => set.Remove("e"), ""),
            (() => set.Add("f"), "f"),
            (set.Clear, ""));
    }

    [Fact]
    public void Count_And_Contains_Read_The_Same_Node()
    {
        // R15.1.
        var set = new SelectionSet<string>();
        AssertFollowed(() => set.Count, Observe(set), (() => set.AddRange(["a", "b"]), 2), (set.Clear, 0));
        AssertFollowed(() => set.Contains("a"), Observe(set), (() => set.Add("a"), true), (() => set.Remove("a"), false));
    }

    [Fact]
    public void Each_Operation_Holds_The_Drain_And_One_Without_A_Change_Commits_Nothing()
    {
        // R15.2.
        var set = new SelectionSet<string>();
        AssertHoldsTheDrain(Observe(set), () => set.Add("a"), () => set.Toggle("b"), () => set.Replace(["c"]), set.Clear);

        set.Add("a");
        var count = new Watch<int>(new MessageHub(), () => set.Count);
        set.Add("a");
        set.Remove("absent");
        set.Replace(["a"]);
        count.Evaluations.Should().Be(1);
    }

    [Fact]
    public void A_Re_Entrant_Change_Commits_Where_It_Is_Made()
    {
        // R15.2: before its value, which waits behind the one being delivered.
        var set = new SelectionSet<string>();
        var count = new Watch<int>(new MessageHub(), () => set.Count);
        var seen = new List<int>();
        set.Changed.Subscribe(items =>
        {
            if (items.Count != 1) return;
            set.Add("b");
            seen.Add(count.Value);
        });

        set.Add("a");
        seen.Should().Equal(2);
        count.Announced.Should().Equal(2);
    }

    [Fact]
    public void Disposal_Commits_The_Emptied_Set_And_Drops_The_Node()
    {
        // R15.1.
        var set = new SelectionSet<string>();
        set.Add("a");
        var count = new Watch<int>(new MessageHub(), () => set.Count);

        set.Dispose();
        count.Announced.Should().Equal(0);
        NativeNodes.HasTable(set).Should().BeFalse();
    }
}
