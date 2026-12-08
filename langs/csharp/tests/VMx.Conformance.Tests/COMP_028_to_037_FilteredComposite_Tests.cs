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
        snap.SetPredicate(vm => vm.Name == "alpha");
        snap.Current.Should().BeSameAs(src[0]);

        var clear = new FilteredCompositeVM<ComponentVM>(
            src,
            _ => true,
            FilteredCursorPolicy.Clear);
        clear.Current = src[1];
        clear.SetPredicate(vm => vm.Name == "alpha");
        clear.Current.Should().BeNull();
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
}
