using System.Reactive.Linq;
using FluentAssertions;
using VMx.Components;
using VMx.Hierarchical;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// HIER-050: the materialized check and HIER-051: the materialized-subtree read
/// (spec/18-hierarchical-vm.md §4.1, ADR-0337).
/// </summary>
public class HIER_050_to_051_MaterializedReadTests
{
    private static readonly TestDispatcher Dispatcher = new();

    private sealed class Node(string key, IMessageHub hub, Func<Node, IEnumerable<Node>>? factory = null, bool eager = false)
        : HierarchicalVM<string, Node>(
            key, factory ?? (_ => []), hub, HIER_050_to_051_MaterializedReadTests.Dispatcher, key, eagerChildren: eager)
    {
        public override ViewModelType Type => ViewModelType.Component;
    }

    private sealed class CallCounter
    {
        public int Count { get; set; }
    }

    // Root R with A materialized (children AA and AB) and B left unmaterialized.
    // BCalls counts the children factory of B.
    private static (Node Root, Node A, Node B, Node AA, Node AB, CallCounter BCalls) BuildMaterializedTree(IMessageHub hub)
    {
        var bCalls = new CallCounter();
        var aa = new Node("AA", hub);
        var ab = new Node("AB", hub);
        var a = new Node("A", hub, _ => [aa, ab]);
        var b = new Node("B", hub, _ =>
        {
            bCalls.Count++;
            return [];
        });
        var root = new Node("R", hub, _ => [a, b]);
        _ = root.Children;
        _ = a.Children;
        return (root, a, b, aa, ab, bCalls);
    }

    [Fact, Trait("Conformance", "HIER-050")]
    public void HIER_050_Check_Follows_The_Child_Cache_Of_A_Lazy_Node()
    {
        using var hub = new MessageHub();
        var leaf = new Node("leaf", hub);
        var factoryCalls = new CallCounter();
        var root = new Node("root", hub, _ =>
        {
            factoryCalls.Count++;
            return [leaf];
        });

        root.IsChildrenMaterialized.Should().BeFalse();
        factoryCalls.Count.Should().Be(0);

        _ = root.Children;

        root.IsChildrenMaterialized.Should().BeTrue();
        factoryCalls.Count.Should().Be(1);

        root.InvalidateChildren();

        root.IsChildrenMaterialized.Should().BeFalse();
    }

    [Fact, Trait("Conformance", "HIER-050")]
    public void HIER_050_Check_Is_True_After_An_Eager_Construct()
    {
        using var hub = new MessageHub();
        var leaf = new Node("leaf", hub);
        var root = new Node("root", hub, _ => [leaf], eager: true);

        root.IsChildrenMaterialized.Should().BeFalse();

        root.Construct();

        root.IsChildrenMaterialized.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "HIER-050")]
    public void HIER_050_Check_Stays_False_After_A_Rejected_Hydration()
    {
        using var hub = new MessageHub();
        var leaf = new Node("leaf", hub);
        var factoryCalls = new CallCounter();
        // The first call returns the same child twice, so that hydration is rejected;
        // the second call returns a valid list.
        var root = new Node("root", hub, _ =>
        {
            factoryCalls.Count++;
            if (factoryCalls.Count == 1) return [leaf, leaf];
            return [leaf];
        });

        Action read = () => _ = root.Children;

        read.Should().Throw<InvalidOperationException>();
        root.IsChildrenMaterialized.Should().BeFalse();

        _ = root.Children;

        factoryCalls.Count.Should().Be(2);
        root.IsChildrenMaterialized.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "HIER-051")]
    public void HIER_051_Read_Lists_Materialized_Nodes_In_Pre_Order_Without_Loading()
    {
        using var hub = new MessageHub();
        var (root, a, b, aa, ab, bCalls) = BuildMaterializedTree(hub);
        var published = new List<object>();
        using var subscription = hub.Messages.Subscribe(message => published.Add(message));

        var subtree = root.MaterializedSubtree();

        subtree.Select(node => node.Model).Should().Equal("R", "A", "AA", "AB", "B");
        subtree[0].Should().BeSameAs(root);
        subtree[1].Should().BeSameAs(a);
        subtree[2].Should().BeSameAs(aa);
        subtree[3].Should().BeSameAs(ab);
        subtree[4].Should().BeSameAs(b);
        bCalls.Count.Should().Be(0);
        b.IsChildrenMaterialized.Should().BeFalse();
        published.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "HIER-051")]
    public void HIER_051_Read_Omits_The_Descendants_Of_An_Invalidated_Node()
    {
        using var hub = new MessageHub();
        var (root, a, _, _, _, bCalls) = BuildMaterializedTree(hub);
        root.MaterializedSubtree().Select(node => node.Model).Should().Equal("R", "A", "AA", "AB", "B");

        a.InvalidateChildren();

        root.MaterializedSubtree().Select(node => node.Model).Should().Equal("R", "A", "B");
        a.IsChildrenMaterialized.Should().BeFalse();
        bCalls.Count.Should().Be(0);
    }

    [Fact, Trait("Conformance", "HIER-051")]
    public void HIER_051_Returned_List_Keeps_Its_Entries_After_A_Structural_Change()
    {
        using var hub = new MessageHub();
        var (root, _, b, _, _, _) = BuildMaterializedTree(hub);

        var before = root.MaterializedSubtree();
        root.RemoveChild(b);

        before.Select(node => node.Model).Should().Equal("R", "A", "AA", "AB", "B");
        root.MaterializedSubtree().Select(node => node.Model).Should().Equal("R", "A", "AA", "AB");
    }

    [Fact, Trait("Conformance", "HIER-051")]
    public void HIER_051_Disposed_Node_Answers_Both_Reads()
    {
        using var hub = new MessageHub();
        var (root, a, _, _, _, bCalls) = BuildMaterializedTree(hub);

        a.Dispose();
        root.Dispose();

        root.IsChildrenMaterialized.Should().BeTrue();
        var subtree = root.MaterializedSubtree();
        subtree.Select(node => node.Model).Should().Equal("R", "A", "AA", "AB", "B");
        subtree[1].Should().BeSameAs(a);
        bCalls.Count.Should().Be(0);
    }
}
