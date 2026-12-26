using FluentAssertions;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Re-entrancy of reactions: a start or a run is never re-entered by its own
/// write (R12.9), the skip rule (R9.2), writes that observers and comparers make
/// while the graph propagates (R6.10, R9.3), level-triggered reactions (R12.11)
/// and reactions registered inside a reaction (R12.10). Ports the prototype's
/// <c>attack-r1-reentrancy</c> and <c>attack-r2-reentrancy</c> files.
/// </summary>
[Collection("Reactive")]
public class ReactionReentrancyAttackTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();

    /// <summary>Registers an effect that sets <paramref name="flag"/> in its first run, and later reads <see cref="HostVM.N"/>.</summary>
    private static IDisposable Normalize(HostVM vm, Signal<bool> flag) => vm.Effect(() =>
    {
        var seen = flag.Value;
        vm.Log.Add($"enter:{seen}");
        if (!seen) flag.Value = true;
        else vm.Log.Add($"n:{vm.N}");
        vm.Log.Add($"exit:{seen}");
    });

    // ── A first run that writes what it read (attack-r1) ────────────────────

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void The_First_Run_Completes_Before_The_Run_That_It_Caused_Starts(bool whileConstructed)
    {
        // R9.2, R12.2, R12.9: at the construct, and registered while Constructed.
        var vm = new HostVM(_hub);
        var flag = vm.Signal(false);
        if (whileConstructed) vm.Construct();
        Normalize(vm, flag);
        if (!whileConstructed) vm.Construct();
        vm.Log.Take().Should().Equal("enter:False", "exit:False", "enter:True", "n:0", "exit:True");

        // R5.2: the effect keeps the reads of its latest run.
        vm.N = 1;
        vm.Log.Should().Equal("enter:True", "n:1", "exit:True");
    }

    [Fact]
    public void Every_Cleanup_That_A_Run_Returned_Runs_Exactly_Once()
    {
        // R12.3, R12.9
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            var n = vm.N;
            if (n == 0) vm.N = 1;
            vm.Log.Add($"open:{n}");
            return () => vm.Log.Add($"close:{n}");
        });
        vm.Construct();
        vm.Destruct();
        vm.Log.Should().Equal("open:0", "close:0", "open:1", "close:1");
    }

    [Fact]
    public void An_Immediate_Handler_That_Writes_What_Its_Select_Reads_Is_Not_Reentered()
    {
        // R12.4, R12.9
        var vm = new HostVM(_hub);
        vm.Reaction(() => vm.N, (value, _) =>
        {
            vm.Log.Add($"enter:{value}");
            if (value == 0) vm.N = 1;
            vm.Log.Add($"exit:{value}");
        }, new() { Immediate = true });
        vm.Construct();
        vm.Log.Should().Equal("enter:0", "exit:0", "enter:1", "exit:1");
    }

    [Fact]
    public void A_First_Run_That_Writes_What_It_Read_And_Then_Throws_Leaves_No_Pending_Run()
    {
        // R9.2, R12.12: registered while Constructed, where the effect stays active.
        var vm = new HostVM(_hub);
        vm.Construct();
        vm.Invoking(host => host.Effect(() =>
        {
            var n = host.N;
            host.Log.Add($"run:{n}");
            if (n > 0) return;
            host.N = 1;
            throw new InvalidOperationException("first run");
        })).Should().Throw<InvalidOperationException>().WithMessage("first run");
        vm.Log.Should().Equal("run:0");
        vm.N = 2;
        vm.Log.Should().Equal("run:0", "run:2");
    }

    [Fact]
    public void A_Start_Inside_A_Drain_Runs_At_Its_Call_Site_And_Is_Never_Queued()
    {
        // R12.9
        var vm = new HostVM(_hub);
        vm.Construct();
        var trigger = new HostVM(_hub, "trigger");
        _hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.Log.Add("before");
            vm.Effect(() => vm.Log.Add("run"));
            vm.Log.Add("after");
        });
        trigger.N = 1;
        vm.Log.Should().Equal("before", "run", "after");
    }

    [Fact]
    public void A_Start_And_A_Library_Mutation_Inside_A_Change_Scope_Are_Delivered_At_The_End_Of_The_Scope()
    {
        // R7, R12.9, R15.2
        var vm = new HostVM(_hub);
        vm.Construct();
        var list = NativeSupport.List(_hub);
        var sum = new Watch<int>(_hub, () => vm.N + list.Count);
        vm.Change(() =>
        {
            vm.Effect(() => vm.N = 1);
            list.Add(NativeSupport.Row(_hub, "row"));
            sum.Announced.Should().BeEmpty();
            sum.Value.Should().Be(2, "a read inside the scope is fresh");
        });
        sum.Announced.Should().Equal(2);
    }

    // ── Writes during the drain (attack-r1) ─────────────────────────────────

    [Fact]
    public void A_Hub_Observer_That_Writes_During_A_Delivery_Keeps_The_Drain_Fifo_And_Lossless()
    {
        // R9.3, R9.4
        var vm = new PairVM(_hub);
        ReactiveActivation.Activate(vm);
        _hub.OnHub(vm, nameof(vm.A), () =>
        {
            if (vm.A == 2) vm.A = 3;
        });
        var seen = new List<string>();
        foreach (var name in new[] { nameof(vm.A), nameof(vm.Label) })
            _hub.OnHub(vm, name, () => seen.Add($"{name}={vm.A}/{vm.Label}"));
        vm.A = 2;
        seen.Should().Equal("A=3/x3", "Label=3/x3", "A=3/x3", "Label=3/x3");
    }

    [Fact]
    public void Inside_A_Run_A_Write_Settles_At_Once_Is_Announced_After_The_Run_And_Causes_No_Second_Run()
    {
        // R9.2, R9.3, R12.9
        var vm = new PairVM(_hub);
        var source = new HostVM(_hub, "source");
        var log = new List<string>();
        vm.Effect(() =>
        {
            vm.A = source.N * 2;
            // Read after the write: the run sees the settled value.
            log.Add($"effect:{vm.Label}");
        });
        vm.Construct();
        _hub.Messages.Subscribe(message => log.Add(NativeSupport.Describe(message)));
        log.Clear();
        source.N = 3;
        log.Should().Equal("source.N", "effect:x6", "pair.A", "pair.Label");
    }

    [Fact]
    public void A_CanExecuteChanged_Handler_That_Writes_What_The_Predicate_Reads_Converges_At_One_Stack_Depth()
    {
        // R9.3, R10.2, R10.3: each raise is a drain entry.
        var vm = new HostVM(_hub);
        var step = vm.Command(() => { }, () => vm.N < 3);
        var depths = new List<int>();
        step.CanExecuteChanged += (_, _) =>
        {
            depths.Add(new System.Diagnostics.StackTrace().FrameCount);
            if (step.Allowed()) vm.N++;
        };
        step.Allowed().Should().BeTrue();
        vm.N = 1;
        vm.N.Should().Be(3);
        depths.Should().HaveCount(3);
        depths.Distinct().Should().ContainSingle();
    }

    // ── Comparers (attack-r2) ───────────────────────────────────────────────

    [Fact]
    public void The_Reads_Of_A_Comparer_Are_No_Dependencies_Of_The_Effect_That_Writes_The_State()
    {
        // R5.5, R6.10
        var settings = new HostVM(_hub, "settings");
        var sensor = new HostVM(_hub, "sensor");
        var display = new RegisteringVM("display", _hub);
        var shown = display.ObservableState("Shown", 0, new WithinTolerance(settings));
        var runs = 0;
        display.Effect(() =>
        {
            runs++;
            shown.Value = sensor.N;
        });
        display.Construct();
        settings.N = 5;
        runs.Should().Be(1, "the effect reads only the sensor");
        sensor.N = 3;
        runs.Should().Be(2);
        shown.Peek().Should().Be(0, "within the tolerance");
    }

    private sealed class WithinTolerance(HostVM settings) : IEqualityComparer<int>
    {
        public bool Equals(int x, int y) => Math.Abs(x - y) <= settings.N;

        public int GetHashCode(int value) => 0;
    }

    [Fact]
    public void The_Reads_Of_A_Reactions_Comparer_Are_No_Dependencies_And_Its_Writes_Are_Refused()
    {
        // R6.10, R12.4, R16.7: the select runs in the frame, the comparison does
        // not. A comparer that throws is reported and counts as a change.
        using var reports = new StreamFedReports();
        var settings = new HostVM(_hub, "settings");
        var vm = new HostVM(_hub);
        vm.Reaction(() => vm.N, (value, previous) => vm.Log.Add($"{previous}->{value}"),
            new() { Comparer = new WithinTolerance(settings) });
        vm.Reaction(() => vm.N, (value, _) => vm.Log.Add($"changed:{value}"), new() { Comparer = new Writing(settings) });
        vm.Construct();
        vm.N = 1;
        settings.N = 1;
        vm.N = 2;
        vm.Log.Should().Equal("0->1", "changed:1", "changed:2");
        settings.N.Should().Be(1);
        reports.Errors.Should().HaveCount(2).And.AllBeOfType<ReactiveWriteException>();
    }

    private sealed class Writing(HostVM target) : IEqualityComparer<int>
    {
        public bool Equals(int x, int y)
        {
            target.N = 99;
            return false;
        }

        public int GetHashCode(int value) => 0;
    }

    // ── Writes made during a drain (attack-r2) ──────────────────────────────

    [Fact]
    public void A_Reaction_Delivers_Each_Top_Level_Write_And_Samples_Two_Writes_During_A_Drain_Once()
    {
        // R9.4, R12.11
        HostVM Toggle(string name)
        {
            var vm = new HostVM(_hub, name);
            vm.Reaction(() => vm.N, (value, previous) => vm.Log.Add($"{previous}->{value}"));
            vm.Construct();
            return vm;
        }
        var top = Toggle("top");
        top.N = 1;
        top.N = 0;
        top.Log.Should().Equal("0->1", "1->0");

        var nested = Toggle("nested");
        var trigger = new HostVM(_hub, "trigger");
        _hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            nested.N = 1;
            nested.N = 0;
        });
        var names = _hub.HubNames();
        trigger.N = 1;
        nested.Log.Should().BeEmpty("the reaction sampled the final value");
        names.Should().Equal("trigger.N", "nested.N", "nested.N");
    }

    // ── Reactions registered inside a reaction (attack-r2) ──────────────────

    [Fact]
    public void An_Effect_That_Registers_An_Effect_In_Each_Run_Keeps_Only_That_Of_Its_Latest_Run()
    {
        // R12.10
        var vm = new HostVM(_hub);
        var mode = vm.Signal("a");
        vm.Effect(() =>
        {
            var current = mode.Value;
            vm.Effect(() => vm.Log.Add($"{current}:{vm.N}"));
        });
        vm.Construct();
        foreach (var next in new[] { "b", "c", "d" }) mode.Value = next;
        vm.ReactionsForTesting.Should().HaveCount(2);
        vm.Log.Clear();
        vm.N = 1;
        vm.Log.Should().Equal("d:1");
    }
}
