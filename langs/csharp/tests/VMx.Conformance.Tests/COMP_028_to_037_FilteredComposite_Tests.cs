using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Services;
using Xunit;

namespace VMx.Conformance.Tests;

public class COMP_028_to_037_FilteredCompositeTests
{
    private sealed class EqualByNameVM(string name)
        : ComponentVMBase(
            name,
            "",
            NullMessageHub.Instance,
            NullDispatcher.Instance,
            null,
            null)
    {
        public override ViewModelType Type => ViewModelType.Component;

        public override bool Equals(object? obj) =>
            obj is EqualByNameVM other && other.Name == Name;

        public override int GetHashCode() => Name.GetHashCode(StringComparison.Ordinal);
    }

    private static ComponentVM Child(string name) =>
        ComponentVM.Builder().Name(name).WithNullServices().Build();

    private static CompositeVM<ComponentVM> Source(params string[] names)
    {
        var vm = CompositeVM<ComponentVM>.Builder()
            .Name("source")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Children(() => [])
            .Build();
        foreach (var name in names) vm.Add(Child(name));
        return vm;
    }

    [Fact, Trait("Conformance", "COMP-028")]
    public void COMP_028_FilteredVisibleProjection()
    {
        var src = Source("alpha", "bee", "beta", "gamma");
        var sut = new FilteredCompositeVM<ComponentVM>(src, vm => vm.Name.Contains('a'));
        sut.Visible.Select(vm => vm.Name).Should().Equal(["alpha", "beta", "gamma"],
            "the excluded source child is omitted and source order is preserved");
        sut.Visible.Should().NotContain(src[1]);
        sut.Visible[1].Should().BeSameAs(src[2]);
    }

    [Fact, Trait("Conformance", "COMP-029")]
    public void COMP_029_VisibleCount()
    {
        var sut = new FilteredCompositeVM<ComponentVM>(Source("alpha", "bee"), vm => vm.Name.Contains('a'));
        sut.VisibleCount.Should().Be(1);
    }

    [Fact, Trait("Conformance", "COMP-030")]
    public void COMP_030_CurrentMapsToVisibleDomain()
    {
        var src = Source("alpha", "bee", "gamma");
        var sut = new FilteredCompositeVM<ComponentVM>(src, vm => vm.Name.Contains('a'));
        // Select a non-first visible item that sits at a different source index.
        sut.Current = sut.Visible[1];
        sut.Current.Should().BeSameAs(src[2]);
    }

    [Fact, Trait("Conformance", "COMP-030")]
    public void COMP_030_CurrentRejectsEqualButForeignIdentity()
    {
        var child = new EqualByNameVM("same");
        var foreign = new EqualByNameVM("same");
        var source = CompositeVM<EqualByNameVM>.Builder()
            .Name("source")
            .Services(NullMessageHub.Instance, NullDispatcher.Instance)
            .Children(() => [])
            .Build();
        source.Add(child);
        var sut = new FilteredCompositeVM<EqualByNameVM>(source);

        Action setForeign = () => sut.Current = foreign;

        setForeign.Should().Throw<InvalidOperationException>();
        sut.Current.Should().BeSameAs(child);
    }

    [Fact, Trait("Conformance", "COMP-031")]
    public void COMP_031_PredicateChangeRecomputesProjection()
    {
        var sut = new FilteredCompositeVM<ComponentVM>(Source("alpha", "bee"), vm => vm.Name.Contains('a'));
        sut.SetPredicate(vm => vm.Name.Contains('e'));
        sut.Visible.Select(vm => vm.Name).Should().Equal("bee");
    }

    [Fact, Trait("Conformance", "COMP-032")]
    public void COMP_032_SourceMutationReconcilesProjection()
    {
        var src = Source("alpha");
        var sut = new FilteredCompositeVM<ComponentVM>(src, vm => vm.Name.Contains('z'));
        src.Add(Child("zulu"));
        sut.Visible.Select(vm => vm.Name).Should().Equal("zulu");
    }

