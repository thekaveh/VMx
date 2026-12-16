using FluentAssertions;
using VMx.Components;
using VMx.Hierarchical;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// HIER-047 and HIER-048: parked-item ownership and the report of a resent instance
/// in <c>AttachMany</c> (spec/18 §6, ADR-0281).
/// </summary>
public class HIER_047_to_048_ParkedOwnershipTests
{
    private sealed class Model(string key, string? parentKey = null)
    {
        public string Key { get; } = key;
        public string? ParentKey { get; } = parentKey;
    }

    private sealed class Node(string key, string? parentKey = null)
        : HierarchicalVM<Model, Node>(
            new Model(key, parentKey),
            _ => [],
            new TestHub(),
            new TestDispatcher(),
            key)
    {
        public override ViewModelType Type => ViewModelType.Component;
    }

    private static BatchAttachResult<Node> Attach(Node root, IEnumerable<Node> items) =>
        root.AttachMany(
            items,
            node => node.Model.Key,
            node => node.Model.ParentKey is null
                ? BatchParentKey<string>.Root
                : BatchParentKey<string>.For(node.Model.ParentKey),
            MissingParentPolicy.Park);

    [Fact]
    [Trait("Conformance", "HIER-047")]
    public void HIER_047_Root_That_Gains_A_Parent_Hands_Its_Parked_Items_To_The_New_Root()
    {
        var root = new Node("R");
        var detached = new Node("A");
        var orphan = new Node("X", "P");
        Attach(detached, [orphan]);
        detached.ParkedAttachCount.Should().Be(1);

        root.AddChild(detached);

        // A now shares R's structural root, so both counts read the one parked list.
        root.ParkedAttachCount.Should().Be(1);
        detached.ParkedAttachCount.Should().Be(1);
        var parent = new Node("P");
        Attach(root, [parent]);
        orphan.HierarchicalParent.Should().BeSameAs(parent);
        root.ParkedAttachCount.Should().Be(0);
    }

    [Fact]
    [Trait("Conformance", "HIER-047")]
    public void HIER_047_ReparentChild_Hands_Its_Parked_Items_To_The_New_Root()
    {
        var root = new Node("R");
        var detached = new Node("A");
        var orphan = new Node("X", "P");
        Attach(detached, [orphan]);

        root.ReparentChild(detached);

        root.ParkedAttachCount.Should().Be(1);
        detached.ParkedAttachCount.Should().Be(1);
    }

    [Fact]
    [Trait("Conformance", "HIER-047")]
    public void HIER_047_A_Cycle_Refused_Link_Leaves_Both_Parked_Counts_Unchanged()
    {
        var a = new Node("A");
        var r = new Node("R");
        Attach(a, [new Node("X", "P")]);
        a.AddChild(r);
        a.ParkedAttachCount.Should().Be(1);
        r.ParkedAttachCount.Should().Be(1);

        var attachBack = () => r.AddChild(a);

        attachBack.Should().Throw<InvalidOperationException>();
        a.ParkedAttachCount.Should().Be(1);
        r.ParkedAttachCount.Should().Be(1);
    }

    [Fact]
    [Trait("Conformance", "HIER-048")]
    public void HIER_048_Resent_Parked_Instance_Is_Reported_Once()
    {
        var root = new Node("root");
        var orphan = new Node("X", "P");
        Attach(root, [orphan]);
        var parent = new Node("P");

        var result = Attach(root, [parent, orphan]);

        result.Added.Should().Equal(parent, orphan);
        result.Duplicates.Should().BeEmpty();
        result.Rejections.Should().BeEmpty();
    }

    [Fact]
    [Trait("Conformance", "HIER-048")]
    public void HIER_048_A_Different_Instance_With_The_Parked_Key_Is_A_Duplicate_Batch_Key()
    {
        var root = new Node("root");
        var orphan = new Node("X", "P");
        Attach(root, [orphan]);
        var other = new Node("X", "P");
        var parent = new Node("P");

        var result = Attach(root, [parent, other]);

        result.Added.Should().Contain(orphan);
        result.Duplicates.Should().ContainSingle().Which.Should().BeSameAs(other);
        result.Rejections.Should().ContainSingle(rejection => ReferenceEquals(rejection.Item, other))
            .Which.Reason.Should().Be(BatchAttachRejectionReason.DuplicateBatchKey);
    }

    [Fact]
    [Trait("Conformance", "HIER-048")]
    public void HIER_048_Parked_Item_Moved_And_Attached_By_The_Same_Batch_Leaves_No_Stale_Entry()
    {
        var root = new Node("R");
        var detached = new Node("A");
        var orphan = new Node("X", "P");
        Attach(detached, [orphan]);
        var parent = new Node("P");

        var result = Attach(root, [detached, parent, orphan]);

        result.Added.Should().Contain(orphan);
        root.ParkedAttachCount.Should().Be(0, "the moved copy of X is attached by this batch");
        var next = Attach(root, []);
        next.Duplicates.Should().BeEmpty();
        next.Rejections.Should().BeEmpty();
    }
}
