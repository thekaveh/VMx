using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The reactions of a view-model (R12): <c>Effect</c>, <c>Reaction</c>,
/// <c>WhileConstructed</c> and alive reactions, when a registration starts, and
/// the failures of a start and of a run (R12.12, R13.1, R13.2, R16.5). Ports the
/// prototype's <c>reactions</c> file.
/// </summary>
[Collection("Reactive")]
public class ReactionTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();

    // ── The reaction scope and registration timing (R12.1, R12.2) ───────────

    [Fact]
    public void Registered_In_The_Constructor_An_Effect_Starts_At_The_Construct_Not_Before()
    {
        // R12.1, R12.2
        var vm = new HostVM(_hub);
        vm.Effect(() => vm.Log.Add($"effect:{vm.N}"));
        vm.N = 1;
        vm.Log.Should().BeEmpty();
        vm.Construct();
        vm.Log.Should().Equal("effect:1");
    }

    [Fact]
    public void Registered_While_Constructed_It_Starts_At_Once_And_While_Destructed_At_The_Next_Construct()
    {
        // R12.2, R13.3 step 1
        var vm = new HostVM(_hub);
        vm.Construct();
        vm.Effect(() => vm.Log.Add($"now:{vm.N}"));
        vm.Log.Take().Should().Equal("now:0");

        vm.Destruct();
        vm.Effect(() => vm.Log.Add($"later:{vm.N}"));
        vm.Log.Should().BeEmpty();
        vm.Construct();
        vm.Log.Take().Should().Equal("now:0", "later:0");

        vm.Dispose();
        IDisposable[] inert =
        [
            vm.Effect(() => vm.Log.Add("never")),
            vm.Reaction(() => vm.N, (_, _) => vm.Log.Add("never"), new() { Immediate = true }),
            vm.WhileConstructed(() =>
            {
                vm.Log.Add("never");
                return null;
            }),
        ];
        vm.ReactionsForTesting.Should().BeEmpty("nothing was installed");
        foreach (var handle in inert)
        {
            handle.Dispose();
            handle.Dispose();
        }
        vm.Log.Should().BeEmpty();
    }

    [Fact]
    public void Without_Native_Tracking_The_Reactions_Follow_The_Registered_State_And_The_Lifecycle()
    {
        // Proposal §7.1: the switches only decide what the library's own members track.
        ReactiveGraph.NativeTracking = false;
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            vm.Log.Add($"{vm.N}@{vm.Status}");
            return () => vm.Log.Add("cleanup");
        });
        vm.Construct();
        vm.N = 1;
        vm.Destruct();
        vm.N = 2;
        vm.Log.Should().Equal("0@Constructing", "cleanup", "1@Constructed", "cleanup");
    }

    // ── Effect (R12.3) ──────────────────────────────────────────────────────

    [Fact]
    public void An_Effect_Reruns_After_Its_Cleanup_May_Write_And_Cleans_Up_At_Its_Stop()
    {
        // R9.2, R12.3, R13.2
        var vm = new HostVM(_hub);
        var mirror = vm.Signal(0);
        vm.Effect(() =>
        {
            var n = vm.N;
            vm.Log.Add($"run:{n}");
            mirror.Value = n * 10;
            return () => vm.Log.Add($"cleanup:{n}");
        });
        vm.Construct();
        vm.N = 1;
        mirror.Peek().Should().Be(10);
        vm.Destruct();
        vm.N = 2;
        vm.Log.Take().Should().Equal("run:0", "cleanup:0", "run:1", "cleanup:1");
        vm.Construct();
        vm.Log.Should().Equal("run:2");
        mirror.Peek().Should().Be(20);
    }

    [Fact]
    public void Effects_Run_Only_While_Constructed_And_The_First_Run_Sees_Constructing()
    {
        // R12.1, R12.3
        var vm = new HostVM(_hub);
        vm.Effect(() => vm.Log.Add($"run:{vm.N}@{vm.UntrackedStatus}"));
        vm.N = 1;
        vm.Construct();
        vm.N = 2;
        vm.Destruct();
        vm.N = 3;
        vm.Log.Should().Equal("run:1@Constructing", "run:2@Constructed");
    }

    // ── Reaction (R12.4) ────────────────────────────────────────────────────

    [Fact]
    public void A_Reaction_Delivers_The_Value_And_The_Previous_One_And_A_Restart_Takes_A_New_Reference()
    {
        // R12.4: a handler's reads are untracked.
        var vm = new HostVM(_hub);
        var other = new HostVM(_hub, "other");
        vm.Reaction(() => vm.N % 10, (value, previous) => vm.Log.Add($"{previous}->{value}+{other.N}"));
        vm.Construct();
        vm.N = 1;
        vm.N = 11;
        vm.N = 2;
        other.N = 5;
        vm.Destruct();
        vm.N = 3;
        vm.Construct();
        vm.N = 4;
        vm.Log.Should().Equal("0->1+0", "1->2+0", "3->4+5");
    }

    [Fact]
    public void An_Immediate_Reaction_Delivers_At_Each_Start_With_The_Last_Delivered_Value_As_Previous()
    {
        // R12.4
        var vm = new HostVM(_hub);
        vm.Reaction(() => vm.N, (value, previous) => vm.Log.Add($"{previous}->{value}"), new() { Immediate = true });
        vm.Construct();
        vm.N = 5;
        vm.Destruct();
        vm.N = 7;
        vm.Construct();
        vm.Log.Should().Equal("0->0", "0->5", "5->7");
    }

    [Fact]
    public void A_Reaction_Compares_With_Its_Comparer()
    {
        // R6.10, R12.4
        var vm = new HostVM(_hub);
        var tag = vm.Signal("a");
        vm.Reaction(() => tag.Value, (value, previous) => vm.Log.Add($"{previous}->{value}"),
            new() { Comparer = StringComparer.OrdinalIgnoreCase });
        vm.Construct();
        tag.Value = "A";
        vm.Log.Should().BeEmpty("the comparer finds no change");
        tag.Value = "b";
        vm.Log.Should().Equal("a->b");
    }

    [Fact]
    public void A_Select_That_Throws_At_An_Immediate_Start_Is_Reported_And_The_First_Successful_Run_Delivers()
    {
        // R12.4, R16.5: the start stays active with the reads it made.
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        vm.Reaction(() => vm.N == 0 ? throw new InvalidOperationException("select") : vm.N,
            (value, previous) => vm.Log.Add($"{previous}->{value}"), new() { Immediate = true });
        vm.Construct();
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        reports.Messages.Should().Equal("select");
        vm.N = 3;
        vm.N = 4;
        vm.Log.Should().Equal("3->3", "3->4");
    }

    [Fact]
    public void A_Select_That_Throws_At_A_Start_Without_Immediate_Takes_Its_Reference_From_The_First_Successful_Run()
    {
        // R12.4, R16.5
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        vm.Reaction(() => vm.N == 0 ? throw new InvalidOperationException("select") : vm.N,
            (value, previous) => vm.Log.Add($"{previous}->{value}"));
        vm.Construct();
        vm.N = 3;
        vm.N = 4;
        reports.Messages.Should().Equal("select");
        vm.Log.Should().Equal("3->4");
    }

    [Fact]
    public void A_Failure_Of_A_Later_Run_Is_Reported_And_The_Reaction_Keeps_Its_Reads()
    {
        // R16.5: the write that caused the run does not throw. A failing handler
        // has taken the new reference already, so the value is not delivered again.
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            if (vm.N == 1) throw new InvalidOperationException("effect");
            vm.Log.Add($"effect:{vm.N}");
        });
        vm.Reaction(() => vm.N == 2 ? throw new InvalidOperationException("select") : vm.N, (value, previous) =>
        {
            if (value == 1) throw new InvalidOperationException("handler");
            vm.Log.Add($"{previous}->{value}");
        });
        vm.Construct();
        vm.N = 1;
        vm.N = 2;
        vm.N = 1;
        vm.N = 3;
        reports.Messages.Should().Equal("effect", "handler", "select", "effect");
        vm.Log.Should().Equal("effect:0", "effect:2", "effect:3", "1->3");
    }

    // ── Alive reactions (R12.5) ─────────────────────────────────────────────

    [Fact]
    public void An_Alive_Reaction_Runs_From_The_Activation_In_Every_Status_Until_The_Disposal_Starts()
    {
        // R4.1 step 4, R12.5, R13.3 steps 1 and 3
        var vm = new HostVM(_hub);
        vm.WhileConstructing = () => vm.N = 11;
        vm.WhileDestructing = () => vm.N = 12;
        var member = vm.Member(new HostVM(_hub, "member"));
        vm.Reaction(() => vm.N, (value, _) => vm.Log.Add($"{value}@{vm.UntrackedStatus}"),
            new() { Alive = true, Immediate = true });
        vm.N = 1;
        vm.Log.Should().BeEmpty("not active before the activation");
        ReactiveActivation.Activate(vm);
        vm.Log.Should().BeEmpty("an alive reaction has no immediate run");
        vm.N = 2;
        vm.Construct();
        vm.N = 21;
        vm.Destruct();
        vm.N = 3;
        vm.Construct();
        vm.Log.Take().Should().Equal("2@Destructed", "11@Constructing", "21@Constructed",
            "12@Destructing", "3@Destructed", "11@Constructing");

        // The owner still accepts writes while its members are disposed.
        member.Effect(() => () => vm.N = 9);
        vm.Dispose();
        vm.N.Should().Be(9);
        vm.Log.Should().BeEmpty();
    }

    [Fact]
    public void An_Alive_Reaction_Registered_On_An_Activated_ViewModel_Starts_At_Once()
    {
        // R12.5; a destructed view-model stays activated.
        var vm = new HostVM(_hub);
        vm.Construct();
        vm.Destruct();
        vm.Reaction(() => vm.N, (value, previous) => vm.Log.Add($"{previous}->{value}"), new() { Alive = true });
        vm.N = 1;
        vm.Log.Should().Equal("0->1");
    }

    // ── WhileConstructed (R12.6, R12.8) ─────────────────────────────────────

    [Fact]
    public void A_Setup_Runs_Untracked_At_Each_Start_And_Its_Resource_Is_Disposed_At_Each_Stop()
    {
        // R12.6
        var vm = new HostVM(_hub);
        var ticks = new Subject<int>();
        vm.WhileConstructed(() =>
        {
            vm.Log.Add($"setup:{vm.N}");
            return ticks.Subscribe(tick => vm.Log.Add($"tick:{tick}"));
        });
        vm.Construct();
        ticks.OnNext(1);
        vm.N = 1;
        vm.Destruct();
        ticks.HasObservers.Should().BeFalse();
        ticks.OnNext(2);
        vm.Construct();
        ticks.OnNext(3);
        vm.Log.Should().Equal("setup:0", "tick:1", "setup:1", "tick:3");
    }

    [Fact]
    public void Stops_Are_Last_In_First_Out_And_A_Failing_Cleanup_Or_Resource_Does_Not_Stop_The_Rest()
    {
        // R12.7, R12.8
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        vm.Effect(() => () => vm.Log.Add("first"));
        vm.Effect(() => ReactionSupport.Failing("cleanup"));
        vm.WhileConstructed(() => new Teardown(ReactionSupport.Failing("resource")));
        vm.Effect(() => () => vm.Log.Add("last"));
        vm.Construct();
        vm.Destruct();
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.Log.Should().Equal("last", "first");
        reports.Errors.Should().BeEmpty("a failing cleanup is swallowed, as for Own()");
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void The_Reads_Of_A_Setup_And_A_Teardown_Are_No_Dependencies_Of_The_Frame_That_Caused_Them(bool computed)
    {
        // R5.8, R12.6, R12.8: with the switches off no library operation suspends
        // the tracking, or refuses the lifecycle calls inside a computed.
        ReactiveGraph.NativeTracking = false;
        var source = new HostVM(_hub, "source");
        var target = new HostVM(_hub, "target");
        target.WhileConstructed(() =>
        {
            target.Log.Add($"setup:{source.N}");
            return new Teardown(() => target.Log.Add($"teardown:{source.N}"));
        });
        var driver = new HostVM(_hub, "driver");
        void Cycle()
        {
            driver.Log.Add("run");
            target.Construct();
            target.Destruct();
        }
        if (computed)
            _ = new Watch<int>(_hub, () =>
            {
                Cycle();
                return 0;
            });
        else
            driver.Effect(Cycle);
        driver.Construct();
        source.N = 1;
        target.Log.Should().Equal("setup:0", "teardown:0");
        driver.Log.Should().Equal("run");
    }

    // ── Failures of a start (R12.12, R13.1 step 5) ──────────────────────────

    [Fact]
    public void A_Throwing_Setup_Stops_The_Started_Reactions_In_Reverse_And_Rolls_The_Construct_Back()
    {
        // R13.1, LIFE-014
        var statuses = _hub.Log();
        var vm = new HostVM(_hub);
        IDisposable Setup(string name)
        {
            vm.Log.Add($"{name}.start");
            return new Teardown(() => vm.Log.Add($"{name}.stop"));
        }
        vm.WhileConstructed(() => Setup("S1"));
        vm.WhileConstructed(() => Setup("S2"));
        vm.WhileConstructed(() => throw new InvalidOperationException("S3"));
        vm.WhileConstructed(() => Setup("S4"));
        vm.Invoking(host => host.Construct()).Should().Throw<InvalidOperationException>().WithMessage("S3");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
        vm.Log.Should().Equal("S1.start", "S2.start", "S2.stop", "S1.stop");
        statuses.Should().Equal("host:Constructing", "host:Destructed");
    }

    [Fact]
    public void A_First_Run_That_Throws_Fails_The_Construct_And_The_Next_Construct_Starts_The_Effect_Again()
    {
        // R12.12, R13.1
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            if (vm.N == 0) throw new InvalidOperationException("first run");
            vm.Log.Add($"run:{vm.N}");
        });
        vm.Invoking(host => host.Construct()).Should().Throw<InvalidOperationException>().WithMessage("first run");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.N = 1;
        vm.Construct();
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.Log.Should().Equal("run:1");
        reports.Errors.Should().BeEmpty("the caller of Construct() got the failure");
    }

    [Fact]
    public void A_Failing_Subscriber_Of_The_Rollback_Does_Not_Replace_The_Failure_Of_The_Start()
    {
        // R13.1 step 5
        var vm = new HostVM(_hub);
        vm.Effect(ReactionSupport.Failing("first run"));
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.Status) && vm.Status == ConstructionStatus.Destructed)
                throw new InvalidOperationException("subscriber");
        };
        vm.Invoking(host => host.Construct()).Should().Throw<InvalidOperationException>().WithMessage("first run");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
    }

    [Fact]
    public void A_First_Run_That_Throws_While_Constructed_Reaches_The_Registration_Call_And_The_Effect_Stays_Active()
    {
        // R12.12
        var vm = new HostVM(_hub);
        vm.Construct();
        vm.Invoking(host => host.Effect(() =>
        {
            host.Log.Add($"run:{host.N}");
            if (host.N == 0) throw new InvalidOperationException("first run");
        })).Should().Throw<InvalidOperationException>().WithMessage("first run");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.N = 1;
        vm.Log.Should().Equal("run:0", "run:1");
        vm.ReactionsForTesting.Should().ContainSingle();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Failing_Observer_Of_A_Write_Of_The_First_Run_Reaches_The_Caller_Unless_The_Run_Fails_Too(bool runFails)
    {
        // R12.9, R12.12: the writes of the start are delivered after it.
        var vm = new HostVM(_hub);
        vm.Construct();
        vm.PropertyChanged += (_, _) =>
        {
            vm.Log.Add("observer");
            throw new InvalidOperationException("observer");
        };
        vm.Invoking(host => host.Effect(() =>
        {
            host.N = 1;
            host.Log.Add("run");
            if (runFails) throw new InvalidOperationException("run");
        })).Should().Throw<InvalidOperationException>().WithMessage(runFails ? "run" : "observer");
        vm.Log.Should().Equal("run", "observer");
        vm.ReactionsForTesting.Should().ContainSingle();
    }

    // ── A destruct that rolls back (R13.2) ──────────────────────────────────

    [Fact]
    public void A_Throwing_OnDestruct_Rolls_Back_And_Restarts_The_Effect_Once()
    {
        // R13.2: the write in the hook runs no effect.
        var vm = new HostVM(_hub);
        vm.WhileDestructing = () =>
        {
            vm.N = 42;
            throw new InvalidOperationException("destruct");
        };
        vm.Effect(() => vm.Log.Add($"effect:{vm.N}@{vm.UntrackedStatus}"));
        vm.Construct();
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("destruct");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.Log.Take().Should().Equal("effect:0@Constructing", "effect:42@Constructed");
        vm.N = 43;
        vm.Log.Should().Equal("effect:43@Constructed");
    }

    [Fact]
    public void A_Member_That_Fails_To_Destruct_Restarts_The_Owners_Reactions()
    {
        // R11.3, R13.2
        var vm = new HostVM(_hub);
        vm.Member(new HostVM(_hub, "member") { WhileDestructing = ReactionSupport.Failing("member") });
        var raw = new Subject<int>();
        vm.WhileConstructed(() => raw.Subscribe(value => vm.Log.Add($"raw:{value}")));
        vm.Construct();
        raw.OnNext(1);
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("member");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        raw.OnNext(2);
        vm.Log.Should().Equal("raw:1", "raw:2");
    }

    [Fact]
    public void A_Failure_Of_A_Restart_Is_Reported_And_Does_Not_Change_The_Outcome()
    {
        // R13.2, R16.5
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub) { WhileDestructing = ReactionSupport.Failing("destruct") };
        var starts = 0;
        vm.WhileConstructed(() => ++starts == 2 ? throw new InvalidOperationException("restart") : null);
        vm.Effect(() => vm.Log.Add("effect"));
        vm.Construct();
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("destruct");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        reports.Messages.Should().Equal("restart");
        vm.Log.Should().Equal("effect", "effect");
    }

    // ── The drain (R9.2) ────────────────────────────────────────────────────

    [Fact]
    public void A_Queued_Run_Of_A_Reaction_That_An_Earlier_Run_Removed_Is_Dropped()
    {
        // R9.2, R12.10: one write queues both runs.
        var vm = new HostVM(_hub);
        IDisposable? second = null;
        vm.Effect(() =>
        {
            if (vm.N > 0) second!.Dispose();
        });
        second = vm.Effect(() => vm.Log.Add($"second:{vm.N}"));
        vm.Construct();
        vm.N = 1;
        vm.Log.Should().Equal("second:0");
        vm.ReactionsForTesting.Should().ContainSingle();
    }

    [Fact]
    public void A_Start_That_Overflows_The_Drain_Fails_The_Construct_And_Stops_The_Effect()
    {
        // R9.6, R12.9, R13.1 step 5
        ReactiveGraph.DevelopmentDiagnostics = true;
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            vm.N++;
            return () => vm.Log.Add("cleanup");
        });
        vm.Invoking(host => host.Construct()).Should().Throw<ReactiveOverflowException>()
            .WithMessage("*HostVM(host):effect#*");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.ReactionsForTesting.Single().IsStarted.Should().BeFalse();
        vm.ObserversOf(nameof(vm.N)).Should().Be(0);
    }
}