    [Fact, Trait("Conformance", "COMP-033")]
    public void COMP_033_CursorPolicies()
    {
        var src = Source("alpha", "bee");
        var snap = new FilteredCompositeVM<ComponentVM>(src, _ => true);
        snap.Current = src[1];
        snap.SetPredicate(_ => true);
        snap.Current.Should().BeSameAs(src[1]);
        snap.SetPredicate(vm => vm.Name == "alpha");
        snap.Current.Should().BeSameAs(src[0]);

        var clear = new FilteredCompositeVM<ComponentVM>(
            src,
            _ => true,
            FilteredCursorPolicy.Clear);
        clear.Current = src[1];
        clear.SetPredicate(_ => true);
        clear.Current.Should().BeSameAs(src[1]);
        clear.SetPredicate(vm => vm.Name == "alpha");
        clear.Current.Should().BeNull();

#pragma warning disable CS0618 // PreserveIfVisible is a deprecated alias of Clear (ADR-0443).
        var preserve = new FilteredCompositeVM<ComponentVM>(src, _ => true, FilteredCursorPolicy.PreserveIfVisible);
#pragma warning restore CS0618
        preserve.Current = src[1];
        preserve.SetPredicate(_ => true);
        preserve.Current.Should().BeSameAs(src[1]);
        preserve.SetPredicate(vm => vm.Name == "alpha");
        preserve.Current.Should().BeNull();

        snap.SetPredicate(_ => true);
        snap.Current = null;
        snap.SetPredicate(_ => true);
        snap.Current.Should().BeSameAs(src[0]);
    }

    [Fact, Trait("Conformance", "COMP-034")]
    public void COMP_034_VisibleNavigation()
    {
        var sut = new FilteredCompositeVM<ComponentVM>(Source("alpha", "bee", "gamma"), vm => vm.Name.Contains('a'));
        sut.Current = sut.Visible[0];
        sut.MoveToPreviousVisible();
        sut.Current.Should().BeSameAs(sut.Visible[0], "previous clamps at the first visible item");
        sut.MoveToNextVisible();
        sut.Current.Should().BeSameAs(sut.Visible[1]);
        sut.Current!.Name.Should().Be("gamma", "navigation skips the hidden item");
        sut.MoveToNextVisible();
        sut.Current.Should().BeSameAs(sut.Visible[1], "next clamps at the last visible item");
        sut.MoveToPreviousVisible();
        sut.Current.Should().BeSameAs(sut.Visible[0]);
    }

    [Fact, Trait("Conformance", "COMP-035")]
    public void COMP_035_DisposeStopsSourceSubscription()
    {
        var src = Source("alpha");
        var sut = new FilteredCompositeVM<ComponentVM>(src, _ => true);
        sut.Dispose();
        src.Add(Child("bee"));
        sut.Visible.Select(vm => vm.Name).Should().Equal("alpha");
    }

    [Fact, Trait("Conformance", "COMP-035")]
    public void COMP_035_DisposedProjectionIgnoresItsMutators()
    {
        var src = Source("alpha", "bee", "cat");
        var sut = new FilteredCompositeVM<ComponentVM>(src, _ => true);
        sut.Current = sut.Visible[0];
        sut.Dispose();
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        sut.SetPredicate(vm => vm.Name == "cat");
        sut.SetCurrent(null);
        sut.MoveToNextVisible();
        sut.MoveToPreviousVisible();

        sut.Visible.Select(vm => vm.Name).Should().Equal("alpha", "bee", "cat");
        sut.Current!.Name.Should().Be("alpha");
        changes.Should().Be(0);
    }

    [Fact, Trait("Conformance", "COMP-036")]
    public void COMP_036_ScoredFilterSortsByScoreWithStableTies()
    {
        // Distinct scores ascending in source order (so descending is observable),
        // a null-scored item, and a tie (b1/b2 share score 2) in source order.
        var scores = new Dictionary<string, int?>
        {
            ["low"] = 1,
            ["b1"] = 2,
            ["none"] = null,
            ["b2"] = 2,
            ["high"] = 5,
        };
        var sut = new ScoredFilteredCompositeVM<ComponentVM>(
            Source("low", "b1", "none", "b2", "high"),
            vm => scores[vm.Name]);
        sut.Visible.Select(vm => vm.Name).Should().Equal("high", "b1", "b2", "low");
    }

