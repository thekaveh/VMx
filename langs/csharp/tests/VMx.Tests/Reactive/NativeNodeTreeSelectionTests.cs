using FluentAssertions;
using VMx.Hierarchical;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>The native node of <see cref="TreeSelection{TModel, TVM}"/> (R15.1, R15.2).</summary>
[Collection("Reactive")]
public sealed class NativeNodeTreeSelectionTests : NativeTrackingTests
{
    /// <summary>A root with one child, both on <c>Hub</c>, and a selection over them.</summary>
    private static (MessageHub Hub, Node Root, Node Child, TreeSelection<string, Node> Selection) Tree()
    {
        var hub = new MessageHub();
        var root = new Node(hub, "root");
        var child = new Node(hub, "child");
        root.AddChild(child);
        return (hub, root, child, new TreeSelection<string, Node>(root));
    }

    private static Action<Action> Observe(TreeSelection<string, Node> selection)
        => callback => selection.CurrentChanged.Subscribe(_ => callback());

    [Fact]
    public void Current_Is_Announced_Once_Per_Effective_Change()
    {
        // R15.1, R15.2: also when the current node leaves the tree.
        var (_, root, child, selection) = Tree();
        AssertFollowed(() => selection.Current?.Name, Observe(selection),
            (() => selection.Select(child), "child"), (() => selection.Select(root), "root"), (selection.Clear, null),
            (() => selection.Select(child), "child"), (child.Dispose, null));
        AssertHoldsTheDrain(Observe(selection), () => selection.Select(root), selection.Clear);
    }

    [Fact]
    public void A_Re_Entrant_Change_Commits_Where_It_Is_Made()
    {
        // R15.2: before its value, which waits behind the one being delivered.
        var (_, root, child, selection) = Tree();
        var current = new Watch<string?>(new MessageHub(), () => selection.Current?.Name);
        var seen = new List<string?>();
        selection.CurrentChanged.Subscribe(node =>
        {
            if (node != child) return;
            selection.Select(root);
            seen.Add(current.Value);
        });

        selection.Select(child);
        seen.Should().Equal("root");
        current.Announced.Should().Equal("root");
    }

    [Fact]
    public void A_Node_That_Leaves_The_Tree_Inside_A_Hub_Batch_Clears_The_Selection_When_The_Hub_Delivers()
    {
        // R15.2.
        var (hub, _, child, selection) = Tree();
        selection.Select(child);
        var current = new Watch<string?>(new MessageHub(), () => selection.Current?.Name);

        hub.Batch(() =>
        {
            child.Dispose();
            current.Value.Should().Be("child");
        });
        current.Announced.Should().Equal([null]);
    }

    [Fact]
    public void Disposal_Commits_The_Cleared_Node_And_Drops_The_Nodes()
    {
        // R15.1.
        var (_, _, child, selection) = Tree();
        selection.Select(child);
        var current = new Watch<string?>(new MessageHub(), () => selection.Current?.Name);

        selection.Dispose();
        current.Announced.Should().Equal([null]);
        NativeNodes.HasTable(selection).Should().BeFalse();

        var (_, _, _, empty) = Tree();
        var none = new Watch<string?>(new MessageHub(), () => empty.Current?.Name);
        empty.Dispose();
        none.Evaluations.Should().Be(1, "nothing was selected");
    }
}
