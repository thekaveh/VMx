using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-086 and COL-087 — PagedComposition&lt;TVM&gt; page commands and explicit refresh
/// (spec/21-collections.md §5.1, §5.2 and §5.6; ADR-0308).
/// COL-086: each page command's CanExecute follows its predicate, fires CanExecuteChanged after a
/// pager change, and is inert after disposal.
/// COL-087: Refresh re-reads an unobserved source, clamps the index and publishes; after disposal it
/// changes nothing.
/// </summary>
public class COL_086_to_087_PagedCompositionCommandsTests
{
    // ── COL-086 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-086: MoveToFirstPageCommand is enabled only past the first page and runs MoveToFirstPage.
    ///
    /// Given an observed 8-item source with PageSize == 3 (PageCount == 3) on page 0,
    /// Then CanExecute is false; after MoveToLastPage it is true, and Execute moves to page 0.
    /// When PageSize changes so that the index clamps to 0, or the observed source shrinks to one page,
    /// Then CanExecute is false again.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_MoveToFirstPageCommand_TracksIndexAboveZero_AndMovesToFirstPage()
    {
        var source = Numbers(8);
        using var sut = new PagedComposition<int>(source, pageSize: 3);
        var command = sut.MoveToFirstPageCommand;

        command.CanExecute(null).Should().BeFalse("page 0 is the first page");

        sut.MoveToLastPage();
        command.CanExecute(null).Should().BeTrue();
        command.Execute(null);
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();

        sut.MoveToLastPage();
        sut.PageSize = 8;   // PageCount 1: the index clamps to 0
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();

        sut.PageSize = 3;   // PageCount 3 again, index still 0
        sut.MoveToLastPage();
        command.CanExecute(null).Should().BeTrue();
        ShrinkTo(source, 3);   // observed: PageCount 1, the index clamps to 0
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();
    }

    /// <summary>
    /// COL-086: MoveToPreviousPageCommand is enabled only past the first page and runs MoveToPreviousPage.
    ///
    /// Given an 8-item source with PageSize == 3 on page 0,
    /// Then CanExecute is false; after MoveToNextPage it is true, and Execute moves back to page 0,
    /// after which Execute is a gated no-op.
    /// When PageSize changes so that the index clamps to 0, the command is false again.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_MoveToPreviousPageCommand_TracksIndexAboveZero_AndMovesToPreviousPage()
    {
        var source = Numbers(8);
        using var sut = new PagedComposition<int>(source, pageSize: 3);
        var command = sut.MoveToPreviousPageCommand;

        command.CanExecute(null).Should().BeFalse("page 0 has no previous page");

        sut.MoveToNextPage();
        command.CanExecute(null).Should().BeTrue();
        command.Execute(null);
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();

        command.Execute(null);   // disabled: gated, no move
        sut.CurrentPageIndex.Should().Be(0);

        sut.MoveToLastPage();
        sut.PageSize = 8;   // PageCount 1: the index clamps to 0
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();
    }

    /// <summary>
    /// COL-086: MoveToNextPageCommand is enabled before the last page and runs MoveToNextPage.
    ///
    /// Given a 3-item source with PageSize == 3 (one page), the command is false.
    /// When the observed source grows to two pages, the command is true and fires CanExecuteChanged.
    /// Execute moves to page 1, where the command is false; a PageSize change to 1 enables it again,
    /// and a PageSize change to 4 clamps the index to 0 and disables it.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_MoveToNextPageCommand_TracksPageBeforeLast_AndMovesToNextPage()
    {
        var source = Numbers(3);
        using var sut = new PagedComposition<int>(source, pageSize: 3);
        var command = sut.MoveToNextPageCommand;
        var raised = 0;
        command.CanExecuteChanged += (_, _) => raised++;

        command.CanExecute(null).Should().BeFalse("one page has no next page");

        source.Add(3);   // observed growth: PageCount 2
        command.CanExecute(null).Should().BeTrue();
        raised.Should().BeGreaterThan(0);

        command.Execute(null);
        sut.CurrentPageIndex.Should().Be(1);
        command.CanExecute(null).Should().BeFalse();

        command.Execute(null);   // disabled: gated, no move
        sut.CurrentPageIndex.Should().Be(1);

        sut.PageSize = 1;   // PageCount 4: index 1 is before the last page
        command.CanExecute(null).Should().BeTrue();

        sut.PageSize = 4;   // PageCount 1: the index clamps to 0
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();
    }