    [Fact, Trait("Conformance", "COMP-037")]
    public void COMP_037_ScoredFilterRecomputesOrderWhenScoresChange()
    {
        var weights = new Dictionary<string, int> { ["alpha"] = 1, ["bee"] = 2 };
        var sut = new ScoredFilteredCompositeVM<ComponentVM>(
            Source("alpha", "bee"),
            vm => weights[vm.Name]);
        sut.Visible.Select(vm => vm.Name).Should().Equal("bee", "alpha");
        weights["alpha"] = 3;
        sut.RefreshScores();
        sut.Visible.Select(vm => vm.Name).Should().Equal("alpha", "bee");
    }

    [Fact]
    public void A_throwing_predicate_leaves_the_previous_projection_in_place()
    {
        var sut = new FilteredCompositeVM<ComponentVM>(Source("alpha", "beta"), _ => true);
        var beta = sut.Visible[1];
        sut.SetCurrent(beta);

        var act = () => sut.SetPredicate(_ => throw new InvalidOperationException("boom"));

        act.Should().Throw<InvalidOperationException>();
        sut.Visible.Select(vm => vm.Name).Should().Equal("alpha", "beta");
        sut.Current.Should().BeSameAs(beta);
        sut.Invoking(s => s.SetCurrent(beta)).Should().NotThrow();
    }

    private static Comparer<ComponentVM> ByName() =>
        Comparer<ComponentVM>.Create((left, right) => string.CompareOrdinal(left.Name, right.Name));

    [Fact, Trait("Conformance", "COMP-059")]
    public void COMP_059_ComparerOrdersVisibleWithStableTies()
    {
        var src = Source("b", "a", "b", "c");
        var sut = new FilteredCompositeVM<ComponentVM>(src, _ => true);
        sut.Visible.Should().Equal([src[0], src[1], src[2], src[3]], "source order without a comparer");
        sut.Current = src[1];
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        sut.SetComparer(ByName());

        sut.Visible.Should().Equal([src[1], src[0], src[2], src[3]], "equal names keep source order");
        sut.Current.Should().BeSameAs(src[1]);
        changes.Should().Be(1);

        // A refilter keeps the equal names in source order (no reordering on screen).
        var added = Child("b");
        src.Add(added);
        sut.Visible.Should().Equal([src[1], src[0], src[2], src[4], src[3]], "the new equal item follows its equals");
        sut.Visible[3].Should().BeSameAs(added);

        sut.SetComparer(null);

        sut.Visible.Should().Equal([src[0], src[1], src[2], src[3], src[4]], "clearing restores source order");
        sut.Current.Should().BeSameAs(src[1]);
        changes.Should().Be(3);

        sut.Dispose();
        sut.SetComparer(ByName());
        sut.Visible.Should().Equal([src[0], src[1], src[2], src[3], src[4]], "a disposed view is frozen");
        changes.Should().Be(3, "a disposed view fires nothing");
    }

    [Fact, Trait("Conformance", "COMP-059")]
    public void COMP_059_ThrowingComparerLeavesPreviousOrderInPlace()
    {
        var src = Source("b", "a", "b", "c");
        var sut = new FilteredCompositeVM<ComponentVM>(src, _ => true, comparer: ByName());
        sut.Visible.Should().Equal([src[1], src[0], src[2], src[3]]);
        sut.Current = sut.Visible[0];
        var before = sut.Visible.ToArray();
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        var throwing = Comparer<ComponentVM>.Create((_, _) => throw new InvalidOperationException("boom"));
        Action act = () => sut.SetComparer(throwing);

        act.Should().Throw<InvalidOperationException>();
        sut.Visible.Should().Equal(before, "the projection is unchanged");
        sut.Current.Should().BeSameAs(src[1]);
        changes.Should().Be(0);

        // The previous comparer is still in place: a source change sorts by name.
        src.Add(Child("aa"));
        sut.Visible.Select(vm => vm.Name).Should().Equal("a", "aa", "b", "b", "c");
    }

