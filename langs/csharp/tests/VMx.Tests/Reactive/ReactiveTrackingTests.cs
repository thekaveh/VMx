using FluentAssertions;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Tracking (R5, R18.7) and invalidation (R3.10, R6.1): the graph-level cases
/// of the prototype's <c>tracking</c> file and the TypeScript phase-1 cases.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveTrackingTests
{
    [Fact]
    public void Each_Run_Replaces_The_Dependency_Set_And_Records_The_Versions_It_Read()
    {
        // R5.1, R5.2
        var vm = new ReactiveTestVM("frame");
        var flag = vm.State("flag", true);
        var a = vm.State("a", 1);
        var b = vm.State("b", 2);
        var seen = new List<int>();
        var effect = new StubEffect(vm, () => seen.Add(flag.Read() ? a.Read() : b.Read()));

        effect.Start();
        effect.Sources.Should().Equal(flag, a);
        effect.SourceVersions.Should().Equal(flag.Version, a.Version);

        flag.Write(false);
        seen.Should().Equal(1, 2);
        effect.Sources.Should().Equal(flag, b);
        effect.SourceVersions.Should().Equal(flag.Version, b.Version);
        a.Observers.Should().BeEmpty("the branch switch dropped the old edge");
        b.Observers.Should().Contain(effect);
    }

    [Fact]
    public void A_Callback_Option_And_A_Sibling_View_Models_State_Belong_To_The_Running_Frame()
    {
        // R5.3
        var owner = new ReactiveTestVM("owner");
        var sibling = new ReactiveTestVM("sibling");
        var label = owner.State("label", "a");
        var value = sibling.State("value", 1);
        Func<string> labelOption = () => label.Read();
        var seen = new List<object>();
        var effect = new StubEffect(owner, () =>
        {
            seen.Add(labelOption());
            seen.Add(value.Read());
        });

        effect.Start();
        effect.Sources.Should().Equal(label, value);
        seen.Should().Equal("a", 1);
    }

    [Fact]
    public void A_Member_Computed_Over_A_Callback_And_A_Sibling_State_Are_Tracked_Through_The_Computed()
    {
        // R5.3, R5.4 (prototype: tracking)
        var hub = new MessageHub();
        var owner = new ReactiveTestVM("owner", hub);
        var child = new ReactiveTestVM("child", hub);
        var sibling = new ReactiveTestVM("sibling", hub);
        var mode = owner.State("mode", "light");
        var page = owner.Signal("page", "home");
        Func<string> pageOption = () => page.Read();
        var label = child.ComputedNode("label", () => pageOption().ToUpperInvariant());
        var summary = owner.ComputedNode("summary", () => $"{label.Read()}/{mode.Read()}");
        sibling.ComputedNode("echo", () => mode.Read().ToUpperInvariant());
        child.Activate();
        owner.Activate();
        sibling.Activate();
        var names = hub.HubNames();

        page.Write("settings");
        names.Take().Should().Equal("child.label", "owner.summary");
        summary.Peek().Should().Be("SETTINGS/light");
        // The owner's computed depends on the member's computed node, not on the signal behind it.
        summary.Sources.Should().Contain(label).And.Contain(mode).And.NotContain(page);

        // By height: echo reads mode (height 1), summary reads label (height 2).
        mode.Write("dark");
        names.Take().Should().Equal("owner.mode", "sibling.echo", "owner.summary");
    }

    [Fact]
    public void A_Frame_That_Reads_A_Dirty_Computed_Records_One_Edge_To_It_With_Its_Updated_Version()
    {
        // R5.4, R9.2
        var vm = new ReactiveTestVM("computed");
        var x = vm.State("x", 1);
        var doubled = vm.MemoNode<int>(_ => x.Read() * 2);
        doubled.Peek().Should().Be(2);
        x.Write(2);
        doubled.Color.Should().Be(ReactiveColor.Dirty, "no eager node reads the memo");
        var before = doubled.Version;
        var seen = new List<int>();
        var effect = new StubEffect(vm, () => seen.Add(doubled.Read()));

        effect.Start();
        seen.Should().Equal(4);
        effect.Sources.Should().Equal(doubled);
        doubled.Version.Should().Be(before + 1);
        effect.SourceVersions.Should().Equal(doubled.Version);
        x.Observers.Should().NotContain(effect);

        x.Write(3);
        seen.Should().Equal(4, 6);
    }

    [Fact]
    public void Untracked_Peek_And_Reads_Outside_Every_Frame_Record_Nothing_And_No_Node_Depends_On_Itself()
    {
        // R5.5
        var vm = new ReactiveTestVM("untracked");
        var a = vm.State("a", 1);
        var b = vm.State("b", 2);
        a.Read().Should().Be(1);
        a.Observers.Should().BeEmpty();

        var seen = new List<int>();
        var effect = new StubEffect(vm, () =>
        {
            seen.Add(ReactiveGraph.Untracked(() => a.Read()));
            seen.Add(b.Peek());
            ReactiveGraph.Untracked(() => seen.Add(a.Read() + b.Read()));
        });
        effect.Start();
        effect.Sources.Should().BeEmpty();
        seen.Should().Equal(1, 2, 3);

        // A memo that reads its own node through a source read: the read is no edge.
        DerivedNode<int>? self = null;
        self = new DerivedNode<int>(ReactiveNodeKind.Memo, vm, "self", _ =>
        {
            ReactiveGraph.ReadSource(self!);
            return self!.Value + 1;
        });
        self.Read().Should().Be(1);
        self.Sources.Should().BeEmpty();
        self.Observers.Should().BeEmpty();
    }

    [Fact]
    public void Computeds_That_Read_Through_Untracked_And_Peek_Record_Nothing()
    {
        // R5.5 (prototype: tracking)
        var vm = new ReactiveTestVM("owner");
        var mode = vm.State("mode", "light");
        var page = vm.Signal("page", "home");
        var peeked = vm.ComputedNode("peeked", () => page.Peek());
        var hidden = vm.ComputedNode("hidden", () => ReactiveGraph.Untracked(() => mode.Read()));
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        mode.Write("dark");
        page.Write("about");
        names.Should().Equal("owner.mode");
        peeked.Peek().Should().Be("home");
        hidden.Peek().Should().Be("light");
        // Each computed reads only its invalidation node.
        peeked.Sources.Should().ContainSingle().Which.Kind.Should().Be(ReactiveNodeKind.Invalidation);
        hidden.Sources.Should().ContainSingle().Which.Kind.Should().Be(ReactiveNodeKind.Invalidation);
    }

    [Fact]
    public void Reads_After_Disposal_Return_The_Last_Value_And_Record_Nothing()
    {
        // R5.6, R6.2
        var vm = new ReactiveTestVM("disposed");
        var x = vm.State("x", 1);
        var outside = 0;
        var doubledCalls = 0;
        var doubled = vm.ComputedNode("doubled", () =>
        {
            doubledCalls++;
            return (x.Read() * 2) + outside;
        });
        var calls = 0;
        var lazy = vm.MemoNode<int>(_ =>
        {
            calls++;
            return x.Read() + 10;
        });
        vm.Activate();
        doubled.Peek().Should().Be(2);

        vm.Dispose();
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        x.Write(5).Should().BeFalse("a write to a disposed owner's node is ignored");
        outside = 100;
        doubledCalls = 0;

        var reader = new ReactiveTestVM("reader");
        var seen = new List<int>();
        var effect = new StubEffect(reader, () =>
        {
            seen.Add(doubled.Read());
            seen.Add(x.Read());
            seen.Add(lazy.Read());
            seen.Add(lazy.Peek());
        });
        effect.Start();
        seen.Should().Equal(2, 1, 11, 11);
        // An evaluated computed returns its last value without its function;
        // a never-evaluated memo calls its function on each read, without memoizing.
        doubledCalls.Should().Be(0);
        calls.Should().Be(2);
        lazy.Evaluated.Should().BeFalse();
        effect.Sources.Should().BeEmpty();
        doubled.Observers.Should().BeEmpty();
        lazy.Observers.Should().BeEmpty();
    }

    [Fact]
    public void A_Frame_Open_On_One_Thread_Records_No_Read_Made_On_Another()
    {
        // R18.7: frames are per thread.
        var vm = new ReactiveTestVM("threads");
        var a = vm.State("a", 1);
        var b = vm.State("b", 2);
        var readElsewhere = 0;
        var effect = new StubEffect(vm, () =>
        {
            a.Read();
            var thread = new Thread(() => readElsewhere = b.Read());
            thread.Start();
            thread.Join();
        });

        effect.Start();
        readElsewhere.Should().Be(2);
        effect.Sources.Should().Equal(a);
        b.Observers.Should().BeEmpty();
    }

    [Fact]
    public void An_Invalidation_Re_Evaluates_A_Computed_Over_An_Outside_Input_And_Announces_Only_A_Change()
    {
        // R3.10, R6.1 (prototype: tracking)
        var vm = new ReactiveTestVM("bookmark");
        var marked = new HashSet<string>();
        var isMarked = vm.ComputedNode("marked", () => marked.Contains("a"));
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Bump(vm.InvalidationOf(isMarked));
        names.Should().BeEmpty();

        marked.Add("a");
        ReactiveGraph.Bump(vm.InvalidationOf(isMarked));
        names.Should().Equal("bookmark.marked");
        isMarked.Peek().Should().BeTrue();
    }

    [Fact]
    public void Invalidating_A_Memo_Re_Evaluates_It_And_Its_Dependents()
    {
        // R3.10, R3.11, R6.1 (prototype: tracking)
        var vm = new ReactiveTestVM("bookmark");
        var marked = new List<string>();
        var upper = vm.MemoNode<string>(_ => string.Join(",", marked).ToUpperInvariant());
        var memoText = vm.ComputedNode("memoText", () => upper.Read());
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        marked.Add("b");
        ReactiveGraph.Bump(vm.InvalidationOf(upper));
        names.Should().Equal("bookmark.memoText");
        memoText.Peek().Should().Be("B");
    }

    [Fact]
    public void An_Invalidation_Reaches_The_Readers_Of_A_Computed_Of_A_View_Model_That_Is_Not_Activated()
    {
        // R3.10, R6.4 (prototype: tracking)
        var hub = new MessageHub();
        var bookmark = new ReactiveTestVM("bookmark", hub);
        var marked = new HashSet<string>();
        var isMarked = bookmark.ComputedNode("marked", () => marked.Contains("a"));
        var reader = new ReactiveTestVM("reader", hub);
        reader.ComputedNode("text", () => isMarked.Read() ? "marked" : "free");
        reader.Activate();
        var names = hub.HubNames();

        marked.Add("a");
        ReactiveGraph.Bump(bookmark.InvalidationOf(isMarked));
        names.Should().Equal("reader.text");
    }
}
