using FluentAssertions;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Services;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-016..COL-021, COL-074, COL-084 and COL-085 — PagedComposition&lt;TVM&gt;,
/// including a filtered view as its source (spec/06 §9, spec/21 §5.5, ADR-0305).
/// COL-084: a filtered view publishes one collection Reset per recompute.
/// COL-085: a pager over a filtered view follows Visible.
/// See spec/21-collections.md §5 and ADR-0023.
/// </summary>
public class COL_016_to_021_PagedCompositionTests
{
    // ── COL-016 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-016: PagedComposition clamps CurrentPageIndex when source shrinks.
    ///
    /// Given a PagedComposition wrapping a 10-item source with PageSize == 3
    /// and CurrentPageIndex == 2 (last page)
    /// When items are removed from the source until 4 items remain (2 full pages)
    /// Then PageCount == 2 and CurrentPageIndex is clamped to 1.
    /// </summary>
    [Fact, Trait("Conformance", "COL-016")]
    public void COL_016_ClampsCurrentPageIndex_WhenSourceShrinks()
    {
        // Arrange: 10-item source, PageSize=3 → PageCount=4 (ceil(10/3))
        var source = new ObservableList<string>();
        for (int i = 0; i < 10; i++) source.Add($"item{i}");

        using var sut = new PagedComposition<string>(source, pageSize: 3);
        sut.PageCount.Should().Be(4);   // ceil(10/3) = 4

        // Navigate to page index 2 (third page)
        sut.CurrentPageIndex = 2;
        sut.CurrentPageIndex.Should().Be(2);

        // Act: remove items until only 4 remain (indices 0..3)
        while (source.Count > 4) source.RemoveAt(source.Count - 1);

        // Assert: PageCount drops to 2 (ceil(4/3)) and index re-clamps to 1
        sut.PageCount.Should().Be(2);
        sut.CurrentPageIndex.Should().Be(1);
    }

    // ── COL-017 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-017: PagedComposition PageCount derivation under add and remove.
    ///
    /// Given PageSize == 5, source starts empty, then 5 items added, then 1 more.
    /// PageCount: 0 → 1 → 2. Removing 1 item → PageCount drops back to 1.
    /// </summary>
    [Fact, Trait("Conformance", "COL-017")]
    public void COL_017_PageCount_DerivationUnderAddAndRemove()
    {
        var source = new ObservableList<int>();
        using var sut = new PagedComposition<int>(source, pageSize: 5);

        // Empty source + paging enabled → PageCount == 0 (spec §5.4)
        sut.PageCount.Should().Be(0);

        // Add 5 items → exactly one page
        for (int i = 0; i < 5; i++) source.Add(i);
        sut.PageCount.Should().Be(1);

        // Add 1 more → 6 items → 2 pages
        source.Add(99);
        sut.PageCount.Should().Be(2);

        // Remove 1 item → 5 items → back to 1 page
        source.Remove(99);
        sut.PageCount.Should().Be(1);
    }

    // ── COL-018 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-018: PagedComposition navigation no-ops at bounds.
    ///
    /// Given PageSize==3 over an 8-item source (PageCount==3):
    /// MoveToFirstPage at index 0 is a no-op;
    /// MoveToLastPage at last page is a no-op;
    /// MoveToNextPage at last page is a no-op;
    /// MoveToPreviousPage at first page is a no-op.
    /// </summary>
    [Fact, Trait("Conformance", "COL-018")]
    public void COL_018_Navigation_NoOpsAtBounds()
    {
        var source = new ObservableList<int>();
        for (int i = 0; i < 8; i++) source.Add(i);

        using var sut = new PagedComposition<int>(source, pageSize: 3);
        sut.PageCount.Should().Be(3);   // ceil(8/3) = 3

        // MoveToFirstPage when already at 0 is a no-op
        sut.CurrentPageIndex.Should().Be(0);
        sut.MoveToFirstPage();
        sut.CurrentPageIndex.Should().Be(0);

        // MoveToPreviousPage at lower bound is a no-op
        sut.MoveToPreviousPage();
        sut.CurrentPageIndex.Should().Be(0);

        // Navigate to last page
        sut.MoveToLastPage();
        sut.CurrentPageIndex.Should().Be(2);

        // MoveToLastPage when already there is a no-op
        sut.MoveToLastPage();
        sut.CurrentPageIndex.Should().Be(2);

        // MoveToNextPage at upper bound is a no-op
        sut.MoveToNextPage();
        sut.CurrentPageIndex.Should().Be(2);
    }

