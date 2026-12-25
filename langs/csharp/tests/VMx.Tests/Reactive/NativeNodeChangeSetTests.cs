using FluentAssertions;
using VMx.Collections;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="ChangeSet{TKey}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeChangeSetTests : NativeTrackingTests
{
    private static Action<Action> Observe(ChangeSet<string> changes)
        => callback => changes.Pending.Subscribe(_ => callback());

    [Fact]
    public void Count_And_IsEmpty_Are_Announced_Once_Per_Change()
    {
        // R15.1, R15.2.
        var changes = new ChangeSet<string>();
        AssertFollowed(() => changes.Count, Observe(changes),
            (() => changes.MarkAdded("a"), 1),
            (() => changes.MarkChanged("b"), 2),
            (() => changes.MarkRemoved("a"), 1),
            (() => changes.Take(), 0));
        AssertFollowed(() => changes.IsEmpty, Observe(changes),
            (() => changes.MarkRemoved("a"), false), (() => changes.Take(), true));
        AssertHoldsTheDrain(Observe(changes), () => changes.MarkAdded("a"));
    }

    [Fact]
    public void A_Mark_That_Keeps_The_Number_Of_Keys_And_An_Empty_Take_Commit_Nothing()
    {
        // R15.2.
        var changes = new ChangeSet<string>();
        changes.MarkChanged("a");
        var count = new Watch<int>(new MessageHub(), () => changes.Count);

        changes.MarkRemoved("a");
        count.Evaluations.Should().Be(1);
        changes.Take();
        changes.Take();
        count.Evaluations.Should().Be(2);
        count.Announced.Should().Equal(0);
    }

    [Fact]
    public void Disposal_Commits_The_Emptied_Set_And_Drops_The_Node()
    {
        // R15.1.
        var changes = new ChangeSet<string>();
        changes.MarkAdded("a");
        var empty = new Watch<bool>(new MessageHub(), () => changes.IsEmpty);

        changes.Dispose();
        empty.Announced.Should().Equal(true);
        NativeNodes.HasTable(changes).Should().BeFalse();
    }
}
