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
}