    // ── COL-019 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-019: PagedComposition PageSize==0 passes through all items.
    ///
    /// Given a 7-item source with PageSize==0:
    /// IsPagingEnabled == false, PageCount == 1, CurrentPageIndex == 0,
    /// Items yields all 7 items.
    /// </summary>
    [Fact, Trait("Conformance", "COL-019")]
    public void COL_019_PageSizeZero_PassesThroughAllItems()
    {
        var source = new ObservableList<int>();
        for (int i = 0; i < 7; i++) source.Add(i);

        using var sut = new PagedComposition<int>(source, pageSize: 0);

        sut.IsPagingEnabled.Should().BeFalse();
        sut.PageCount.Should().Be(1);
        sut.CurrentPageIndex.Should().Be(0);
        sut.Items.Should().BeEquivalentTo(Enumerable.Range(0, 7));
    }

    // ── COL-020 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-020: PagedComposition empty-source behavior.
    ///
    /// Given an empty source with PageSize==5:
    /// PageCount == 0, CurrentPageIndex == 0, Items is empty,
    /// all four navigation verbs are no-ops.
    /// </summary>
    [Fact, Trait("Conformance", "COL-020")]
    public void COL_020_EmptySource_Behavior()
    {
        var source = new ObservableList<string>();
        using var sut = new PagedComposition<string>(source, pageSize: 5);

        sut.PageCount.Should().Be(0);
        sut.CurrentPageIndex.Should().Be(0);
        sut.Items.Should().BeEmpty();

        // All navigation verbs are no-ops — must not throw
        var act = () =>
        {
            sut.MoveToFirstPage();
            sut.MoveToPreviousPage();
            sut.MoveToNextPage();
            sut.MoveToLastPage();
        };
        act.Should().NotThrow();

        sut.CurrentPageIndex.Should().Be(0);
    }

    // ── COL-021 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-021: PagedComposition composition with SearchableState.
    ///
    /// Filter-first-then-page ordering (spec §6.1):
    /// PagedComposition takes the SearchableState filtered view as its source.
    /// PageCount is computed over the filtered count, not the total source count.
    /// </summary>
    [Fact, Trait("Conformance", "COL-021")]
    public void COL_021_CompositionWith_SearchableState()
    {
        // Source: 10 items. Items named "Alpha0".."Alpha3" start with 'A' (4 items);
        // the rest start with 'Z'.
        var items = new List<string>();
        for (int i = 0; i < 4; i++) items.Add($"Alpha{i}");
        for (int i = 0; i < 6; i++) items.Add($"Zeta{i}");

        // SearchableState: filter by items whose first char matches the search term
        // (empty term → all pass; "A" → only Alpha items pass).
        var searchable = new SearchableState<string>(
            items: () => items,
            predicate: (item, term) =>
                string.IsNullOrEmpty(term) || item.StartsWith(term, StringComparison.OrdinalIgnoreCase),
            debounce: TimeSpan.Zero);

        // Wire PagedComposition over the filtered view.
        // SearchableState.Filtered is an observable — we track the current snapshot.
        IReadOnlyList<string> filteredSnapshot = [];
        searchable.Filtered.Subscribe(snap => filteredSnapshot = snap);

        // PagedComposition takes a lazy-evaluated source: always reads from the
        // current filtered snapshot.
        using var sut = new PagedComposition<string>(
            source: new LazySource<string>(() => filteredSnapshot),
            pageSize: 3);

        // With empty search term all 10 items pass → ceil(10/3) = 4 pages
        sut.PageCount.Should().Be(4);

        // Apply search term "A" → only 4 Alpha items pass → ceil(4/3) = 2 pages
        searchable.SearchTerm = "A";
        searchable.Search();  // force synchronous recompute (debounce=0)

        // Notify the PagedComposition that its source changed (simulate via clamping)
        sut.CurrentPageIndex = sut.CurrentPageIndex; // no-op but triggers recalc
        sut.PageCount.Should().Be(2);   // ceil(4/3)

        // Page 0 should yield the first 3 filtered items
        sut.CurrentPageIndex = 0;
        var expectedPage0 = new List<string> { "Alpha0", "Alpha1", "Alpha2" };
        sut.Items.Should().BeEquivalentTo(expectedPage0);

        // Items on page 0 must NOT include any Zeta items
        sut.Items.Should().NotContain(s => s.StartsWith("Zeta"));
    }

