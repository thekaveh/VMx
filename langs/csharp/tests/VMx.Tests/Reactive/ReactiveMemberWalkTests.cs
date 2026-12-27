using FluentAssertions;
using VMx.Capabilities;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Walks that visit registered members (R11.6, ADR-0236 §2.4): a node's members
/// come after its children, in registration order and depth-first. Ports the walk
/// cases of the prototype's <c>members</c> file. The aggregate case has no C#
/// form, because the aggregates are sealed and register no member.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveMemberWalkTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    private MemberVM Leaf(string name) => new(name, _log, _hub);

    private static string[] Names(IEnumerable<IComponentVM> vms) => vms.Select(vm => vm.Name).ToArray();

    /// <summary>A view-model that lists some of its members as its tree children (ADR-0402).</summary>
    private sealed class PanelVM(IMessageHub hub) : RegisteringVM("P", hub), IEnumerable<IComponentVM>
    {
        internal List<IComponentVM> Listed { get; } = [];

        public IEnumerator<IComponentVM> GetEnumerator() => Listed.GetEnumerator();

        System.Collections.IEnumerator System.Collections.IEnumerable.GetEnumerator() => GetEnumerator();
    }

    /// <summary>An expandable leaf, collapsed until a test expands it.</summary>
    private sealed class FolderVM(IMessageHub hub) : RegisteringVM("F", hub), IExpandable
    {
        public bool IsExpanded { get; private set; }

        public bool CanExpand() => !IsExpanded;

        public void Expand() => IsExpanded = true;
    }

    [Fact]
    public void Walk_Yields_The_Children_Then_The_Members_Depth_First()
    {
        // R11.6.
        var shelf = new ShelfVM("C", _log, _hub) { Leaf("X") };
        var first = shelf.Member(Leaf("M1"));
        first.Member(Leaf("M2"));
        Names(Tree.Tree.Walk(shelf)).Should().Equal("C", "X", "M1", "M2");
        shelf.Member(Leaf("M3"));
        Names(Tree.Tree.Walk(shelf)).Should().Equal("C", "X", "M1", "M2", "M3");
        Names(Tree.Tree.WalkExpanded(shelf)).Should().Equal("C", "X", "M1", "M2", "M3");
        Names(Tree.Tree.ChildrenOf(shelf)).Should().Equal("X", "M1", "M3");
    }

    [Fact]
    public void A_Member_That_The_Children_Yielded_Is_Visited_Once()
    {
        // R11.6.
        var panel = new PanelVM(_hub);
        var left = panel.Member(Leaf("left"));
        panel.Member(Leaf("right"));
        panel.Listed.Add(left);
        Names(Tree.Tree.Walk(panel)).Should().Equal("P", "left", "right");
    }

    [Fact]
    public void WalkExpanded_Skips_The_Members_Of_A_Collapsed_Node()
    {
        // R11.6, EXP-005.
        var folder = new FolderVM(_hub);
        folder.Member(Leaf("member"));
        Names(Tree.Tree.WalkExpanded(folder)).Should().Equal("F");
        Names(Tree.Tree.Walk(folder)).Should().Equal("F", "member");
        folder.Expand();
        Names(Tree.Tree.WalkExpanded(folder)).Should().Equal("F", "member");
    }

    [Fact]
    public void Find_Returns_A_Member_Without_A_Visit_To_Its_Members()
    {
        // R11.6, spec/13 §3.
        var shelf = new ShelfVM("C", _log, _hub) { Leaf("X") };
        var first = shelf.Member(Leaf("M1"));
        first.Member(Leaf("M2"));
        var visited = new List<string>();
        Tree.Tree.Find(shelf, node =>
        {
            visited.Add(node.Name);
            return node.Name == "M1";
        }).Should().BeSameAs(first);
        visited.Should().Equal("C", "X", "M1");
    }

    [Fact]
    public void A_ViewModel_Registered_Only_With_OwnMember_And_A_Disposed_Member_Are_Not_Visited()
    {
        // R11.5, R11.6.
        var leaf = Leaf("L");
        var held = leaf.Hold(Leaf("held"));
        Names(Tree.Tree.Walk(leaf)).Should().Equal("L");
        leaf.Member(held);
        Names(Tree.Tree.Walk(leaf)).Should().Equal("L", "held");
        held.Dispose();
        Names(Tree.Tree.Walk(leaf)).Should().Equal("L");
    }

    [Fact]
    public void A_Decorator_Is_Walked_With_The_Members_Of_The_ViewModel_It_Wraps()
    {
        // R3.8, R11.6.
        var inner = new LabelVM(_hub);
        var face = new FaceVM(inner);
        face.Member(Leaf("M"));
        var shelf = new ShelfVM("C", _log, _hub) { face };
        Names(Tree.Tree.Walk(shelf)).Should().Equal("C", "inner", "M");
        Names(Tree.Tree.Walk(inner)).Should().Equal("inner", "M");
    }

    [Fact]
    public void A_Deep_Member_Chain_Is_Walked_And_Activated_Without_Recursion()
    {
        // R11.6, R4.1 step 2, ADR-0247 D3: a walk with one call frame per level overflows this stack.
        const int levels = 10_000;
        Exception? failure = null;
        var thread = new Thread(() => failure = NativeSupport.ThrownBy(() =>
        {
            var chain = Enumerable.Range(0, levels).Select(index => Leaf($"n{index}")).ToArray();
            // From the bottom, so that each owner has no owner yet.
            for (var depth = levels - 1; depth > 0; depth--) chain[depth - 1].Member(chain[depth]);
            Tree.Tree.Walk(chain[0]).Count().Should().Be(levels);
            ReactiveGraph.Activate(chain[0]);
            chain[^1].IsActivated().Should().BeTrue();
            // Deepest first: each one leaves its owner's list (R11.5).
            for (var depth = levels - 1; depth >= 0; depth--) chain[depth].Dispose();
        }), 512 * 1024);
        thread.Start();
        thread.Join(Liveness.HangGuard).Should().BeTrue();
        failure.Should().BeNull();
    }
}
