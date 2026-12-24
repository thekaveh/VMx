using System.Collections;
using FluentAssertions;
using VMx.Aggregates;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tree.Tree;

namespace VMx.Conformance.Tests;

/// <summary>
/// UTIL-007 — <c>ChildrenOf</c> lists the children that <c>Walk</c> visits, for each kind of
/// node (spec/13 §2.1, ADR-0464).
/// </summary>
public class UTIL_007_ChildAccessorTests
{
    private sealed class WalkNode(string name, Func<WalkNode, IEnumerable<WalkNode>>? factory = null)
        : HierarchicalVM<string, WalkNode>(
            name,
            factory ?? (_ => []),
            new TestHub(),
            new TestDispatcher(),
            name)
    {
        public override ViewModelType Type => ViewModelType.Component;
    }

    // Not a container: IEnumerable<IComponentVM> is its tree-children hook (UTIL-006).
    private sealed class Panel(string name, params IComponentVM[] kids)
        : ComponentVMBase(name, new TestHub(), new TestDispatcher()), IEnumerable<IComponentVM>
    {
        public override ViewModelType Type => ViewModelType.Component;

        public IEnumerator<IComponentVM> GetEnumerator() => ((IEnumerable<IComponentVM>)kids).GetEnumerator();

        IEnumerator IEnumerable.GetEnumerator() => GetEnumerator();
    }

    [Fact]
    [Trait("Conformance", "UTIL-007")]
    public void UTIL_007_ChildrenOf_Lists_The_Children_That_Walk_Visits()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        ComponentVM<string> Leaf(string name) =>
            ComponentVM<string>.Builder().Name(name).Services(hub, dispatcher).Model("m").Build();
        static IEnumerable<string> Names(IEnumerable<IComponentVM> nodes) => nodes.Select(vm => vm.Name);

        var a = Leaf("a");
        var (g1, g2) = (Leaf("g1"), Leaf("g2"));
        var (s1, s2, s3) = (Leaf("s1"), Leaf("s2"), Leaf("s3"));
        var group = GroupVM<ComponentVM<string>>.Builder()
            .Name("group").Services(hub, dispatcher)
            .Children(() => [g1, g2])
            .Build();
        var agg = AggregateVM3<ComponentVM<string>, ComponentVM<string>, ComponentVM<string>>.Builder()
            .Name("agg").Services(hub, dispatcher)
            .Component1(() => s1)
            .Component2(() => s2)
            .Component3(() => s3)
            .Build();
        var c = new WalkNode("c");
        var t = new WalkNode("t", _ => [c]);
        var panel = new Panel("panel", Leaf("p"));
        var root = CompositeVM<IComponentVM>.Builder()
            .Name("root").Services(hub, dispatcher)
            .Children(() => [a, group, agg, t, panel])
            .Build();

        ChildrenOf(agg).Should().BeEmpty("an aggregate that is not constructed has empty slots");
        root.Construct();

        Names(ChildrenOf(root)).Should().Equal("a", "group", "agg", "t", "panel");
        Names(ChildrenOf(group)).Should().Equal("g1", "g2");
        Names(ChildrenOf(agg)).Should().Equal("s1", "s2", "s3");
        Names(ChildrenOf(t)).Should().Equal("c");
        Names(ChildrenOf(panel)).Should().Equal("p");
        ChildrenOf(a).Should().BeEmpty();

        static IEnumerable<IComponentVM> Closure(IComponentVM node) =>
            new[] { node }.Concat(ChildrenOf(node).SelectMany(Closure));
        Closure(root).SequenceEqual(Walk(root), ReferenceEqualityComparer.Instance).Should().BeTrue();

        var c2 = new WalkNode("c2");
        var invalid = new WalkNode("invalid", _ => [c2, c2]);
        FluentActions.Enumerating(() => ChildrenOf(invalid)).Should().Throw<InvalidOperationException>();
    }
}