    // ── COL-074 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-074: a page move clamps a stale CurrentPageIndex before it picks its target.
    ///
    /// Given a PagedComposition over a plain list (no change stream), PageSize == 3,
    /// and CurrentPageIndex == 3 (last page of 10 items),
    /// When the list shrinks to 5 items without the pager seeing it,
    /// Then each move lands on a page in [0, PageCount-1], shows that page's items,
    /// and publishes CurrentPageIndex and Items once.
    /// </summary>
    [Fact, Trait("Conformance", "COL-074")]
    public void COL_074_PageMoves_ClampStaleIndex_AfterUnobservedShrink()
    {
        var cases = new (string Name, Action<PagedComposition<int>> Move, int ExpectedIndex, int[] ExpectedItems)[]
        {
            ("MoveToFirstPage", p => p.MoveToFirstPage(), 0, new[] { 0, 1, 2 }),
            ("MoveToPreviousPage", p => p.MoveToPreviousPage(), 0, new[] { 0, 1, 2 }),
            ("MoveToNextPage", p => p.MoveToNextPage(), 1, new[] { 3, 4 }),
            ("MoveToLastPage", p => p.MoveToLastPage(), 1, new[] { 3, 4 }),
        };

        var expectedNotifications = new[] { "CurrentPageIndex", "Items" };

        foreach (var (name, move, expectedIndex, expectedItems) in cases)
        {
            // Arrange: a plain list is not observed. Ten items, PageSize 3, last page.
            var source = Enumerable.Range(0, 10).ToList();
            using var sut = new PagedComposition<int>(source, pageSize: 3);
            sut.MoveToLastPage();
            sut.CurrentPageIndex.Should().Be(3);

            // Act: the list shrinks to 5 items and the pager gets no notice.
            source.RemoveRange(5, 5);
            var notified = new List<string>();
            sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);
            move(sut);

            // Assert: the stored index is in range, the page shows its items,
            // and each changed property is published once.
            sut.CurrentPageIndex.Should().Be(expectedIndex, because: name);
            sut.Items.Should().Equal(expectedItems, because: name);
            notified.Should().Equal(expectedNotifications, because: name);
        }
    }

    /// <summary>COL-076: each paging trigger publishes its property sequence in order.</summary>
    [Fact, Trait("Conformance", "COL-076")]
    public void COL_076_Each_Paging_Trigger_Publishes_Its_Sequence_In_Order()
    {
        var source = new ObservableList<int>();
        for (var i = 0; i < 6; i++) source.Add(i);
        using var sut = new PagedComposition<int>(source, pageSize: 2);
        var names = new List<string>();
        sut.PropertyChanged += (_, e) => names.Add(e.PropertyName!);

        sut.PageSize = 2;
        sut.MoveToPreviousPage();
        names.Should().BeEmpty();

        sut.PageSize = 3;
        names.Should().Equal("PageSize", "IsPagingEnabled", "PageCount", "CurrentPageIndex", "Items");
        names.Clear();

        sut.MoveToNextPage();
        names.Should().Equal("CurrentPageIndex", "Items");
        names.Clear();

        source.Replace(0, 10);
        names.Should().Equal("PageCount", "Items");
        names.Clear();

        source.RemoveAt(5);
        source.RemoveAt(4);
        source.RemoveAt(3);
        names.Should().Equal("PageCount", "Items", "PageCount", "Items", "PageCount", "CurrentPageIndex", "Items");
    }

    // ── COL-085 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-085: a pager over a filtered view pages its Visible sequence and clamps on Reset.
    ///
    /// Given a filtered view over 10 source items and a PagedComposition over the view with
    /// PageSize == 3 and CurrentPageIndex == 3 (the last page),
    /// When a predicate leaves 4 visible items,
    /// Then PageCount == 2, CurrentPageIndex is clamped to 1, Items is the last visible item,
    /// and the pager publishes PageCount, CurrentPageIndex and Items once each.
    /// </summary>
    [Fact, Trait("Conformance", "COL-085")]
    public void COL_085_PagerOverFilteredView_PagesVisible_AndClampsOnReset()
    {
        var source = NamedSource(10);
        var view = new FilteredCompositeVM<ComponentVM>(source, _ => true);
        using var sut = new PagedComposition<ComponentVM>(view, pageSize: 3);
        sut.CurrentPageIndex = 3;
        sut.PageCount.Should().Be(4);
        sut.Items.Select(vm => vm.Name).Should().Equal("item9");

        var notified = new List<string>();
        sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);

        view.SetPredicate(vm => vm.Name is "item0" or "item1" or "item2" or "item3");

        sut.PageCount.Should().Be(2);
        sut.CurrentPageIndex.Should().Be(1);
        sut.Items.Select(vm => vm.Name).Should().Equal("item3");
        notified.Should().Equal("PageCount", "CurrentPageIndex", "Items");
    }

    /// <summary>
    /// COL-085: a pager over a filtered view never reads or changes Current.
    ///
    /// Given a source whose Current is item7 and a view whose Current is item5,
    /// When the view's Current moves, the pager moves to its last page, and a predicate recomputes the view,
    /// Then the source's Current is still item7, the view's Current is still item5,
    /// and the Current move alone publishes nothing on the pager.
    /// </summary>
    [Fact, Trait("Conformance", "COL-085")]
    public void COL_085_PagerNeverChangesCurrent_OfViewOrSource()
    {
        var source = NamedSource(10);
        var item7 = source[7];
        source.Current = item7;
        var view = new FilteredCompositeVM<ComponentVM>(source, _ => true);
        var item5 = view.Visible[5];
        using var sut = new PagedComposition<ComponentVM>(view, pageSize: 3);
        var notified = new List<string>();
        sut.PropertyChanged += (_, e) => notified.Add(e.PropertyName!);

        view.Current = item5;
        notified.Should().BeEmpty("a Current change alone publishes no Reset");

        sut.MoveToLastPage();
        view.SetPredicate(vm => vm.Name != "item9");

        source.Current.Should().BeSameAs(item7);
        view.Current.Should().BeSameAs(item5);
    }

    /// <summary>
    /// COL-085: after the view is disposed, the pager keeps paging the view's last Visible.
    ///
    /// Given a pager over a filtered view with 9 visible items on its last page,
    /// When the view is disposed and a source item is added,
    /// Then the pager's PageCount and Items are unchanged.
    /// </summary>
    [Fact, Trait("Conformance", "COL-085")]
    public void COL_085_PagerKeepsLastVisible_AfterViewDispose()
    {
        var source = NamedSource(10);
        var view = new FilteredCompositeVM<ComponentVM>(source, vm => vm.Name != "item0");
        using var sut = new PagedComposition<ComponentVM>(view, pageSize: 3);
        sut.CurrentPageIndex = 2;
        var pageCount = sut.PageCount;
        var items = sut.Items.Select(vm => vm.Name).ToArray();
        items.Should().Equal("item7", "item8", "item9");

        view.Dispose();
        source.Add(Child("item10"));

        sut.PageCount.Should().Be(pageCount);
        sut.Items.Select(vm => vm.Name).Should().Equal(items);
    }

    /// <summary>
    /// COL-085: a filtered view enumerates its Visible sequence and reports its count.
    ///
    /// Given a filtered view whose predicate keeps 2 of 3 source items,
    /// Then enumeration yields Visible in view order and the collection Count equals VisibleCount.
    /// </summary>
    [Fact, Trait("Conformance", "COL-085")]
    public void COL_085_FilteredView_EnumeratesVisible_InViewOrder()
    {
        var source = NamedSource(3);
        var view = new FilteredCompositeVM<ComponentVM>(source, vm => vm.Name != "item1");

        view.Select(vm => vm.Name).Should().Equal("item0", "item2");
        ((IReadOnlyCollection<ComponentVM>)view).Count.Should().Be(view.VisibleCount);
    }

    // ── COL-084 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-084: a filtered view publishes one collection Reset after each recompute, before Changed.
    ///
    /// Given a filtered view over 3 source items with its Current on item0,
    /// When the predicate drops item0, then a source item is added,
    /// Then each recompute publishes exactly one Reset, after the new Visible and the reconciled Current
    /// are installed and before Changed. A change of Current alone publishes no Reset.
    /// </summary>
    [Fact, Trait("Conformance", "COL-084")]
    public void COL_084_FilteredView_PublishesOneReset_PerRecompute_BeforeChanged()
    {
        var source = NamedSource(3);
        var view = new FilteredCompositeVM<ComponentVM>(source, _ => true);
        var log = new List<string>();
        view.CollectionChanged += (_, e) => log.Add($"reset:{e.Action}:{view.VisibleCount}:{view.Current?.Name}");
        view.Changed += (_, _) => log.Add("changed");

        view.SetPredicate(vm => vm.Name != "item0");
        log.Should().Equal("reset:Reset:2:item1", "changed");

        log.Clear();
        source.Add(Child("item3"));
        log.Should().Equal("reset:Reset:3:item1", "changed");

        log.Clear();
        view.Current = view.Visible[1];
        log.Should().Equal("changed");
    }

    /// <summary>
    /// COL-084: a scored view's RefreshScores publishes exactly one collection Reset before Changed.
    ///
    /// Given a scored filtered view over 2 source items with scores 1 and 2,
    /// When one score changes and the view refreshes,
    /// Then exactly one Reset is published, before Changed.
    /// </summary>
    [Fact, Trait("Conformance", "COL-084")]
    public void COL_084_ScoredView_RefreshScores_PublishesOneReset_BeforeChanged()
    {
        var source = NamedSource(2);
        var scores = new Dictionary<string, double> { ["item0"] = 1, ["item1"] = 2 };
        var view = new ScoredFilteredCompositeVM<ComponentVM>(source, vm => scores[vm.Name]);
        var log = new List<string>();
        view.CollectionChanged += (_, e) => log.Add($"reset:{e.Action}");
        view.Changed += (_, _) => log.Add("changed");

        scores["item0"] = 3;
        view.RefreshScores();

        log.Should().Equal("reset:Reset", "changed");
        view.Select(vm => vm.Name).Should().Equal("item0", "item1");
    }

    /// <summary>
    /// COL-084: a disposed filtered view publishes no collection Reset.
    ///
    /// Given a filtered view that has been disposed,
    /// When its predicate is set and a source item is added,
    /// Then neither Reset nor Changed is published.
    /// </summary>
    [Fact, Trait("Conformance", "COL-084")]
    public void COL_084_DisposedFilteredView_PublishesNoReset()
    {
        var source = NamedSource(2);
        var view = new FilteredCompositeVM<ComponentVM>(source, _ => true);
        var log = new List<string>();
        view.CollectionChanged += (_, _) => log.Add("reset");
        view.Changed += (_, _) => log.Add("changed");

        view.Dispose();
        view.SetPredicate(vm => vm.Name == "item0");
        source.Add(Child("item2"));

        log.Should().BeEmpty();
        view.VisibleCount.Should().Be(2);
    }

    // ── Helpers ───────────────────────────────────────────────────────────────

    private static ComponentVM Child(string name) =>
        ComponentVM.Builder().Name(name).WithNullServices().Build();

    private static CompositeVM<ComponentVM> NamedSource(int count)
    {
        var source = CompositeVM<ComponentVM>.Builder()
            .Name("source")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Children(() => [])
            .Build();
        for (var i = 0; i < count; i++) source.Add(Child($"item{i}"));
        return source;
    }

    /// <summary>
    /// Thin IReadOnlyCollection wrapper over a lazy factory, so that
    /// PagedComposition always reads the live filtered snapshot without
    /// the composition needing to know about the SearchableState internals.
    /// </summary>
    private sealed class LazySource<T> : IReadOnlyCollection<T>
    {
        private readonly Func<IReadOnlyList<T>> _factory;
        public LazySource(Func<IReadOnlyList<T>> factory) => _factory = factory;
        public int Count => _factory().Count;
        public IEnumerator<T> GetEnumerator() => _factory().GetEnumerator();
        System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();
    }
}