    [Fact, Trait("Conformance", "COMP-060")]
    public void COMP_060_ComparerBreaksScoreTiesOnScoredView()
    {
        // Scores: c and a tie at 2, d and b tie at 1. Source order is d, c, a, b.
        var scores = new Dictionary<string, double> { ["d"] = 1, ["c"] = 2, ["a"] = 2, ["b"] = 1 };
        var sut = new ScoredFilteredCompositeVM<ComponentVM>(
            Source("d", "c", "a", "b"),
            vm => scores[vm.Name]);
        sut.Visible.Select(vm => vm.Name).Should().Equal(["c", "a", "d", "b"],
            "without a comparer, source order breaks the score ties");

        sut.SetComparer(ByName());
        sut.Visible.Select(vm => vm.Name).Should().Equal(["a", "c", "b", "d"],
            "descending score is kept, then the comparer breaks the ties");

        sut.SetComparer(null);
        sut.Visible.Select(vm => vm.Name).Should().Equal(["c", "a", "d", "b"],
            "clearing restores source order within each score");
    }

    [Fact, Trait("Conformance", "COMP-062")]
    public void COMP_062_MoveWithNoCurrentStartsAtFirstVisible()
    {
        var src = Source("alpha", "beta", "gamma");
        var next = new FilteredCompositeVM<ComponentVM>(src, _ => true, FilteredCursorPolicy.Clear);
        next.Current.Should().BeNull();
        next.MoveToNextVisible();
        next.Current.Should().BeSameAs(src[0], "next with no current selects the first visible item");

        var previous = new FilteredCompositeVM<ComponentVM>(src, _ => true, FilteredCursorPolicy.Clear);
        previous.MoveToPreviousVisible();
        previous.Current.Should().BeSameAs(src[0], "previous with no current selects the first visible item");

        var wrapped = new FilteredCompositeVM<ComponentVM>(src, _ => true, FilteredCursorPolicy.Clear) { Wrap = true };
        wrapped.MoveToNextVisible();
        wrapped.Current.Should().BeSameAs(src[0], "the same holds with Wrap set");

        var empty = new FilteredCompositeVM<ComponentVM>(Source("alpha", "beta"), _ => false);
        Action<FilteredCompositeVM<ComponentVM>>[] moves =
        [
            view => view.MoveToNextVisible(),
            view => view.MoveToPreviousVisible(),
            view => view.MoveToFirstVisible(),
            view => view.MoveToLastVisible(),
        ];
        foreach (var move in moves)
        {
            move(empty);
            empty.Current.Should().BeNull("every move on an empty projection sets Current to null");
        }
    }

    [Fact, Trait("Conformance", "COMP-063")]
    public void COMP_063_FirstAndLastVisibleMoves()
    {
        // Visible: alpha, beta, gamma. bee is hidden.
        var src = Source("alpha", "bee", "beta", "gamma");
        var sut = new FilteredCompositeVM<ComponentVM>(src, vm => vm.Name.Contains('a'));
        sut.Visible.Should().HaveCount(3);

        sut.Current = sut.Visible[1];
        sut.MoveToFirstVisible();
        sut.Current.Should().BeSameAs(src[0], "first selects index 0 from a middle item");

        sut.Current = sut.Visible[1];
        sut.MoveToLastVisible();
        sut.Current.Should().BeSameAs(src[3], "last selects the last visible index from a middle item");

        sut.MoveToFirstVisible();
        sut.Current.Should().BeSameAs(src[0], "first selects index 0 from the last item");

        sut.Wrap = true;
        sut.MoveToLastVisible();
        sut.Current.Should().BeSameAs(src[3], "Wrap does not change first or last");

        var orderedSource = Source("c", "a", "b");
        var ordered = new FilteredCompositeVM<ComponentVM>(orderedSource, _ => true);
        ordered.SetComparer(ByName());
        ordered.MoveToFirstVisible();
        ordered.Current.Should().BeSameAs(orderedSource[1], "first follows the comparer order");
        ordered.MoveToLastVisible();
        ordered.Current.Should().BeSameAs(orderedSource[0], "last follows the comparer order");

        sut.Dispose();
        sut.MoveToFirstVisible();
        sut.Current.Should().BeSameAs(src[3], "a disposed view ignores first");
    }

