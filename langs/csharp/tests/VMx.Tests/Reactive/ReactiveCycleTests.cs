using FluentAssertions;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Cycles (R16.8): the graph-level cases of the prototype's <c>errors</c>,
/// <c>attack-r1-cycles</c> and <c>attack-r2-cycles</c> files. C1 and CC3 close
/// their cycle through a command predicate; see <see cref="ReactiveCommandTests"/>.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveCycleTests
{
    [Fact]
    public void After_A_Transient_Cycle_Is_Broken_Every_Node_Of_It_Recovers_And_Is_Announced()
    {
        // R16.8, R16.3 (prototype: attack-r1-cycles C2)
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var a = new ReactiveTestVM("a", hub);
        var b = new ReactiveTestVM("b", hub);
        var flag = a.State("flag", false);
        var bx = a.State("bx", 0);
        var fallback = a.State("fallback", 0);
        DerivedNode<int>? d = null;
        var c = a.ComputedNode("c", () => flag.Read() ? d!.Read() : fallback.Read());
        d = b.ComputedNode("d", () => bx.Read() + c.Read() + 1);
        a.Activate();
        b.Activate();
        var names = hub.HubNames();

        // One write closes the cycle (flag) and dirties the inner node directly (bx).
        ReactiveGraph.Change(() =>
        {
            flag.Write(true);
            bx.Write(1);
        });
        names.Take().Order(StringComparer.Ordinal).Should().Equal("a.bx", "a.c", "a.flag", "b.d");
        c.Error.Should().BeOfType<ReactiveCycleException>();
        d.Error.Should().BeOfType<ReactiveCycleException>();

        // The cycle is broken: c = fallback = 0, so d = 1 + 0 + 1 = 2.
        flag.Write(false);
        names.Take().Should().Equal("a.flag", "a.c", "b.d");
        d.Peek().Should().Be(2);

        fallback.Write(5);
        names.Take().Should().Equal("a.fallback", "a.c", "b.d");
        d.Peek().Should().Be(7);
        reports.Errors.Should().NotBeEmpty().And.AllBeOfType<ReactiveCycleException>();
    }

    /// <summary>Closes a ping/pong cycle with a state, reads <paramref name="reads"/> while it is closed, and returns the names that opening it announces.</summary>
    private static string[] CloseReadOpen(params string[] reads)
    {
        var vm = new ReactiveTestVM("loop");
        var closed = vm.State("closed", false);
        var n = vm.State("n", 1);
        DerivedNode<int>? pong = null;
        var ping = vm.ComputedNode("ping", () => closed.Read() ? pong!.Read() + 1 : n.Read());
        pong = vm.ComputedNode("pong", () => ping.Read() + 1);
        vm.Activate();
        pong.Peek().Should().Be(2);

        closed.Write(true);
        foreach (var name in reads)
        {
            var read = () => (name == "ping" ? ping : pong).Read();
            read.Should().Throw<ReactiveCycleException>();
        }
        var names = vm.MessageHub.HubNames();
        closed.Write(false);
        return names.ToArray();
    }

    [Fact]
    public void Opening_A_Cycle_Closed_By_A_State_Announces_Both_Nodes()
    {
        // R16.8 (prototype: attack-r1-cycles C3a, C3b)
        CloseReadOpen("ping", "pong").Should().Equal("loop.closed", "loop.ping", "loop.pong");
        CloseReadOpen("ping").Should().Equal("loop.closed", "loop.ping", "loop.pong");
    }

    [Fact]
    public void A_Cycle_Fails_With_The_Cycle_Exception_Before_And_After_Activation()
    {
        // R16.8 (prototype: errors; attack-r2-cycles CC1)
        var vm = new ReactiveTestVM("loop");
        DerivedNode<int>? pong = null;
        var ping = vm.ComputedNode("ping", () => pong!.Read() + 1);
        pong = vm.ComputedNode("pong", () => ping.Read() + 1);

        var readPing = () => ping.Read();
        var readPong = () => pong.Read();
        readPing.Should().Throw<ReactiveCycleException>().WithMessage("ReactiveTestVM(loop).ping was read during its own evaluation");
        vm.Activate();
        readPing.Should().Throw<ReactiveCycleException>();
        readPong.Should().Throw<ReactiveCycleException>();
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Memo_That_Reads_Itself_Fails_With_The_Cycle_Exception()
    {
        // R16.8 (prototype: errors)
        var vm = new ReactiveTestVM("self");
        DerivedNode<int>? self = null;
        self = vm.MemoNode<int>(_ => self!.Read() + 1);

        var read = () => self.Read();
        read.Should().Throw<ReactiveCycleException>();
    }

    [Fact]
    public void A_Self_Read_That_Is_Caught_Still_Fails_The_Node_And_The_Cycle_Recovers_When_It_Opens()
    {
        // R16.8: a cycle cannot be hidden.
        var vm = new ReactiveTestVM("hidden");
        var closed = vm.State("closed", false);
        DerivedNode<int>? n = null;
        n = vm.ComputedNode("n", () =>
        {
            if (!closed.Read()) return 5;
            try
            {
                return n!.Read() + 1;
            }
            catch (ReactiveCycleException)
            {
                return 0;
            }
        });
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        closed.Write(true);
        n.Error.Should().BeOfType<ReactiveCycleException>();
        var read = () => n.Read();
        read.Should().Throw<ReactiveCycleException>();

        closed.Write(false);
        names.Should().Equal("hidden.closed", "hidden.n", "hidden.closed", "hidden.n");
        n.Read().Should().Be(5);
    }

    [Fact]
    public void A_Cycle_Through_A_Memo_Of_One_View_Model_And_A_Computed_Of_Another_Recovers()
    {
        // R16.8 (prototype: attack-r2-cycles CC2)
        var hub = new MessageHub();
        var left = new ReactiveTestVM("left", hub);
        var right = new ReactiveTestVM("right", hub);
        var linked = left.State("linked", false);
        var baseValue = left.State("base", 1);
        DerivedNode<int>? total = null;
        var mirror = left.MemoNode<int>(_ => linked.Read() ? total!.Read() : baseValue.Read());
        total = right.ComputedNode("total", () => mirror.Read() + 10);
        right.Activate();
        total.Peek().Should().Be(11);

        linked.Write(true);
        var read = () => total.Read();
        read.Should().Throw<ReactiveCycleException>();
        var names = hub.HubNames();

        linked.Write(false);
        total.Peek().Should().Be(11);
        names.Where(name => name.StartsWith("right.", StringComparison.Ordinal)).Should().Equal("right.total");

        baseValue.Write(2);
        total.Peek().Should().Be(12);
    }

    [Fact]
    public void A_Self_Read_Through_Untracked_Is_Still_A_Cycle()
    {
        // R16.8 (prototype: attack-r2-cycles CC4)
        var vm = new ReactiveTestVM("self");
        DerivedNode<int>? self = null;
        self = vm.ComputedNode("value", () => ReactiveGraph.Untracked(() => self!.Read()) + 1);
        vm.Activate();

        var read = () => self.Read();
        read.Should().Throw<ReactiveCycleException>();
    }

    [Fact]
    public void A_Never_Evaluated_Node_Of_A_Disposed_Owner_That_Reads_Itself_Throws_The_Cycle_Exception()
    {
        // R5.6, R16.8: the direct call is a plain getter, and a plain getter's cycle throws too.
        var vm = new ReactiveTestVM("gone");
        DerivedNode<int>? self = null;
        self = vm.MemoNode<int>(_ => self!.Read() + 1);
        vm.Dispose();

        var read = () => self.Read();
        read.Should().Throw<ReactiveCycleException>();
        self.Evaluated.Should().BeFalse();
        self.Evaluating.Should().BeFalse();
    }

    [Fact]
    public void Two_Effects_That_Write_Each_Others_Inputs_Converge_Without_The_Bound()
    {
        // R9.2, R9.6 (prototype: attack-r2-cycles CC5)
        var vm = new ReactiveTestVM("pair");
        var celsius = vm.State("celsius", 0.0);
        var fahrenheit = vm.State("fahrenheit", 32.0);
        var runs = 0;
        var toFahrenheit = new StubEffect(vm, () =>
        {
            runs++;
            fahrenheit.Write((celsius.Read() * 9 / 5) + 32);
        });
        var toCelsius = new StubEffect(vm, () =>
        {
            runs++;
            celsius.Write((fahrenheit.Read() - 32) * 5 / 9);
        });
        toFahrenheit.Start();
        toCelsius.Start();
        runs = 0;

        celsius.Write(100);
        fahrenheit.Peek().Should().Be(212);
        celsius.Peek().Should().Be(100);
        runs.Should().BeLessThanOrEqualTo(4);

        fahrenheit.Write(32);
        celsius.Peek().Should().Be(0);
    }
}
