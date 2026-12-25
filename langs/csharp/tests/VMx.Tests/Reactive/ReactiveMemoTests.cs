using FluentAssertions;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Memoization with fresh values (R3.9, R6.5, R7.2): the graph-level cases of
/// the prototype's <c>attack-r1-memo</c> and <c>attack-r2-memo</c> files. The
/// staleness-check cases (M2, MM1, MM2) belong to the diagnostics of phase 8.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveMemoTests
{
    [Fact]
    public void An_Equal_Fresh_List_Is_Announced_Under_The_Default_Equality_And_Kept_Under_The_Sequence_Equality()
    {
        // R3.9, R6.5 (prototype: attack-r1-memo M1)
        var vm = new ReactiveTestVM("lists");
        var n = vm.State("n", 1);
        var noise = vm.State("noise", 0);
        var fresh = vm.ComputedNode<IReadOnlyList<int>>("fresh", () =>
        {
            noise.Read();
            return new[] { n.Read() };
        });
        var stable = vm.ComputedNode<IReadOnlyList<int>>("stable", () =>
        {
            noise.Read();
            return new[] { n.Read() };
        }, SequenceEqualityComparer<int>.Instance);
        vm.Activate();
        var freshBefore = fresh.Peek();
        var stableBefore = stable.Peek();
        fresh.Peek().Should().BeSameAs(freshBefore, "a memoized read returns the same instance");
        var names = vm.MessageHub.HubNames();

        noise.Write(1);
        names.Should().Equal("lists.noise", "lists.fresh");
        fresh.Peek().Should().NotBeSameAs(freshBefore);
        stable.Peek().Should().BeSameAs(stableBefore);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Read_Of_A_Memoized_Computed_Does_Not_Run_Its_Function_Again(bool development)
    {
        // R3.9 (prototype: attack-r1-memo M3), in both settings of the switch (R19.13)
        ReactiveGraph.DevelopmentDiagnostics = development;
        try
        {
            var vm = new ReactiveTestVM("counted");
            var n = vm.State("n", 1);
            var calls = 0;
            var twice = vm.ComputedNode("twice", () =>
            {
                calls++;
                return n.Read() * 2;
            });
            vm.Activate();
            calls = 0;

            for (var i = 0; i < 5; i++) twice.Read().Should().Be(2);
            calls.Should().Be(0);
        }
        finally
        {
            ReactiveGraph.DevelopmentDiagnostics = null;
        }
    }

    [Fact]
    public void A_Scope_Whose_Writes_Cancel_Out_Still_Announces_A_Fresh_Object_Under_The_Default_Equality()
    {
        // R7.2 (prototype: attack-r1-memo M4): the state and a string over it
        // are not announced; a fresh object with reference equality is.
        var vm = new ReactiveTestVM("box");
        var x = vm.State("x", 0);
        vm.ComputedNode("point", () => new Point(x.Read()));
        vm.ComputedNode("label", () => $"x={x.Read()}");
        vm.ComputedNode("record", () => new PointRecord(x.Read()));
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            x.Write(1);
            x.Write(0);
        });
        // A record has value equality by default, so it is not announced.
        names.Should().Equal("box.point");
    }

    [Fact]
    public void A_Diamond_Whose_Fresh_Branch_The_Sequence_Equality_Keeps_Evaluates_And_Announces_The_Join_Once()
    {
        // R6.4, R6.9 (prototype: attack-r2-memo MM3)
        var vm = new ReactiveTestVM("diamond");
        var n = vm.State("n", 1);
        var parity = vm.ComputedNode<IReadOnlyList<string>>(
            "parity",
            () => new[] { n.Read() % 2 == 0 ? "even" : "odd" },
            SequenceEqualityComparer<string>.Instance);
        var size = vm.ComputedNode("size", () => n.Read());
        var evaluations = 0;
        var joined = vm.ComputedNode("joined", () =>
        {
            evaluations++;
            return $"{string.Concat(parity.Read())}:{size.Read()}";
        });
        vm.Activate();
        var parityBefore = parity.Peek();
        evaluations = 0;
        var names = vm.MessageHub.HubNames();

        n.Write(3);
        parity.Peek().Should().BeSameAs(parityBefore, "the sequence equality kept the old instance");
        evaluations.Should().Be(1);
        names.Should().Equal("diamond.n", "diamond.size", "diamond.joined");
        joined.Peek().Should().Be("odd:3");
    }

    [Fact]
    public void The_Sequence_Equality_Compares_Two_Lists_Item_By_Item_And_Runs_Directly()
    {
        // §4.3, §4.7, R6.10: the default and the shallow equality are library code.
        var comparer = SequenceEqualityComparer<string?>.Instance;
        comparer.Equals(["a", "b"], new List<string?> { "a", "b" }).Should().BeTrue();
        comparer.Equals(["a"], ["a", "b"]).Should().BeFalse();
        comparer.Equals(["a", null], ["a", "c"]).Should().BeFalse();
        comparer.Equals(["a", null], ["a", null]).Should().BeTrue();
        comparer.Equals(null, null).Should().BeTrue();
        comparer.Equals(["a"], null).Should().BeFalse();
        comparer.GetHashCode(["a", null]).Should().Be(comparer.GetHashCode(new List<string?> { "a", null }));
        ReactiveEquality.RunsDirectly(comparer).Should().BeTrue();
        ReactiveEquality.RunsDirectly(EqualityComparer<int>.Default).Should().BeTrue();
        ReactiveEquality.RunsDirectly(new CountingComparer<int>()).Should().BeFalse();
    }

    private sealed class Point(int x)
    {
        internal int X { get; } = x;
    }

    private sealed record PointRecord(int X);
}