    [Fact, Trait("Conformance", "COMP-064")]
    public void COMP_064_WrapAtTheEnds()
    {
        var src = Source("alpha", "bee", "gamma");
        var sut = new FilteredCompositeVM<ComponentVM>(src, vm => vm.Name.Contains('a'));
        var first = sut.Visible[0];
        var last = sut.Visible[1];

        sut.Current = last;
        sut.MoveToNextVisible();
        sut.Current.Should().BeSameAs(last, "without Wrap, next on the last item leaves Current unchanged");

        sut.Current = first;
        sut.MoveToPreviousVisible();
        sut.Current.Should().BeSameAs(first, "without Wrap, previous on the first item leaves Current unchanged");

        sut.Wrap = true;
        sut.Current = last;
        sut.MoveToNextVisible();
        sut.Current.Should().BeSameAs(first, "with Wrap, next on the last item selects the first");

        sut.MoveToPreviousVisible();
        sut.Current.Should().BeSameAs(last, "with Wrap, previous on the first item selects the last");

        var single = new FilteredCompositeVM<ComponentVM>(Source("alpha", "bee"), vm => vm.Name.Contains('a')) { Wrap = true };
        single.VisibleCount.Should().Be(1);
        var only = single.Visible[0];
        single.Current.Should().BeSameAs(only);
        single.MoveToNextVisible();
        single.Current.Should().BeSameAs(only, "with one visible item that is current, next changes nothing");
        single.MoveToPreviousVisible();
        single.Current.Should().BeSameAs(only, "with one visible item that is current, previous changes nothing");

        sut.Dispose();
        sut.Wrap = false;
        sut.Wrap.Should().BeFalse("a disposed view still stores the property");
    }

    [Fact, Trait("Conformance", "COMP-065")]
    public void COMP_065_MoveFiresChangedOncePerEffectiveChange()
    {
        var src = Source("alpha", "beta", "gamma");
        var sut = new FilteredCompositeVM<ComponentVM>(src, _ => true);
        sut.Current.Should().BeSameAs(src[0], "the default SnapToFirst policy selects the first item");
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        sut.MoveToNextVisible();
        changes.Should().Be(1, "next from the first item fires once");

        sut.MoveToLastVisible();
        changes.Should().Be(2, "last from the middle item fires once");

        sut.MoveToNextVisible();
        changes.Should().Be(2, "next on the last item without Wrap fires nothing");

        sut.MoveToLastVisible();
        changes.Should().Be(2, "last when the last is current fires nothing");

        sut.Wrap = true;
        changes.Should().Be(2, "setting Wrap fires nothing");
        sut.Current.Should().BeSameAs(src[2], "setting Wrap does not move Current");

        sut.MoveToNextVisible();
        sut.Current.Should().BeSameAs(src[0]);
        changes.Should().Be(3, "next on the last item with Wrap fires once");

        sut.MoveToFirstVisible();
        changes.Should().Be(3, "first when the first is current fires nothing");

        sut.MoveToPreviousVisible();
        changes.Should().Be(4, "previous on the first item with Wrap fires once");

        var empty = new FilteredCompositeVM<ComponentVM>(Source("alpha"), _ => false);
        var emptyChanges = 0;
        empty.Changed += (_, _) => emptyChanges++;
        empty.MoveToFirstVisible();
        empty.MoveToLastVisible();
        emptyChanges.Should().Be(0, "moves on an empty projection with Current already null fire nothing");
    }
}
