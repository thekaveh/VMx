using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native nodes of <see cref="FilteredCompositeVM{VM}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeFilteredCompositeVMTests : NativeTrackingTests
{
    /// <summary>A source with the rows "a" and "b", and a view over it.</summary>
    private static (CompositeVM<ComponentVM> Source, FilteredCompositeVM<ComponentVM> View) Filtered()
    {
        var hub = new MessageHub();
        var source = List(hub);
        source.Add(Row(hub, "a"));
        source.Add(Row(hub, "b"));
        return (source, new FilteredCompositeVM<ComponentVM>(source));
    }

    private static Action<Action> Changed(FilteredCompositeVM<ComponentVM> view)
        => callback => view.Changed += (_, _) => callback();

    private static Action<Action> Reset(FilteredCompositeVM<ComponentVM> view)
        => callback => view.CollectionChanged += (_, _) => callback();

    private static string Names(IEnumerable<ComponentVM> rows) => string.Join(",", rows.Select(row => row.Name));

    [Fact]
    public void Visible_Is_Announced_Once_Per_Recompute()
    {
        // R15.1, R15.2.
        var (source, view) = Filtered();
        var hidden = "a";
        AssertFollowed(() => Names(view.Visible), Reset(view),
            (() => source.Add(Row(new MessageHub(), "c")), "a,b,c"),
            (() => view.SetPredicate(row => row.Name != hidden), "b,c"),
            (() => view.SetComparer(Comparer<ComponentVM>.Create((x, y) => string.CompareOrdinal(y.Name, x.Name))), "c,b"),
            (() =>
            {
                hidden = "b";
                view.Refresh();
            }, "c,a"),
            (() => source.RemoveAt(0), "c"));
        AssertHoldsTheDrain(Changed(view), view.Refresh, () => source.Add(Row(new MessageHub(), "d")));
    }

    [Fact]
    public void The_Counts_And_The_Enumeration_Follow_Visible()
    {
        // R15.1.
        var (source, view) = Filtered();
        AssertFollowed(() => view.VisibleCount, Changed(view),
            (() => source.Add(Row(new MessageHub(), "c")), 3), (() => view.SetPredicate(_ => false), 0));
        AssertFollowed(() => ((IReadOnlyCollection<ComponentVM>)view).Count, Changed(view), (() => view.SetPredicate(_ => true), 3));
        AssertFollowed(() => Names(view), Changed(view), (() => view.SetPredicate(row => row.Name == "b"), "b"));
    }

    [Fact]
    public void Current_Is_Announced_Once_Per_Effective_Change()
    {
        // R15.1, R15.2: by the cursor, and by a recompute that moves it.
        var (source, view) = Filtered();
        AssertFollowed(() => view.Current?.Name, Changed(view),
            (view.MoveToNextVisible, "b"), (() => view.SetCurrent(null), null), (view.Refresh, "a"),
            (view.MoveToLastVisible, "b"), (view.MoveToPreviousVisible, "a"), (() => source.RemoveAt(0), "b"));
        AssertHoldsTheDrain(Changed(view), () => view.SetCurrent(null));

        var current = new Watch<string?>(new MessageHub(), () => view.Current?.Name);
        view.Refresh();
        view.SetPredicate(_ => true);
        current.Announced.Should().Equal(["b"], "the second recompute keeps the current item");
        current.Evaluations.Should().Be(2);
    }

    [Fact]
    public void The_Scores_Of_A_Scored_View_Are_Followed_By_RefreshScores()
    {
        // R15.1, R15.2.
        var (source, _) = Filtered();
        var scores = new Dictionary<string, double?> { ["a"] = 1, ["b"] = 2 };
        var view = new ScoredFilteredCompositeVM<ComponentVM>(source, row => scores[row.Name]);
        AssertFollowed(() => Names(view.Visible), Changed(view), (() =>
        {
            scores["b"] = null;
            view.RefreshScores();
        }, "a"));
    }

    [Fact]
    public void A_Frame_That_Builds_A_View_Does_Not_Depend_On_Its_Source_Or_Predicate()
    {
        // R5.7.
        var hub = new MessageHub();
        var (source, _) = Filtered();
        var other = new SourceVM(hub, "other");
        var built = new Watch<bool>(hub, () => new FilteredCompositeVM<ComponentVM>(source, _ => other.N >= 0).Wrap);

        source.Add(Row(hub, "c"));
        other.N = 5;
        built.Evaluations.Should().Be(1);
    }

    [Fact]
    public void Disposal_Drops_The_Nodes()
    {
        // R15.1: the frozen projection does not change.
        var (_, view) = Filtered();
        var count = new Watch<int>(new MessageHub(), () => view.VisibleCount);

        view.Dispose();
        count.Evaluations.Should().Be(1);
        NativeNodes.HasTable(view).Should().BeFalse();
        new Watch<int>(new MessageHub(), () => view.VisibleCount).Sources().Should().BeEmpty();
    }
}
