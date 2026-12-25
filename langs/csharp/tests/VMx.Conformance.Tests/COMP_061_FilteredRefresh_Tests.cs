using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Services;
using Xunit;

namespace VMx.Conformance.Tests;

public class COMP_061_FilteredRefreshTests
{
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

    [Fact, Trait("Conformance", "COMP-061")]
    public void COMP_061_RefreshRecomputesWithCurrentPredicateAndFiresChangedOnce()
    {
        // The predicate reads a term outside the source, so a source-free change
        // leaves the projection stale until Refresh() reruns the recompute.
        var src = Source("alpha", "bee", "beta", "gamma");
        var term = "a";
        var sut = new FilteredCompositeVM<ComponentVM>(
            src,
            vm => vm.Name.Contains(term, StringComparison.Ordinal));
        sut.Visible.Select(vm => vm.Name).Should().Equal(["alpha", "beta", "gamma"]);
        sut.Current.Should().BeSameAs(src[0]);
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        term = "be";
        sut.Visible.Select(vm => vm.Name).Should().Equal(["alpha", "beta", "gamma"],
            "no recompute runs without a source or predicate change");
        changes.Should().Be(0);

        sut.Refresh();

        sut.Visible.Select(vm => vm.Name).Should().Equal(["bee", "beta"],
            "Refresh reruns the current predicate over the source");
        sut.Current.Should().BeSameAs(src[1], "SnapToFirst moves current off the hidden item");
        changes.Should().Be(1, "Refresh fires Changed once");
    }

    [Fact, Trait("Conformance", "COMP-061")]
    public void COMP_061_RefreshAfterDisposeChangesNothing()
    {
        var src = Source("alpha", "bee", "beta", "gamma");
        var term = "a";
        var sut = new FilteredCompositeVM<ComponentVM>(
            src,
            vm => vm.Name.Contains(term, StringComparison.Ordinal));
        term = "be";
        sut.Refresh();
        var visible = sut.Visible.ToArray();
        var current = sut.Current;
        visible.Select(vm => vm.Name).Should().Equal(["bee", "beta"]);

        sut.Dispose();
        var changes = 0;
        sut.Changed += (_, _) => changes++;
        term = "bet";
        sut.Refresh();

        sut.Visible.Should().Equal(visible);
        sut.Current.Should().BeSameAs(current);
        changes.Should().Be(0);
    }

    [Fact, Trait("Conformance", "COMP-061")]
    public void COMP_061_RefreshWithAThrowingPredicateChangesNothing()
    {
        var fail = false;
        var sut = new FilteredCompositeVM<ComponentVM>(
            Source("alpha", "beta"),
            _ => fail ? throw new InvalidOperationException("boom") : true);
        var visible = sut.Visible.ToArray();
        sut.SetCurrent(visible[1]);
        var changes = 0;
        sut.Changed += (_, _) => changes++;

        fail = true;
        sut.Invoking(s => s.Refresh()).Should().Throw<InvalidOperationException>().WithMessage("boom");

        sut.Visible.Should().Equal(visible);
        sut.Current.Should().BeSameAs(visible[1]);
        changes.Should().Be(0);
    }
}