    /// <summary>
    /// COL-086: MoveToLastPageCommand is enabled before the last page and runs MoveToLastPage.
    ///
    /// Given an 8-item source with PageSize == 3 on page 0, the command is true; Execute moves to page 2,
    /// where it is false and Execute is a gated no-op.
    /// When the observed source shrinks to one page, the index clamps to 0 and the command is false;
    /// when it grows back to three pages, the command is true again.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_MoveToLastPageCommand_TracksPageBeforeLast_AndMovesToLastPage()
    {
        var source = Numbers(8);
        using var sut = new PagedComposition<int>(source, pageSize: 3);
        var command = sut.MoveToLastPageCommand;

        command.CanExecute(null).Should().BeTrue("page 0 of 3 has a later page");
        command.Execute(null);
        sut.CurrentPageIndex.Should().Be(2);
        command.CanExecute(null).Should().BeFalse();

        command.Execute(null);   // disabled: gated, no move
        sut.CurrentPageIndex.Should().Be(2);

        ShrinkTo(source, 3);   // observed: PageCount 1, the index clamps to 0
        sut.CurrentPageIndex.Should().Be(0);
        command.CanExecute(null).Should().BeFalse();

        for (var i = 0; i < 6; i++) source.Add(100 + i);   // 9 items: PageCount 3
        command.CanExecute(null).Should().BeTrue();
    }

    /// <summary>
    /// COL-086: every page command raises CanExecuteChanged after a move, a PageSize change and an
    /// observed source change that changes CurrentPageIndex or PageCount.
    ///
    /// Given an observed 8-item source with PageSize == 3 and four page commands,
    /// When the pager moves, changes PageSize, and sees its source shrink,
    /// Then each command raises CanExecuteChanged at least once in each step.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_EveryPageCommand_RaisesCanExecuteChanged_AfterEachPagerChange()
    {
        var source = Numbers(8);
        using var sut = new PagedComposition<int>(source, pageSize: 3);
        var commands = new[]
        {
            sut.MoveToFirstPageCommand,
            sut.MoveToPreviousPageCommand,
            sut.MoveToNextPageCommand,
            sut.MoveToLastPageCommand,
        };
        var raised = new int[commands.Length];
        for (var i = 0; i < commands.Length; i++)
        {
            var index = i;
            commands[i].CanExecuteChanged += (_, _) => raised[index]++;
        }

        void Step(Action change, string because)
        {
            Array.Clear(raised, 0, raised.Length);
            change();
            for (var i = 0; i < commands.Length; i++)
                raised[i].Should().BeGreaterThan(0, $"{because}: command {i}");
        }

        Step(() => sut.MoveToLastPage(), "a move changes CurrentPageIndex");
        Step(() => sut.PageSize = 8, "a PageSize change clamps CurrentPageIndex and PageCount");
        Step(() => sut.PageSize = 3, "a PageSize change raises PageCount");
        Step(() => ShrinkTo(source, 5), "an observed shrink changes PageCount");
    }

    /// <summary>
    /// COL-086: over an unobserved source, Refresh re-evaluates every page command and fires CanExecuteChanged.
    ///
    /// Given an unobserved 10-item source with PageSize == 3 on index 2 (PageCount 4), every command is true,
    /// When the source shrinks to 3 items with no notice, nothing is published or raised,
    /// Then Refresh clamps the index to 0, each command's CanExecute is false, and each command raised once or more.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_AfterRefresh_EveryPageCommand_MatchesItsPredicate_AndRaisesCanExecuteChanged()
    {
        var items = Enumerable.Range(0, 10).ToList();
        using var sut = new PagedComposition<int>(new FactorySource<int>(() => items), pageSize: 3);
        sut.CurrentPageIndex = 2;
        var commands = new[]
        {
            sut.MoveToFirstPageCommand,
            sut.MoveToPreviousPageCommand,
            sut.MoveToNextPageCommand,
            sut.MoveToLastPageCommand,
        };
        commands.Select(c => c.CanExecute(null)).Should().AllBeEquivalentTo(true);

        var raised = new int[commands.Length];
        for (var i = 0; i < commands.Length; i++)
        {
            var index = i;
            commands[i].CanExecuteChanged += (_, _) => raised[index]++;
        }

        items.RemoveRange(3, 7);   // 3 items: PageCount 1, unobserved
        raised.Should().OnlyContain(count => count == 0, "an unobserved source raises nothing before Refresh");

        sut.Refresh();

        sut.CurrentPageIndex.Should().Be(0);
        commands.Select(c => c.CanExecute(null)).Should().AllBeEquivalentTo(false);
        for (var i = 0; i < commands.Length; i++)
            raised[i].Should().BeGreaterThan(0, $"command {i}");
    }

    /// <summary>
    /// COL-086: after disposal every page command is inert, and a command first read after disposal is inert too.
    ///
    /// Given a pager with two commands read before disposal,
    /// When the pager is disposed,
    /// Then both commands report CanExecute false and Execute changes nothing, and a command first read
    /// after disposal is also inert.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_AfterDispose_EveryPageCommand_IsInert()
    {
        var source = Numbers(8);
        var sut = new PagedComposition<int>(source, pageSize: 3);
        var first = sut.MoveToFirstPageCommand;
        var next = sut.MoveToNextPageCommand;
        sut.MoveToNextPage();   // index 1
        sut.Dispose();

        first.CanExecute(null).Should().BeFalse();
        next.CanExecute(null).Should().BeFalse();
        first.Execute(null);
        next.Execute(null);
        sut.CurrentPageIndex.Should().Be(1);

        var late = sut.MoveToLastPageCommand;
        late.CanExecute(null).Should().BeFalse();
        late.Execute(null);
        sut.CurrentPageIndex.Should().Be(1);
    }

