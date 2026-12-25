using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Messages;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Writes, settles and ordering (R6, R8): the graph-level cases of the
/// prototype's <c>settle</c> file and the TypeScript phase-1 cases.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveSettleTests
{
    /// <summary>A → B, A → C, B + C → D (R6.9), activated, with its evaluations and the B/C pairs that D read.</summary>
    private sealed class Diamond
    {
        internal Diamond(string name)
        {
            Vm = new ReactiveTestVM(name);
            A = Vm.State("a", 1);
            B = Vm.ComputedNode("b", () =>
            {
                Evaluations.Add("b");
                return A.Read() + 1;
            });
            C = Vm.ComputedNode("c", () =>
            {
                Evaluations.Add("c");
                return A.Read() * 10;
            });
            D = Vm.ComputedNode("d", () =>
            {
                Evaluations.Add("d");
                var pair = $"{B.Read()}:{C.Read()}";
                Seen.Add(pair);
                return pair;
            });
            Vm.Activate();
            Evaluations.Clear();
            Seen.Clear();
        }

        internal ReactiveTestVM Vm { get; }
        internal SourceNode<int> A { get; }
        internal DerivedNode<int> B { get; }
        internal DerivedNode<int> C { get; }
        internal DerivedNode<string> D { get; }
        internal List<string> Evaluations { get; } = [];
        internal List<string> Seen { get; } = [];
    }

    [Fact]
    public void Each_Changed_Value_Is_One_Helper_Call_Hub_Message_First()
    {
        // R8.3, R6.6 a (prototype: settle)
        var diamond = new Diamond("diamond");
        var deliveries = diamond.Vm.Deliveries();

        diamond.A.Write(2);
        deliveries.Should().Equal(
            "hub:diamond.a", "local:diamond.a", "hub:diamond.b", "local:diamond.b",
            "hub:diamond.c", "local:diamond.c", "hub:diamond.d", "local:diamond.d");
    }

    [Fact]
    public void An_Equal_Re_Evaluation_Keeps_Its_Version_And_Its_Dependents_Become_Clean_Without_An_Evaluation()
    {
        // R6.4, R6.5 (prototype: settle)
        var vm = new ReactiveTestVM("parity");
        var n = vm.State("n", 1);
        var odd = vm.ComputedNode("odd", () => n.Read() % 2 == 1);
        var textEvaluations = 0;
        var text = vm.ComputedNode("text", () =>
        {
            textEvaluations++;
            return odd.Read() ? "odd" : "even";
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();
        var version = odd.Version;
        textEvaluations = 0;

        n.Write(3);
        names.Take().Should().Equal("parity.n");
        odd.Version.Should().Be(version);
        textEvaluations.Should().Be(0);
        text.Color.Should().Be(ReactiveColor.Clean);

        n.Write(4);
        names.Take().Should().Equal("parity.n", "parity.odd", "parity.text");
        odd.Version.Should().Be(version + 1);
        textEvaluations.Should().Be(1);
    }

    [Fact]
    public void A_Write_Calls_An_Equality_At_Most_Once_For_One_Pair_Of_Values()
    {
        // R6.5: the changed set reuses the comparison of the write and of the evaluation.
        var vm = new ReactiveTestVM("compare");
        var stateCalls = new CountingComparer<int>();
        var computedCalls = new CountingComparer<int>();
        var s = vm.State("s", 1, stateCalls);
        vm.ComputedNode("doubled", () => s.Read() * 2, computedCalls);
        vm.ComputedNode("parity", () => s.Read() % 2, computedCalls);
        vm.Activate();
        var names = vm.MessageHub.HubNames();
        computedCalls.Pairs.Clear();

        s.Write(3);
        names.Take().Should().Equal("compare.s", "compare.doubled");
        stateCalls.Pairs.Should().Equal("1=3");
        computedCalls.Pairs.Should().Equal("2=6", "1=1");

        // A change and a change back in one scope: each pair is compared once.
        stateCalls.Pairs.Clear();
        computedCalls.Pairs.Clear();
        ReactiveGraph.Change(() =>
        {
            s.Write(5);
            s.Write(3);
        });
        names.Should().BeEmpty();
        stateCalls.Pairs.Should().Equal("3=5", "5=3", "3=3");
        computedCalls.Pairs.Should().Equal("6=6", "1=1");
    }

    [Fact]
    public void One_Write_Of_A_Diamond_Evaluates_B_C_And_D_Once_Each_And_Announces_D_Once()
    {
        // R6.9 (prototype: settle, glitch freedom)
        var diamond = new Diamond("diamond");
        var names = diamond.Vm.MessageHub.HubNames();

        diamond.A.Write(5);
        diamond.Evaluations.Should().Equal("b", "c", "d");
        diamond.Seen.Should().Equal("6:50");
        diamond.D.Peek().Should().Be("6:50");
        names.Where(name => name == "diamond.d").Should().ContainSingle();
    }

    [Fact]
    public void Two_Writes_Of_A_Diamond_Are_Two_Settles_And_Announce_D_Twice()
    {
        // R6.9, R7.6 (prototype: settle, losslessness)
        var diamond = new Diamond("twice");
        var names = diamond.Vm.MessageHub.HubNames();

        diamond.A.Write(2);
        diamond.A.Write(3);
        names.Where(name => name == "twice.d").Should().HaveCount(2);
    }

    [Fact]
    public void A_Name_That_An_Outer_And_A_Nested_Settle_Both_Change_Is_Announced_By_Both()
    {
        // R9.4: observers read the state that is current at delivery (prototype: settle).
        var diamond = new Diamond("lossless");
        var values = new List<string>();
        diamond.Vm.MessageHub.Messages.Subscribe(message =>
        {
            if (message is not IPropertyChangedMessage<object> changed) return;
            if (changed.PropertyName == "a" && diamond.A.Peek() == 2) diamond.A.Write(3);
            if (changed.PropertyName == "d") values.Add(diamond.D.Peek());
        });

        diamond.A.Write(2);
        values.Should().Equal("4:30", "4:30");
    }

    [Fact]
    public void One_Settle_Announces_By_Height_Then_Index_Then_Raises_Commands_Then_Runs_Reactions()
    {
        // R6.6, R8.1 (prototype: settle). Creation order differs from the
        // order of the entries: top is created before low, the effects before
        // the commands, and the second command and effect read first.
        var vm = new ReactiveTestVM("ordered");
        var x = vm.State("x", 1);
        var y = vm.State("y", 1);
        DerivedNode<int>? low = null;
        var top = vm.ComputedNode("top", () => low!.Read() + 1);
        low = vm.ComputedNode("low", () => x.Read() + y.Read());
        vm.Activate();
        var events = new List<string>();
        vm.MessageHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed) events.Add($"hub:{changed.PropertyName}");
        });
        var firstEffect = new StubEffect(vm, () => events.Add($"reaction1:{top.Read()}"));
        var secondEffect = new StubEffect(vm, () => events.Add($"reaction2:{top.Read()}"));
        var firstCommand = new StubCommand(vm, () => x.Read() > 0, () => events.Add("raise1"));
        var secondCommand = new StubCommand(vm, () => x.Read() > 0, () => events.Add("raise2"));
        secondEffect.Start();
        firstEffect.Start();
        secondCommand.CanExecute();
        firstCommand.CanExecute();
        events.Clear();

        ReactiveGraph.Change(() =>
        {
            y.Write(2);
            x.Write(3);
        });
        events.Should().Equal(
            "hub:x", "hub:y", "hub:low", "hub:top", "raise1", "raise2", "reaction1:6", "reaction2:6");
    }

    [Fact]
    public void The_Entries_Of_Separate_Settles_Keep_FIFO_Order()
    {
        // R8.2, R9.3
        var vm = new ReactiveTestVM("fifo");
        var a = vm.State("a", 0);
        var b = vm.State("b", 0);
        vm.ComputedNode("c", () => a.Read() + 1);
        vm.Activate();
        var names = vm.LocalNames();
        vm.OnLocal(name =>
        {
            if (name == "a") b.Write(1);
        });

        a.Write(1);
        // b's settle comes after the entries that a's settle queued before it.
        names.Should().Equal("a", "c", "b");
    }

    [Fact]
    public void Invalidating_Several_Computeds_And_Bumping_An_Announcement_Node_Are_One_Write_Each()
    {
        // R6.1
        var vm = new ReactiveTestVM("bumps");
        var outside = 1;
        var first = vm.ComputedNode("first", () => outside);
        var second = vm.ComputedNode("second", () => outside * 10);
        var joins = 0;
        vm.ComputedNode("join", () =>
        {
            joins++;
            return first.Read() + second.Read();
        });
        var external = new VersionNode(ReactiveNodeKind.Announcement, vm, "external");
        var reads = new List<long>();
        var effect = new StubEffect(vm, () => reads.Add(external.Read()));
        vm.Activate();
        effect.Start();
        var names = vm.MessageHub.HubNames();
        joins = 0;

        outside = 2;
        ReactiveGraph.Bump(vm.InvalidationOf(first), vm.InvalidationOf(second));
        joins.Should().Be(1);
        names.Take().Should().Equal("bumps.first", "bumps.second", "bumps.join");

        // An announcement node is not published: a bump runs its readers and announces nothing.
        ReactiveGraph.Bump(external);
        reads.Should().Equal(0, 1);
        names.Should().BeEmpty();
    }

    [Fact]
    public void After_One_Raise_A_Command_Frame_Has_No_Sources_Until_It_Is_Evaluated_Again()
    {
        // R6.6 b, R10.3
        var vm = new ReactiveTestVM("command");
        var x = vm.State("x", 1);
        var raises = 0;
        var command = new StubCommand(vm, () => x.Read() > 0, () => raises++);

        command.CanExecute().Should().BeTrue();
        command.Sources.Should().ContainSingle();

        x.Write(2);
        raises.Should().Be(1);
        command.Sources.Should().BeEmpty();
        x.Observers.Should().BeEmpty();

        x.Write(3);
        raises.Should().Be(1);

        command.CanExecute().Should().BeTrue();
        x.Write(4);
        raises.Should().Be(2);
    }

    [Fact]
    public void A_Write_Is_Accepted_Only_When_It_Changes_A_Value_Of_A_Live_Owner()
    {
        // R6.2
        var vm = new ReactiveTestVM("accept");
        var s = vm.State("s", 1);
        var names = vm.MessageHub.HubNames();
        var version = s.Version;

        s.Write(1).Should().BeFalse();
        s.Version.Should().Be(version);
        names.Should().BeEmpty();
        ReactiveGraph.IsIdle.Should().BeTrue();

        s.Write(2).Should().BeTrue();
        names.Should().Equal("accept.s");

        // A write to the node of an owner that published Disposed is ignored without an error.
        var gone = new TestOwner("Gone(x)");
        var node = new SourceNode<int>(ReactiveNodeKind.State, gone, "s", 1);
        gone.Disposing = true;
        node.Write(2).Should().BeFalse();
        node.Peek().Should().Be(1);
        node.Version.Should().Be(0);
    }

    [Fact]
    public void A_Bump_Ignores_The_Nodes_Of_An_Owner_That_Published_Disposed()
    {
        // R6.2: a bump is always accepted, except for a disposed owner's nodes.
        var vm = new ReactiveTestVM("bump");
        var gone = new TestOwner("Gone(x)") { Disposing = true };
        var dead = new VersionNode(ReactiveNodeKind.Invalidation, gone, "dead");
        var live = new VersionNode(ReactiveNodeKind.Invalidation, vm, "live");
        var reads = new List<string>();
        var effect = new StubEffect(vm, () => reads.Add($"{dead.Read()}/{live.Read()}"));
        effect.Start();

        ReactiveGraph.Bump(dead);
        dead.Version.Should().Be(0);
        reads.Should().Equal("0/0");
        ReactiveGraph.IsIdle.Should().BeTrue();

        ReactiveGraph.Bump(dead, live);
        dead.Version.Should().Be(0);
        live.Version.Should().Be(1);
        reads.Should().Equal("0/0", "0/1");
    }

    [Fact]
    public void An_Accepted_Write_Bumps_The_Version_And_Brings_The_Dependents_Up_To_Date_Before_It_Returns()
    {
        // R6.3, R6.7
        var vm = new ReactiveTestVM("commit");
        var s = vm.State("s", 1);
        var a = vm.ComputedNode("a", () => s.Read());
        var b = vm.ComputedNode("b", () => a.Read());
        vm.Activate();
        var names = vm.MessageHub.HubNames();
        var sBefore = s.Version;
        var bBefore = b.Version;

        s.Write(2).Should().BeTrue();
        s.Version.Should().Be(sBefore + 1);
        a.Value.Should().Be(2);
        b.Value.Should().Be(2);
        b.Version.Should().Be(bBefore + 1);
        b.Color.Should().Be(ReactiveColor.Clean);
        names.Should().Equal("commit.s", "commit.a", "commit.b");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void An_Eager_Computed_Is_Evaluated_Once_Per_Write_And_A_Memo_No_Eager_Node_Reads_Stays_Dirty()
    {
        // R6.4, R3.11
        var vm = new ReactiveTestVM("eager");
        var s = vm.State("s", 1);
        var publishedRuns = 0;
        var memoRuns = 0;
        vm.ComputedNode("published", () =>
        {
            publishedRuns++;
            return s.Read();
        });
        var memo = vm.MemoNode<int>(_ =>
        {
            memoRuns++;
            return s.Read();
        });
        vm.Activate();
        memo.Peek().Should().Be(1);
        publishedRuns = 0;
        memoRuns = 0;

        s.Write(2);
        publishedRuns.Should().Be(1);
        memoRuns.Should().Be(0);
        memo.Color.Should().Be(ReactiveColor.Dirty);
        memo.Read().Should().Be(2);
        memoRuns.Should().Be(1);
    }

    [Fact]
    public void A_Node_That_Only_A_Reaction_Reads_Is_Brought_Up_To_Date_By_Settles()
    {
        // R6.4 iii: a memo in the dependency set of a reaction is eager.
        var vm = new ReactiveTestVM("reaction");
        var x = vm.State("x", 1);
        var doubled = vm.MemoNode<int>(_ => x.Read() * 2);
        var seen = new List<int>();
        var effect = new StubEffect(vm, () => seen.Add(doubled.Read()));
        effect.Start();

        x.Write(2);
        seen.Should().Equal(2, 4);
    }

    [Fact]
    public void A_Node_That_Only_A_Command_Reads_Is_Brought_Up_To_Date_By_Settles()
    {
        // R6.4 ii: a memo in the dependency set of a command is eager.
        var vm = new ReactiveTestVM("command");
        var x = vm.State("x", 1);
        var doubled = vm.MemoNode<int>(_ => x.Read() * 2);
        var raises = 0;
        var command = new StubCommand(vm, () => doubled.Read() > 0, () => raises++);
        command.CanExecute().Should().BeTrue();

        x.Write(2);
        raises.Should().Be(1);
        doubled.Color.Should().Be(ReactiveColor.Clean);
        doubled.Value.Should().Be(4);
    }

    [Fact]
    public void A_State_Node_Has_Height_Zero_And_A_Computed_One_More_Than_Its_Highest_Dependency()
    {
        // R6.8
        var vm = new ReactiveTestVM("height");
        var flag = vm.State("flag", true);
        var s = vm.State("s", 1);
        var a = vm.ComputedNode("a", () => s.Read());
        var b = vm.ComputedNode("b", () => a.Read());
        var branch = vm.ComputedNode("branch", () => flag.Read() ? b.Read() : s.Read());
        var none = new DerivedNode<int>(ReactiveNodeKind.Memo, vm, "none", _ => 0);
        vm.Activate();
        none.Peek().Should().Be(0);

        s.Height.Should().Be(0);
        vm.InvalidationOf(a).Height.Should().Be(0);
        a.Height.Should().Be(1);
        b.Height.Should().Be(2);
        branch.Height.Should().Be(3);
        none.Height.Should().Be(1, "a derived node with no dependency has height 1");

        // After a branch switch the height follows the current dependencies.
        flag.Write(false);
        branch.Height.Should().Be(1);
        flag.Write(true);
        branch.Height.Should().Be(3);
    }

    [Fact]
    public void A_Settle_Keeps_No_Old_Value_Alive()
    {
        // R6.5: the settled values are released once the changed set is known.
        var vm = new ReactiveTestVM("retain");
        var (s, mirror, first) = Retained(vm);

        s.Write(new Payload(2));
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        first.IsAlive.Should().BeFalse("no snapshot or remembered comparison keeps the old value");
        mirror.Peek().Value.Should().Be(2);
    }

    /// <summary>A state and its activated mirror, and a weak reference to their first value, which no frame of the caller holds.</summary>
    [MethodImpl(MethodImplOptions.NoInlining)]
    private static (SourceNode<Payload> S, DerivedNode<Payload> Mirror, WeakReference First) Retained(ReactiveTestVM vm)
    {
        var s = vm.State("s", new Payload(1));
        var mirror = vm.ComputedNode("mirror", () => s.Read());
        vm.Activate();
        return (s, mirror, new WeakReference(s.Peek()));
    }

    [Fact]
    public void A_Baseline_Inside_A_Change_Scope_Is_No_Change()
    {
        // R4.1 step 3 at graph level: a baseline is the settled value, so only the write is announced.
        var vm = new ReactiveTestVM("baseline");
        var s = vm.State("s", 1);
        var doubled = vm.ComputedNode("doubled", () => s.Read() * 2);
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            s.Write(2);
            vm.Activate();
        });
        names.Take().Should().Equal("baseline.s");
        doubled.Peek().Should().Be(4);

        s.Write(3);
        names.Take().Should().Equal("baseline.s", "baseline.doubled");
    }

    /// <summary>A class value that a test can watch for release.</summary>
    private sealed class Payload(int value) : IEquatable<Payload>
    {
        internal int Value { get; } = value;

        public bool Equals(Payload? other) => other is not null && other.Value == Value;

        public override bool Equals(object? obj) => Equals(obj as Payload);

        public override int GetHashCode() => Value;
    }
}

/// <summary>A comparer that records each pair it compares as <c>a=b</c>.</summary>
internal sealed class CountingComparer<T> : IEqualityComparer<T>
{
    internal List<string> Pairs { get; } = [];

    public bool Equals(T? x, T? y)
    {
        Pairs.Add($"{x}={y}");
        return EqualityComparer<T>.Default.Equals(x, y);
    }

    public int GetHashCode(T obj) => obj is null ? 0 : EqualityComparer<T>.Default.GetHashCode(obj);
}
