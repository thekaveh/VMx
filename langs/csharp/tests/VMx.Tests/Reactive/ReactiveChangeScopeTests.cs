using FluentAssertions;
using VMx.Reactive;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Change scopes and hub transactions (R7, R9.7): the graph-level cases of the
/// prototype's <c>settle</c> file, E5 of <c>attack-r1-errors</c>, and the
/// TypeScript phase-1 cases.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveChangeScopeTests
{
    /// <summary>A → B, A → C, B + C → D, activated; D counts its evaluations.</summary>
    private static (ReactiveTestVM Vm, SourceNode<int> A, DerivedNode<string> D, Func<int> DCalls) Diamond(string name)
    {
        var vm = new ReactiveTestVM(name);
        var a = vm.State("a", 1);
        var b = vm.ComputedNode("b", () => a.Read() + 1);
        var c = vm.ComputedNode("c", () => a.Read() * 10);
        var calls = 0;
        var d = vm.ComputedNode("d", () =>
        {
            calls++;
            return $"{b.Read()}:{c.Read()}";
        });
        vm.Activate();
        calls = 0;
        return (vm, a, d, () => calls);
    }

    [Fact]
    public void Writes_Inside_A_Scope_Settle_Once_At_The_Outermost_Exit_And_Reads_Inside_It_Are_Fresh()
    {
        // R7.1, R7.2 (prototype: settle)
        var (vm, a, d, dCalls) = Diamond("diamond");
        var names = vm.MessageHub.HubNames();
        var inside = new List<string>();

        ReactiveGraph.Change(() =>
        {
            a.Write(2);
            inside.Add(d.Read());
            a.Write(3);
            ReactiveGraph.Change(() => a.Write(4));
            names.Should().BeEmpty("nested scopes flatten: nothing settles before the outermost exit");
        });
        inside.Should().Equal("3:20");
        names.Should().Equal("diamond.a", "diamond.b", "diamond.c", "diamond.d");
        d.Peek().Should().Be("5:40");
        dCalls().Should().Be(2, "one fresh read inside the scope and one settle");
    }

    [Fact]
    public void A_State_That_Changed_And_Changed_Back_Inside_A_Scope_Is_Not_Announced()
    {
        // R7.2 (prototype: settle)
        var (vm, a, d, _) = Diamond("back");
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            a.Write(9);
            a.Write(1);
        });
        names.Should().BeEmpty();
        d.Peek().Should().Be("2:10");
    }

    [Fact]
    public void A_Scope_Returns_The_Result_Of_Its_Body()
    {
        // R7.1
        var vm = new ReactiveTestVM("result");
        var a = vm.State("a", 1);

        ReactiveGraph.Change(() => a.Write(2)).Should().BeTrue();
        ReactiveGraph.Change(() => a.Peek() * 10).Should().Be(20);
    }

    [Fact]
    public void A_Throwing_Body_Keeps_Its_Writes_Settles_Drains_And_Rethrows_Its_Own_Error()
    {
        // R7.3 (prototype: settle)
        var (vm, a, d, _) = Diamond("throws");
        var names = vm.MessageHub.HubNames();
        var bodyError = new InvalidOperationException("body failed");

        var thrown = Record.Exception(() => ReactiveGraph.Change(() =>
        {
            a.Write(7);
            throw bodyError;
        }));
        thrown.Should().BeSameAs(bodyError);
        a.Peek().Should().Be(7);
        d.Peek().Should().Be("8:70");
        names.Should().Equal("throws.a", "throws.b", "throws.c", "throws.d");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Body_Error_Takes_Precedence_Over_A_Failing_Observer_And_Over_An_Overflow()
    {
        // R7.3, R16.10, R9.6
        var vm = new ReactiveTestVM("precedence");
        var a = vm.State("a", 0);
        var observed = new List<string>();
        vm.OnLocal(name => observed.Add(name));
        vm.OnLocal(name =>
        {
            if (name == "a" && a.Peek() == 1) throw new InvalidOperationException("observer failed");
        });
        var bodyError = new InvalidOperationException("body failed");

        Record.Exception(() => ReactiveGraph.Change(() =>
        {
            a.Write(1);
            throw bodyError;
        })).Should().BeSameAs(bodyError);
        observed.Should().Equal("a");

        ReactiveGraph.DevelopmentDiagnostics = true;
        try
        {
            vm.OnLocal(name =>
            {
                if (name == "a" && a.Peek() >= 2) a.Write(a.Peek() + 1);
            });
            Record.Exception(() => ReactiveGraph.Change(() =>
            {
                a.Write(2);
                throw bodyError;
            })).Should().BeSameAs(bodyError);
            observed.Should().HaveCount(1 + 10_000, "the drain stopped at the bound");
            ReactiveGraph.IsIdle.Should().BeTrue();
        }
        finally
        {
            ReactiveGraph.DevelopmentDiagnostics = null;
        }
    }

    [Fact]
    public void Change_Inside_An_Evaluation_Frame_Throws_The_Write_Exception_And_Runs_Nothing()
    {
        // R7.4, R16.7 (prototype: settle)
        var vm = new ReactiveTestVM("frame");
        var ran = false;
        var bad = vm.ComputedNode("bad", () => ReactiveGraph.Change(() =>
        {
            ran = true;
            return 1;
        }));
        vm.Activate();

        var read = () => bad.Read();
        read.Should().Throw<ReactiveWriteException>();
        ran.Should().BeFalse();
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public async Task A_Scope_Holds_Only_For_The_Synchronous_Run_Of_Its_Body()
    {
        // R7.4, R18.7: code after an await runs outside the scope (prototype: settle).
        var (vm, a, _, _) = Diamond("async");
        var names = vm.MessageHub.HubNames();
        var afterAwait = new List<string[]>();
        // The gate opens once Change has returned, so the continuation never
        // runs while the scope's settle and drain still run on this thread
        // (the drain has no cross-thread waits before phase 9).
        var exited = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var pending = ReactiveGraph.Change(async () =>
        {
            a.Write(2);
            await exited.Task;
            afterAwait.Add(names.ToArray());
            a.Write(3);
            afterAwait.Add(names.ToArray());
        });
        exited.SetResult(true);
        await pending;
        afterAwait[0].Should().Equal("async.a", "async.b", "async.c", "async.d");
        afterAwait[1].Should().HaveCount(8, "the write after the await settled on its own");
    }

    [Fact]
    public void A_Change_Scope_Opens_No_Hub_Batch()
    {
        // R7.5: a direct send inside a scope is delivered at once, the writes at its exit.
        var vm = new ReactiveTestVM("direct");
        var a = vm.State("a", 1);
        var names = vm.MessageHub.HubNames();

        ReactiveGraph.Change(() =>
        {
            a.Write(2);
            vm.Announce("manual");
            names.Take().Should().Equal("direct.manual");
        });
        names.Should().Equal("direct.a");
    }

    [Fact]
    public void Inside_A_Hub_Batch_The_Local_Events_Happen_At_Once_And_The_Hub_Messages_Wait()
    {
        // R8.3, R9.7, R7.5 (prototype: settle)
        var vm = new ReactiveTestVM("batch");
        var a = vm.State("a", 1);
        vm.ComputedNode("b", () => a.Read() + 1);
        vm.Activate();
        var events = vm.Deliveries();

        vm.MessageHub.Batch(() =>
        {
            a.Write(2);
            events.Take().Should().Equal("local:batch.a", "local:batch.b");
        });
        events.Should().Equal("hub:batch.a", "hub:batch.b");
    }

    [Fact]
    public void A_Hub_Batch_Opens_No_Change_Scope_So_Two_Writes_Are_Two_Settles()
    {
        // R7.5 (prototype: settle)
        var (vm, a, _, _) = Diamond("batched");
        var names = vm.MessageHub.HubNames();

        vm.MessageHub.Batch(() =>
        {
            a.Write(2);
            a.Write(3);
        });
        names.Where(name => name == "batched.d").Should().HaveCount(2);
    }

    [Fact]
    public void Without_A_Scope_Each_Accepted_Write_Announces_Its_Changes_And_Nothing_Is_Merged()
    {
        // R7.6
        var vm = new ReactiveTestVM("merge");
        var s = vm.State("s", 1);
        var names = vm.MessageHub.HubNames();

        s.Write(2);
        s.Write(3);
        names.Should().Equal("merge.s", "merge.s");
    }

    [Fact]
    public void A_Value_Then_An_Error_Then_The_Value_Inside_One_Scope_Is_No_Change()
    {
        // R7.2, R16.1, R16.3 (prototype: attack-r1-errors E5): nothing is
        // announced or reported, and the error reaches only the reader inside the scope.
        using var reports = new StreamFedReports();
        var vm = new ReactiveTestVM("source");
        var level = vm.State("level", 1);
        var reading = vm.ComputedNode("reading", () => level.Read() < 0
            ? throw new InvalidOperationException($"bad level {level.Read()}")
            : level.Read());
        vm.Activate();
        var names = vm.MessageHub.HubNames();

        var scope = () => ReactiveGraph.Change(() =>
        {
            level.Write(-3);
            var read = () => reading.Read();
            read.Should().Throw<InvalidOperationException>().WithMessage("bad level -3");
            level.Write(1);
        });
        scope.Should().NotThrow();
        names.Should().BeEmpty();
        reports.Errors.Should().BeEmpty();
        reading.Peek().Should().Be(1);
    }
}
