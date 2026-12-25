using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Equalities and errors (R6.10, R16): the graph-level cases of the
/// prototype's <c>errors</c> file, EE2 and EE3 of <c>attack-r2-errors</c>, and
/// the TypeScript phase-1 cases. The C# stream-fed route discards a failure,
/// so these tests check that such a failure reaches neither the writer nor the
/// reader (proposal §5.1).
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveErrorTests
{
    [Fact]
    public void A_Custom_Equality_Runs_Untracked()
    {
        // R6.10
        var vm = new ReactiveTestVM("equality");
        var gate = vm.State("gate", 1);
        var target = vm.State("target", 1, new DelegateComparer<int>((a, b) =>
        {
            gate.Read();
            return a == b;
        }));
        var effect = new StubEffect(vm, () => target.Write(2));

        effect.Start();
        effect.Sources.Should().BeEmpty();
        gate.Observers.Should().BeEmpty();
        target.Peek().Should().Be(2);
    }

    [Fact]
    public void A_Write_Inside_An_Equality_Throws_There_And_The_Equality_Still_Decides()
    {
        // R6.10, R16.7: an equality is an evaluation frame.
        var vm = new ReactiveTestVM("equality");
        var other = vm.State("other", 1);
        var refused = new List<Exception>();
        var writing = vm.State("writing", 1, new DelegateComparer<int>((_, _) =>
        {
            refused.Add(Record.Exception(() => other.Write(2))!);
            return true;
        }));
        var names = vm.MessageHub.HubNames();

        writing.Write(2).Should().BeFalse("the equality says equal");
        writing.Peek().Should().Be(1);
        other.Peek().Should().Be(1);
        refused.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
        names.Should().BeEmpty();
    }

    [Fact]
    public void An_Uncaught_Write_Inside_An_Equality_Counts_As_Not_Equal_And_Reaches_No_Writer()
    {
        // R6.10, R16.11 (TypeScript errors case)
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("equality");
        var other = vm.State("other", 1);
        var writing = vm.State("writing", 1, new DelegateComparer<int>((_, _) =>
        {
            other.Write(2);
            return true;
        }));
        var names = vm.MessageHub.HubNames();

        var write = () => writing.Write(2).Should().BeTrue();
        write.Should().NotThrow();
        writing.Peek().Should().Be(2);
        other.Peek().Should().Be(1);
        names.Should().Equal("equality.writing");
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void A_Write_Inside_The_Equality_Of_A_Pulled_Node_Fails_No_Frame()
    {
        // R6.10, R16.7: the equality of a node that a computed pulls runs in a
        // context of its own inside the computed's evaluation frame, so the
        // write's exception ends there and the computed does not fail.
        var vm = new ReactiveTestVM("pulled");
        var s = vm.State("s", 1);
        var t = vm.State("t", 1);
        var other = vm.State("other", 1);
        var calls = 0;
        var inner = new DerivedNode<int>(ReactiveNodeKind.Memo, vm, "inner", _ => t.Read(), new DelegateComparer<int>((a, b) =>
        {
            calls++;
            other.Write(9);
            return a == b;
        }));
        inner.Peek().Should().Be(1);
        var outer = vm.ComputedNode("outer", () => s.Read() + inner.Read());
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            s.Write(2);
            t.Write(2);
        });
        calls.Should().Be(1);
        outer.Error.Should().BeNull();
        outer.Read().Should().Be(4);
        names.Should().Equal("pulled.s", "pulled.t", "pulled.outer");
        other.Peek().Should().Be(1);
    }

    [Fact]
    public void An_Equality_That_Reads_Its_Own_Node_Reads_The_Previous_Value()
    {
        // R6.10: the node is clean, with its previous value, while its equality runs.
        var vm = new ReactiveTestVM("selfeq");
        var s = vm.State("s", 1);
        DerivedNode<int>? n = null;
        var seen = new List<int>();
        n = vm.ComputedNode("n", () => s.Read(), new DelegateComparer<int>((a, b) =>
        {
            seen.Add(n!.Peek());
            return a == b;
        }));
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        s.Write(2);
        seen.Should().Equal(1);
        n.Peek().Should().Be(2);
        names.Should().Equal("selfeq.s", "selfeq.n");
    }

    [Fact]
    public void An_Equality_That_Reads_A_Downstream_Node_Runs_Once()
    {
        // R6.10, R6.4: the downstream node is checked, not evaluated, inside
        // the equality, and the settle brings it up to date afterwards.
        var vm = new ReactiveTestVM("downeq");
        var a = vm.State("a", 1);
        DerivedNode<int>? after = null;
        var seen = new List<int>();
        var n = vm.ComputedNode("n", () => a.Read(), new DelegateComparer<int>((x, y) =>
        {
            seen.Add(after!.Peek());
            return x == y;
        }));
        after = vm.ComputedNode("after", () => n.Read() + 1);
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        a.Write(2);
        seen.Should().Equal(2);
        after.Peek().Should().Be(3);
        names.Should().Equal("downeq.a", "downeq.n", "downeq.after");
    }

    [Fact]
    public void A_Throwing_Comparer_Counts_As_Not_Equal_And_Its_Failure_Does_Not_Reach_The_Writer()
    {
        // R6.10, R16.11 (prototype: attack-r2-errors EE3): each equal write is
        // accepted and announced, and each call is reported once.
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("faulty");
        var calls = 0;
        var level = vm.State("level", 1, new DelegateComparer<int>((_, _) =>
        {
            calls++;
            throw new InvalidOperationException("equality failed");
        }));
        var names = vm.MessageHub.HubNames();

        var writes = () =>
        {
            level.Write(1).Should().BeTrue();
            level.Write(1).Should().BeTrue();
        };
        writes.Should().NotThrow();
        names.Should().Equal("faulty.level", "faulty.level");
        calls.Should().Be(2);
        reports.Messages.Should().Equal("equality failed", "equality failed");
    }

    [Fact]
    public void A_Throwing_Computed_Enters_Error_State_Is_Not_Memoized_And_Throws_On_Each_Read()
    {
        // R16.1, R16.3: a direct read throws to its reader.
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("errors");
        var level = vm.State("level", 1);
        var calls = 0;
        var reading = vm.ComputedNode("reading", () =>
        {
            calls++;
            var value = level.Read();
            return value < 0 ? throw new InvalidOperationException($"bad level {value}") : value;
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        var write = () => level.Write(-1);
        write.Should().NotThrow("the settle's report takes the stream-fed route");
        names.Take().Should().Equal("errors.level", "errors.reading");

        calls = 0;
        var read = () => reading.Read();
        read.Should().Throw<InvalidOperationException>().WithMessage("bad level -1");
        read.Should().Throw<InvalidOperationException>().WithMessage("bad level -1");
        calls.Should().Be(2);
        names.Should().BeEmpty("the same error again is no change");
        reports.Messages.Should().Equal(["bad level -1"], "the settle reports the change into error state, a direct read does not");
    }

    [Fact]
    public void Each_Change_Into_Error_State_And_To_A_Different_Error_Is_Reported_Once_By_The_Settle_That_Finds_It()
    {
        // R16.3
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("reports");
        var level = vm.State("level", 1);
        var reading = vm.ComputedNode("reading", () =>
        {
            var value = level.Read();
            return value < 0 ? throw new InvalidOperationException($"bad level {value}") : value;
        });
        vm.Activate();

        level.Write(-1);
        level.Write(-2);
        level.Write(3);
        level.Write(-4);
        var read = () => reading.Read();
        read.Should().Throw<InvalidOperationException>().WithMessage("bad level -4");
        reports.Messages.Should().Equal("bad level -1", "bad level -2", "bad level -4");
    }

    [Fact]
    public void An_Error_That_A_Read_Inside_A_Change_Scope_Finds_Is_Announced_Once_And_Not_Reported()
    {
        // R16.3: that read is a direct read, so its error goes to its reader.
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("scope");
        var level = vm.State("level", 1);
        var reading = vm.ComputedNode("reading", () =>
        {
            var value = level.Read();
            return value < 0 ? throw new InvalidOperationException($"bad level {value}") : value;
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            level.Write(-1);
            var read = () => reading.Read();
            read.Should().Throw<InvalidOperationException>().WithMessage("bad level -1");
        });
        names.Should().Equal("scope.level", "scope.reading");
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void A_Failed_Node_Is_Evaluated_Again_At_Most_Once_Per_Settle()
    {
        // R3.9, R6.4: two readers in one settle do not evaluate it again.
        var vm = new ReactiveTestVM("once");
        var level = vm.State("level", 1);
        var calls = 0;
        var failing = vm.ComputedNode("failing", () =>
        {
            calls++;
            var value = level.Read();
            return value < 0 ? throw new InvalidOperationException("negative") : value;
        });
        vm.ComputedNode("first", () => TryRead(failing));
        vm.ComputedNode("second", () => TryRead(failing));
        vm.Activate();
        calls = 0;

        level.Write(-1);
        calls.Should().Be(1);
        failing.Error.Should().BeOfType<InvalidOperationException>();
    }

    [Fact]
    public void A_Node_That_Only_Ever_Fails_Is_Not_Announced_Again_By_Later_Settles()
    {
        // R6.5, R16.2, R16.3: an error is an outcome, as a value is (the TypeScript fix beyond the prototype).
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("same");
        var other = vm.State("other", 1);
        var failing = vm.ComputedNode<int>("failing", () =>
        {
            other.Read();
            throw new InvalidOperationException("fixed");
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        other.Write(2);
        other.Write(3);
        names.Should().Equal("same.other", "same.other");
        failing.Error.Should().BeOfType<InvalidOperationException>();
        reports.Errors.Should().BeEmpty("a baseline and the same error again are not reported");
    }

    [Fact]
    public void Errors_Compare_By_Type_And_Message()
    {
        // R16.2
        var first = new InvalidOperationException("broken");
        ReactiveEquality.ErrorsEqual(first, first).Should().BeTrue();
        ReactiveEquality.ErrorsEqual(first, new InvalidOperationException("broken")).Should().BeTrue();
        ReactiveEquality.ErrorsEqual(first, new InvalidOperationException("other")).Should().BeFalse();
        ReactiveEquality.ErrorsEqual(first, new ArgumentException("broken")).Should().BeFalse();
        ReactiveEquality.ErrorsEqual(first, new ReactiveWriteException("broken")).Should().BeFalse("a subclass is another type");
        ReactiveEquality.ErrorsEqual(first, null).Should().BeFalse();
        ReactiveEquality.ErrorsEqual(null, null).Should().BeTrue();
    }

    [Fact]
    public void Value_To_Error_To_Another_Error_To_Value_Is_Announced_Once_Each_Also_To_Hub_Observers()
    {
        // R6.5, R16.1, R16.2 (prototype: errors; attack-r2-errors EE2): the
        // label that catches the error stays "fault" when the error changes.
        var vm = new ReactiveTestVM("source");
        var level = vm.State("level", 1);
        var calls = 0;
        var reading = vm.ComputedNode("reading", () =>
        {
            calls++;
            var value = level.Read();
            return value < 0 ? throw new InvalidOperationException($"bad level {value}") : value;
        });
        vm.ComputedNode("label", () =>
        {
            try
            {
                return $"ok {reading.Read()}";
            }
            catch (InvalidOperationException)
            {
                return "fault";
            }
        });
        var typed = vm.ComputedNode("typed", () => level.Read() switch
        {
            -1 => throw new InvalidOperationException("bad"),
            -2 => throw new ArgumentException("bad"),
            var value => value,
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        // By height, then index: reading and typed read level (height 1), label reads reading (height 2).
        level.Write(-1);
        names.Take().Should().Equal("source.level", "source.reading", "source.typed", "source.label");

        // Another message, and another type with the same message, are changes.
        level.Write(-2);
        names.Take().Should().Equal("source.level", "source.reading", "source.typed");

        calls = 0;
        var read = () => reading.Read();
        read.Should().Throw<InvalidOperationException>().WithMessage("bad level -2");
        read.Should().Throw<InvalidOperationException>().WithMessage("bad level -2");
        calls.Should().Be(2, "an error is never memoized");

        level.Write(3);
        names.Take().Should().Equal("source.level", "source.reading", "source.typed", "source.label");
        reading.Read().Should().Be(3);
        typed.Peek().Should().Be(3);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Write_Inside_An_Evaluation_Frame_Throws_Applies_Nothing_And_Leaves_The_Computed_In_Error_State(bool development)
    {
        // R6.2, R16.7 (prototype: errors, the write and predicate parts), in both settings of the switch
        ReactiveGraph.DevelopmentDiagnostics = development;
        try
        {
            var vm = new ReactiveTestVM("writer");
            var n = vm.State("n", 1);
            var armed = vm.State("armed", false);
            var external = new VersionNode(ReactiveNodeKind.Announcement, vm, "external");
            var caught = new List<Exception>();
            var writes = vm.ComputedNode("writes", () =>
            {
                if (!armed.Read()) return 0;
                caught.Add(Record.Exception(() => n.Write(5))!);
                return 0;
            });
            var bumps = vm.ComputedNode("bumps", () =>
            {
                ReactiveGraph.Bump(external);
                return 0;
            });
            var reader = vm.ComputedNode("reader", () => writes.Read() + 1);
            var throwing = vm.ComputedNode("throwing", () => n.Write(5) ? 1 : 0);
            vm.Activate();
            var names = vm.MessageHub.HubNames();

            // A caught write still applies nothing; an uncaught one fails the frame.
            armed.Write(true);
            caught.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
            n.Peek().Should().Be(1);
            names.Take().Should().Equal("writer.armed");

            throwing.Error.Should().BeOfType<ReactiveWriteException>();
            var readThrowing = () => throwing.Read();
            readThrowing.Should().Throw<ReactiveWriteException>();
            var readBumps = () => bumps.Read();
            readBumps.Should().Throw<ReactiveWriteException>();
            reader.Peek().Should().Be(1);
            n.Peek().Should().Be(1);
            external.Version.Should().Be(0);
            names.Should().BeEmpty();

            // A predicate frame that writes throws there too; phase 4 reads it as false.
            var command = new StubCommand(vm, () => n.Write(5));
            var evaluate = () => command.CanExecute();
            evaluate.Should().Throw<ReactiveWriteException>();
            n.Peek().Should().Be(1);
            ReactiveGraph.IsIdle.Should().BeTrue();
        }
        finally
        {
            ReactiveGraph.DevelopmentDiagnostics = null;
        }
    }

    [Fact]
    public void A_Baseline_That_Fails_Leaves_An_Error_Node_With_No_Announcement()
    {
        // R16.3, R4.1 step 3
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("baseline");
        var level = vm.State("level", -1);
        var names = vm.MessageHub.HubNames();
        var failing = vm.ComputedNode("failing", () =>
            level.Read() < 0 ? throw new InvalidOperationException("negative") : level.Read());

        var activate = () => vm.Activate();
        activate.Should().NotThrow();
        failing.Error.Should().BeOfType<InvalidOperationException>();
        names.Should().BeEmpty();
        reports.Errors.Should().BeEmpty();

        level.Write(2);
        names.Should().Equal("baseline.level", "baseline.failing");
    }

    [Fact]
    public void A_Throwing_Default_Equality_In_A_Settle_Leaves_The_Graph_Ready_For_The_Next_Write()
    {
        // R6.10: the default equality runs directly, so its exception reaches
        // the writer. The interrupted settle leaves nothing behind: low had
        // already changed and marked high when exploding threw, and high stays
        // marked but pending for no settle. The node whose comparison threw stays dirty.
        var vm = new ReactiveTestVM("bomb");
        var armed = new StrongBox<bool>(false);
        var s = vm.State("s", 1);
        var low = vm.ComputedNode("low", () => s.Read() + 1);
        var exploding = vm.ComputedNode("exploding", () => new Bomb(s.Read(), armed));
        var tens = vm.ComputedNode("tens", () => s.Read() * 10);
        var high = vm.ComputedNode("high", () => low.Read() + 1);
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        armed.Value = true;
        var error = Record.Exception(() => s.Write(2));
        armed.Value = false;
        error.Should().BeOfType<InvalidOperationException>().Which.Message.Should().Be("Equals failed");
        ReactiveGraph.IsIdle.Should().BeTrue();
        names.Should().BeEmpty("the interrupted settle queued nothing");
        low.Value.Should().Be(3);
        high.Color.Should().Be(ReactiveColor.Dirty);
        exploding.Color.Should().Be(ReactiveColor.Dirty);
        exploding.Peek().Value.Should().Be(2);

        // An unrelated write settles and announces only its own change.
        var t = vm.State("t", 0);
        t.Write(1);
        names.Take().Should().Equal("bomb.t");
        tens.Peek().Should().Be(20);

        // The nodes that the settle did not reach are brought up to date by the next settle that marks them.
        s.Write(3);
        names.Take().Should().Equal("bomb.s", "bomb.low", "bomb.exploding", "bomb.tens", "bomb.high");
        high.Peek().Should().Be(5);
    }

    [Fact]
    public void A_Throwing_Default_Equality_Applies_Nothing_In_A_Write_And_Leaves_The_Graph_Consistent_In_A_Scope()
    {
        // R6.2, R6.10, R7.3
        var vm = new ReactiveTestVM("partial");
        var armed = new StrongBox<bool>(false);
        var a = vm.State("a", 1);
        var b = vm.State("b", new Bomb(1, armed));
        var doubled = vm.ComputedNode("doubled", () => a.Read() * 2);
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        armed.Value = true;
        Record.Exception(() => b.Write(new Bomb(2, armed))).Should().BeOfType<InvalidOperationException>();
        b.Peek().Value.Should().Be(1);
        ReactiveGraph.IsIdle.Should().BeTrue();

        // Inside a scope the throw is the body's error: the writes before it stay and settle.
        Record.Exception(() => ReactiveGraph.Change(() =>
        {
            a.Write(2);
            b.Write(new Bomb(2, armed));
        })).Should().BeOfType<InvalidOperationException>();
        armed.Value = false;
        names.Take().Should().Equal("partial.a", "partial.doubled");
        doubled.Peek().Should().Be(4);
        b.Peek().Value.Should().Be(1);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Throwing_Default_Equality_In_The_Changed_Set_Leaves_The_Graph_Consistent()
    {
        // R6.5, R6.10: a change and a change back compare the settled value
        // with the current one when the scope exits.
        var vm = new ReactiveTestVM("changed");
        var armed = new StrongBox<bool>(false);
        var b = vm.State("b", new Bomb(1, armed));
        var names = vm.MessageHub.HubNames();

        var error = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            b.Write(new Bomb(2, armed));
            b.Write(new Bomb(1, armed));
            armed.Value = true;
        }));
        armed.Value = false;
        error.Should().BeOfType<InvalidOperationException>().Which.Message.Should().Be("Equals failed");
        ReactiveGraph.IsIdle.Should().BeTrue();
        names.Should().BeEmpty();

        b.Write(new Bomb(5, armed));
        names.Should().Equal("changed.b");
    }

    [Fact]
    public void Rethrowing_A_Stored_Error_Keeps_The_Length_Of_Its_Stack_Trace()
    {
        // R16.1, R3.9, R5.6: readers in one settle, and reads after disposal,
        // throw the node's stored error again without evaluating it.
        var vm = new ReactiveTestVM("trace");
        var level = vm.State("level", 1);
        var failing = vm.ComputedNode("failing", () =>
            level.Read() < 0 ? throw new InvalidOperationException("negative") : level.Read());
        var settleLengths = new List<int>();
        for (var i = 0; i < 5; i++)
        {
            vm.ComputedNode($"reader{i}", () =>
            {
                try
                {
                    return failing.Read();
                }
                catch (InvalidOperationException error)
                {
                    settleLengths.Add(error.StackTrace!.Length);
                    return 0;
                }
            });
        }
        vm.Activate();

        level.Write(-1);
        settleLengths.Should().HaveCount(5);
        settleLengths.Distinct().Should().ContainSingle();

        vm.Dispose();
        var disposedLengths = Enumerable.Range(0, 20)
            .Select(_ => Record.Exception(() => failing.Read())!.StackTrace!.Length)
            .ToList();
        disposedLengths.Distinct().Should().ContainSingle();
    }

    [Fact]
    public void A_Write_Inside_A_Default_Equality_During_A_Settle_Throws_There_And_Starts_No_Nested_Settle()
    {
        // R6.2, R6.10, R16.7: a default equality runs directly, but a write
        // from it while a settle runs (an evaluation's comparison or the
        // changed-set check) throws there, so each change is announced once.
        var vm = new ReactiveTestVM("direct");
        var s = vm.State("s", 1);
        var side = vm.State("side", 0);
        var armed = new StrongBox<bool>(false);
        var refused = new List<Exception>();
        void OnEquals()
        {
            if (armed.Value) refused.Add(Record.Exception(() => side.Write(side.Peek() + 1))!);
        }
        vm.ComputedNode("wrapped", () => new Writer(s.Read() / 10, OnEquals));
        var other = vm.ComputedNode("other", () => s.Read() * 2);
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        armed.Value = true;
        s.Write(2);
        names.Take().Should().Equal("direct.s", "direct.other");
        other.Peek().Should().Be(4);
        side.Peek().Should().Be(0);
        refused.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();

        armed.Value = false;
        refused.Clear();
        var w = vm.State("w", new Writer(1, OnEquals));
        ReactiveGraph.Change(() =>
        {
            w.Write(new Writer(2, OnEquals));
            w.Write(new Writer(1, OnEquals));
            armed.Value = true;
        });
        armed.Value = false;
        names.Should().BeEmpty();
        side.Peek().Should().Be(0);
        refused.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void The_Stream_Fed_Route_Never_Throws_Into_The_Settle()
    {
        // R16.3: the route discards, also when its test observer throws.
        var vm = new ReactiveTestVM("seam");
        var s = vm.State("s", 1);
        var failing = vm.ComputedNode("failing", () =>
            s.Read() < 0 ? throw new InvalidOperationException("negative") : s.Read());
        var label = vm.ComputedNode("label", () => TryRead(failing) == 0 ? "fault" : "ok");
        vm.Activate();
        var names = vm.MessageHub.HubNames();
        ReactiveGraph.StreamFedObserver = _ => throw new InvalidOperationException("observer failed");
        try
        {
            var write = () => s.Write(-1);
            write.Should().NotThrow();
            names.Should().Equal("seam.s", "seam.failing", "seam.label");
            label.Peek().Should().Be("fault");
        }
        finally
        {
            ReactiveGraph.StreamFedObserver = null;
        }
    }

    private static int TryRead(DerivedNode<int> node)
    {
        try
        {
            return node.Read();
        }
        catch (InvalidOperationException)
        {
            return 0;
        }
    }

    /// <summary>A value whose <see cref="Equals(Writer)"/> calls back into the test.</summary>
    private sealed class Writer(int value, Action onEquals) : IEquatable<Writer>
    {
        internal int Value { get; } = value;

        public bool Equals(Writer? other)
        {
            onEquals();
            return other is not null && other.Value == Value;
        }

        public override bool Equals(object? obj) => Equals(obj as Writer);

        public override int GetHashCode() => Value;
    }

    /// <summary>A value whose <see cref="Equals(Bomb)"/> throws while it is armed.</summary>
    private sealed class Bomb(int value, StrongBox<bool> armed) : IEquatable<Bomb>
    {
        internal int Value { get; } = value;

        public bool Equals(Bomb? other)
        {
            if (armed.Value) throw new InvalidOperationException("Equals failed");
            return other is not null && other.Value == Value;
        }

        public override bool Equals(object? obj) => Equals(obj as Bomb);

        public override int GetHashCode() => Value;
    }
}

/// <summary>An equality comparer built from a delegate: user code to the graph (R6.10).</summary>
internal sealed class DelegateComparer<T>(Func<T, T, bool> equals) : IEqualityComparer<T>
{
    public bool Equals(T? x, T? y) => equals(x!, y!);

    public int GetHashCode(T obj) => obj is null ? 0 : EqualityComparer<T>.Default.GetHashCode(obj);
}
