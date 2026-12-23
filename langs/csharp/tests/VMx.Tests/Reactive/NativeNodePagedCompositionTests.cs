using System.Collections.ObjectModel;
using FluentAssertions;
using VMx.Collections;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native nodes of <see cref="PagedComposition{TVM}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodePagedCompositionTests : NativeTrackingTests
{
    private static List<string> Items() => ["a", "b", "c", "d", "e"];

    private static Action<Action> Observe(PagedComposition<string> pages)
        => callback => pages.PropertyChanged += (_, _) => callback();

    [Fact]
    public void PageSize_And_IsPagingEnabled_Are_Announced_Once_Per_Change()
    {
        // R15.1, R15.2.
        var pages = new PagedComposition<string>(Items(), 2);
        AssertFollowed(() => pages.PageSize, Observe(pages), (() => pages.PageSize = 3, 3), (() => pages.PageSize = 0, 0));
        AssertFollowed(() => pages.IsPagingEnabled, Observe(pages),
            (() => pages.PageSize = 1, true), (() => pages.PageSize = 0, false));
    }

    [Fact]
    public void PageCount_Follows_The_Page_Size_And_A_Refresh()
    {
        // R15.1, R15.2.
        var items = Items();
        var pages = new PagedComposition<string>(items, 2);
        AssertFollowed(() => pages.PageCount, Observe(pages),
            (() => pages.PageSize = 1, 5),
            (() =>
            {
                items.RemoveAt(4);
                pages.Refresh();
            }, 4));
    }

    [Fact]
    public void CurrentPageIndex_Is_Announced_Once_By_Every_Move_And_Clamp()
    {
        // R15.1, R15.2.
        var items = Items();
        var pages = new PagedComposition<string>(items, 2);
        AssertFollowed(() => pages.CurrentPageIndex, Observe(pages),
            (pages.MoveToLastPage, 2),
            (pages.MoveToPreviousPage, 1),
            (pages.MoveToNextPage, 2),
            (pages.MoveToFirstPage, 0),
            (() => pages.CurrentPageIndex = 2, 2),
            (() => pages.PageSize = 3, 1),
            (() =>
            {
                items.RemoveRange(1, 4);
                pages.Refresh();
            }, 0));
    }

    [Fact]
    public void Items_And_Count_Are_Announced_Once_At_Every_Change_That_Announces_Items()
    {
        // R15.1: Count is never announced on its own; it reads the node of Items.
        var items = Items();
        var pages = new PagedComposition<string>(items, 2);
        AssertFollowed(() => string.Join(",", pages.Items), Observe(pages),
            (pages.MoveToNextPage, "c,d"),
            (() => pages.PageSize = 1, "b"),
            (() =>
            {
                items[1] = "x";
                pages.Refresh();
            }, "x"));
        AssertFollowed(() => pages.Count, Observe(pages),
            (() => pages.PageSize = 3, 2),
            (pages.MoveToFirstPage, 3),
            (() =>
            {
                items.RemoveRange(1, 4);
                pages.Refresh();
            }, 1));
    }

    [Fact]
    public void A_Page_Size_Change_Commits_All_Six_Nodes_In_One_Write()
    {
        // R15.2: a computed over all six evaluates once and is announced once,
        // and each node alone is committed too.
        var hub = new MessageHub();
        var pages = new PagedComposition<string>(Items(), 2);
        pages.MoveToLastPage();
        var all = new Watch<string>(hub, () =>
            $"{pages.PageSize} {pages.IsPagingEnabled} {pages.PageCount} {pages.CurrentPageIndex} {string.Join(",", pages.Items)} {pages.Count}",
            "all");
        var single = new Func<object>[]
        {
            () => pages.PageSize, () => pages.IsPagingEnabled, () => pages.PageCount, () => pages.CurrentPageIndex,
            () => string.Join(",", pages.Items), () => pages.Count,
        }.Select((read, index) => new Watch<object>(hub, read, $"node{index}")).ToArray();

        pages.PageSize = 0;
        all.Announced.Should().Equal("0 False 1 0 a,b,c,d,e 5");
        all.Evaluations.Should().Be(2);
        single.Select(watch => watch.Announced.Single()).Should().Equal(0, false, 1, 0, "a,b,c,d,e", 5);
        single.Should().OnlyContain(watch => watch.Evaluations == 2);
    }

    [Fact]
    public void A_Change_Of_An_Observed_Source_Commits_PageCount_Items_And_Count()
    {
        // R15.1: the source-change path, over a source that is no VMx collection.
        var source = new ObservableCollection<string>(Items());
        var pages = new PagedComposition<string>(source, 2);
        pages.MoveToLastPage();
        AssertFollowed(() => $"{pages.PageCount} {pages.CurrentPageIndex} {string.Join(",", pages.Items)} {pages.Count}",
            Observe(pages),
            (() => source.Add("f"), "3 2 e,f 2"),
            (source.Clear, "0 0  0"));
        AssertHoldsTheDrain(Observe(pages), () => source.Add("g"), () => pages.PageSize = 1, pages.Refresh);
    }

    [Fact]
    public void A_Failing_Observer_Of_A_Dependent_Reaches_Neither_The_Observed_Source_Nor_Its_Later_Handlers()
    {
        // R16.10: the source causes the change, so the failure goes to the stream-fed route.
        using var reports = new StreamFedReports();
        var source = new ObservableCollection<string>(Items());
        var pages = new PagedComposition<string>(source, 2);
        var later = 0;
        source.CollectionChanged += (_, _) => later++;
        var count = new Watch<int>(new MessageHub(), () => pages.PageCount);
        count.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");

        source.Clear();
        later.Should().Be(1);
        count.Announced.Should().Equal(0);
        reports.Messages.Should().Equal("observer failed");
    }

    [Fact]
    public void The_Pager_Of_A_VMx_List_And_The_List_Settle_Once()
    {
        // R15.2: the source's mutation is one write with the pager's.
        var source = new ObservableList<string>();
        var pages = new PagedComposition<string>(source, 1);
        var count = new Watch<int>(new MessageHub(), () => pages.PageCount);

        source.Add("a");
        count.Announced.Should().Equal(1);
        count.Evaluations.Should().Be(2);
    }

    [Fact]
    public void A_Paging_Call_Whose_Source_Fails_Leaves_No_Stale_Computed()
    {
        // R15.2, R16.1: the page size is stored, and a refreshed source fails for every reader.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var fails = false;
        var pages = new PagedComposition<string>(Failing(), 1);
        var size = new Watch<int>(hub, () => pages.PageSize, "size");
        var count = new Watch<int>(hub, () => pages.PageCount, "count");
        fails = true;

        FluentActions.Invoking(pages.Refresh).Should().Throw<InvalidOperationException>().WithMessage("source failed");
        FluentActions.Invoking(() => count.Value).Should().Throw<InvalidOperationException>().WithMessage("source failed");
        FluentActions.Invoking(() => pages.PageSize = 2).Should().Throw<InvalidOperationException>();
        pages.PageSize.Should().Be(2);
        size.Announced.Should().Equal(2);

        IEnumerable<string> Failing()
        {
            if (fails) throw new InvalidOperationException("source failed");
            yield return "a";
        }
    }

    [Fact]
    public void A_Disposed_Pager_Keeps_No_Node_And_Commits_Nothing()
    {
        // R15.1, ADR-0214.
        var pages = new PagedComposition<string>(Items(), 2);
        var size = new Watch<int>(new MessageHub(), () => pages.PageSize);

        pages.Dispose();
        pages.PageSize = 3;
        pages.Refresh();
        NativeNodes.HasTable(pages).Should().BeFalse();
        size.Evaluations.Should().Be(1);
    }
}