    /// <summary>
    /// COL-086: each page command is built on its first read and the same instance is returned after that.
    ///
    /// Given a pager,
    /// When each command is read twice,
    /// Then the two reads return the same instance.
    /// </summary>
    [Fact, Trait("Conformance", "COL-086")]
    public void COL_086_PageCommands_AreBuiltOnce_AndCached()
    {
        using var sut = new PagedComposition<int>(Numbers(3), pageSize: 3);

        sut.MoveToFirstPageCommand.Should().BeSameAs(sut.MoveToFirstPageCommand);
        sut.MoveToPreviousPageCommand.Should().BeSameAs(sut.MoveToPreviousPageCommand);
        sut.MoveToNextPageCommand.Should().BeSameAs(sut.MoveToNextPageCommand);
        sut.MoveToLastPageCommand.Should().BeSameAs(sut.MoveToLastPageCommand);
    }

    // ── COL-087 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-087: Refresh clamps CurrentPageIndex after an unobserved source shrinks, and publishes
    /// PageCount, CurrentPageIndex and Items.
    ///
    /// Given an unobserved 10-item source with PageSize == 3 on index 3 (PageCount 4),
    /// When the source shrinks to 5 items with no notice, nothing is published,
    /// Then Refresh gives PageCount == 2, clamps CurrentPageIndex to 1, makes Items [3, 4],
    /// and publishes PageCount, CurrentPageIndex and Items once each, in that order.
    /// </summary>
    [Fact, Trait("Conformance", "COL-087")]
    public void COL_087_Refresh_ClampsIndex_AndPublishesPageCountAndItems_AfterUnobservedShrink()
    {
        var items = Enumerable.Range(0, 10).ToList();
        using var sut = new PagedComposition<int>(new FactorySource<int>(() => items), pageSize: 3);
        sut.CurrentPageIndex = 3;
        sut.PageCount.Should().Be(4);

        var notified = new List<string>();
        sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);

        items.RemoveRange(5, 5);   // 5 items: PageCount 2
        notified.Should().BeEmpty("an unobserved source publishes nothing until Refresh");

        sut.Refresh();

        sut.PageCount.Should().Be(2);
        sut.CurrentPageIndex.Should().Be(1);
        sut.Items.Should().Equal(3, 4);
        notified.Should().Equal("PageCount", "CurrentPageIndex", "Items");
    }

    /// <summary>
    /// COL-087: Refresh publishes CurrentPageIndex only when the clamp moved it.
    ///
    /// Given an unobserved 10-item source with PageSize == 3 on index 1,
    /// When the source shrinks to 9 items and Refresh is called,
    /// Then PageCount == 3, CurrentPageIndex stays 1, and only PageCount and Items are published.
    /// </summary>
    [Fact, Trait("Conformance", "COL-087")]
    public void COL_087_Refresh_PublishesCurrentPageIndex_OnlyWhenItMoved()
    {
        var items = Enumerable.Range(0, 10).ToList();
        using var sut = new PagedComposition<int>(new FactorySource<int>(() => items), pageSize: 3);
        sut.CurrentPageIndex = 1;

        var notified = new List<string>();
        sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);

        items.RemoveAt(9);   // 9 items: PageCount 3, index 1 is still valid
        sut.Refresh();

        sut.PageCount.Should().Be(3);
        sut.CurrentPageIndex.Should().Be(1);
        notified.Should().Equal("PageCount", "Items");
    }

    /// <summary>
    /// COL-087: after disposal, Refresh changes nothing and publishes nothing.
    ///
    /// Given a pager on index 3 over an unobserved 10-item source, disposed,
    /// When the source shrinks to 3 items and Refresh is called,
    /// Then CurrentPageIndex stays 3 and no PropertyChanged event is published.
    /// </summary>
    [Fact, Trait("Conformance", "COL-087")]
    public void COL_087_Refresh_AfterDispose_ChangesNothing_AndPublishesNothing()
    {
        var items = Enumerable.Range(0, 10).ToList();
        var sut = new PagedComposition<int>(new FactorySource<int>(() => items), pageSize: 3);
        sut.CurrentPageIndex = 3;

        var notified = new List<string>();
        sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);
        sut.Dispose();

        items.RemoveRange(3, 7);
        sut.Refresh();

        sut.CurrentPageIndex.Should().Be(3);
        notified.Should().BeEmpty();
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    private static ObservableList<int> Numbers(int count)
    {
        var list = new ObservableList<int>();
        for (var i = 0; i < count; i++) list.Add(i);
        return list;
    }

    private static void ShrinkTo(ObservableList<int> list, int count)
    {
        while (list.Count > count) list.RemoveAt(list.Count - 1);
    }

    /// <summary>
    /// An unobserved source that reads a live list through a factory, so PagedComposition
    /// cannot observe its changes.
    /// </summary>
    private sealed class FactorySource<T>(Func<IReadOnlyList<T>> factory) : IEnumerable<T>
    {
        public IEnumerator<T> GetEnumerator() => factory().GetEnumerator();
        System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();
    }
}
