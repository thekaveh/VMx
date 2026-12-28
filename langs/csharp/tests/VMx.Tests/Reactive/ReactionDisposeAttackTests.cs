using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// A disposal during a propagation, a change scope, a member walk or a destruct,
/// what a disposed view-model still answers (R5.6), and what keeps it alive
/// (R17.1, R17.2, R17.4). Ports the prototype's <c>attack-r1-dispose</c> and
/// <c>attack-r2-dispose</c> files.
/// </summary>
[Collection("Reactive")]
public class ReactionDisposeAttackTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    private static void Collect()
    {
        for (var round = 0; round < 3; round++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
            GC.Collect();
        }
    }

    // ── What keeps a disposed view-model alive ──────────────────────────────

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_Effect_That_Read_A_Disposed_ViewModel_Keeps_No_Reference_To_It(bool insideTheRun)
    {
        // R5.7, R17.1, R17.2: disposed inside the run that read it, or after it.
        var owner = new HostVM(_hub, "longLived");
        owner.Construct();
        var child = ReadAndDispose();
        for (var n = 1; n <= 3; n++) owner.N = n;
        Collect();
        child.IsAlive.Should().BeFalse();
        owner.ReactionsForTesting.Should().ContainSingle().Which.Sources.Should().NotContain(node => node.Released);

        [MethodImpl(MethodImplOptions.NoInlining)]
        WeakReference ReadAndDispose()
        {
            var target = new HostVM(_hub, "child");
            var holder = new HostVM?[] { target };
            owner.Effect(() =>
            {
                if (holder[0] is not { } read || read.N == 0) return;
                if (insideTheRun) read.Dispose();
                holder[0] = null;
            });
            target.N = 1;
            if (!insideTheRun) target.Dispose();
            return new WeakReference(target);
        }
    }

    [Fact]
    public void A_Member_Disposed_Early_Is_Not_Kept_By_Its_Long_Lived_Owner()
    {
        // R11.5, R17.5
        var shell = new HostVM(_hub, "shell");
        shell.Construct();
        var page = Open();
        Collect();
        page.IsAlive.Should().BeFalse();

        [MethodImpl(MethodImplOptions.NoInlining)]
        WeakReference Open()
        {
            var member = shell.Member(new HostVM(_hub, "page"));
            member.Dispose();
            return new WeakReference(member);
        }
    }

    [Fact]
    public void A_Disposed_ViewModel_That_Read_Long_Lived_Objects_Is_Collected()
    {
        // R10.7, R15.1, R15.3, R17.2: a native property, a followed announcement and a tracked command.
        var common = new ExpandableState();
        var other = new ExpandableState();
        var settings = new GateVM(_hub, "settings");
        var save = settings.Command(() => { }, () => settings.Open);
        var item = Read();
        for (var round = 0; round < 3; round++)
        {
            common.ToggleExpansion();
            other.ToggleExpansion();
            settings.Open = !settings.Open;
            _ = save.Allowed();
        }
        Collect();
        item.IsAlive.Should().BeFalse();

        [MethodImpl(MethodImplOptions.NoInlining)]
        WeakReference Read()
        {
            var vm = new HostVM(_hub, "item");
            var summary = vm.Computed("Summary", () =>
                $"{common.IsExpanded}/{ReactiveGraph.Read(other, "IsExpanded", () => other.IsExpanded)}/{save.Allowed()}/{vm.N}");
            vm.Effect(() => _ = summary.Value);
            vm.Construct();
            summary.Value.Should().Be("False/False/True/0");
            vm.Dispose();
            return new WeakReference(vm);
        }
    }

    // ── A disposal during a propagation (attack-r1) ─────────────────────────

    [Fact]
    public void A_Write_To_The_Owner_While_Its_Members_Are_Disposed_Is_Accepted()
    {
        // R13.3 step 3
        var owner = new HostVM(_hub, "owner");
        var member = owner.Member(new HostVM(_hub, "member"));
        member.WhileDisposing = () =>
        {
            owner.N = 5;
            _log.Add($"{owner.Status}:{owner.N}");
        };
        owner.Construct();
        owner.Dispose();
        _log.Should().Equal("Constructed:5");
    }

    [Fact]
    public void A_Dispose_Inside_A_Change_Scope_Announces_Nothing_And_Later_Writes_Are_Ignored()
    {
        // R7, R17.4
        var vm = new PairVM(_hub);
        ReactiveActivation.Activate(vm);
        var names = _hub.HubNames();
        vm.Change(() =>
        {
            vm.A = 2;
            vm.Dispose();
            vm.B = "y";
        });
        names.Should().BeEmpty();
        vm.A.Should().Be(2);
        vm.B.Should().Be("x");
        vm.Label.Should().Be("x1", "the last value that was evaluated");
    }

    [Fact]
    public void A_Computed_That_Reads_A_Disposed_Member_Sees_Its_Last_Values()
    {
        // R5.6, R17.1
        var owner = new HostVM(_hub, "owner");
        var child = owner.Member(new PairVM(_hub, "child"));
        var labels = new List<string>();
        var label = new Watch<string>(_hub, () => $"{(child.IsConstructed ? "" : "gone:")}{child.Label}/{owner.N}");
        owner.Construct();
        labels.AddRange(label.Announced);
        child.A = 2;
        child.Dispose();
        child.A = 3;
        owner.N = 1;
        label.Announced.Should().Equal("x1/0", "x2/0", "gone:x2/0", "gone:x2/1");
        label.Value.Should().Be("gone:x2/1");
    }

    [Fact]
    public void A_Source_Disposed_By_An_Observer_During_A_Drain_Leaves_Its_Dependents_Consistent()
    {
        // R9.2, R17.1
        var settings = new HostVM(_hub, "settings");
        var a = new Watch<int>(_hub, () => settings.N, "a");
        var b = new Watch<int>(_hub, () => settings.N, "b");
        _hub.OnHub(a, "Value", settings.Dispose);
        foreach (var watch in new[] { a, b })
            _hub.OnHub(watch, "Value", () => _log.Add($"{watch.Name}={a.Value}/{b.Value}"));
        settings.N = 1;
        settings.N = 2;
        _log.Should().Equal("a=1/1", "b=1/1");
    }

    [Fact]
    public void An_Owner_Disposed_By_A_Members_OnConstruct_During_The_Walk_Ends_Disposed()
    {
        // R13.1 step 4, R13.3: no effect starts and the next member does not
        // construct. The first member finishes its disposal when its own hook
        // returns (LIFE-015).
        var owner = new HostVM(_hub, "owner") { WhileDisposing = () => _log.Add("owner:dispose") };
        owner.Effect(() => _log.Add("effect"));
        var first = owner.Member(new HostVM(_hub, "first")
        {
            WhileConstructing = owner.Dispose,
            WhileDisposing = () => _log.Add("first:dispose"),
        });
        var second = owner.Member(new HostVM(_hub, "second")
        {
            WhileConstructing = () => _log.Add("second:construct"),
            WhileDisposing = () => _log.Add("second:dispose"),
        });
        _ = NativeSupport.ThrownBy(owner.Construct);
        new[] { owner, first, second }.Should().OnlyContain(vm => vm.Status == ConstructionStatus.Disposed);
        _log.Should().BeEquivalentTo("second:dispose", "owner:dispose", "first:dispose");
        owner.HasInFlightLifecycleForTesting.Should().BeFalse();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void An_Effect_That_Disposes_Its_ViewModel_In_Its_First_Run_Ends_The_Construct_Disposed(bool container)
    {
        // R13.1 step 5, R13.3: the later reactions do not start, and nothing commits Constructed.
        ComponentVMBase vm = container ? NativeSupport.List(_hub, "vm", autoConstructOnAdd: true) : new HostVM(_hub, "vm");
        var statuses = _hub.Log();
        vm.Effect(() =>
        {
            vm.Dispose();
            return () => _log.Add("cleanup");
        });
        vm.Effect(() => _log.Add("second"));
        vm.Construct();
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
        _log.Should().Equal("cleanup");
        statuses.Of("vm").Should().Equal("vm:Constructing", "vm:Disposed");
    }

    // ── Reads of a disposed view-model (attack-r2) ──────────────────────────

    [Fact]
    public void A_Memo_And_A_Computed_That_Were_Never_Read_Before_The_Disposal_Call_Their_Functions()
    {
        // R5.6, R17.1
        var vm = new HostVM(_hub);
        vm.N = 21;
        var memo = vm.Memo<int>(_ => vm.N * 2);
        var computed = vm.Computed("Doubled", () => vm.N * 2);
        vm.Dispose();
        memo.Value.Should().Be(42);
        computed.Value.Should().Be(42);
    }

    [Fact]
    public void An_Invalidation_After_The_Disposal_Does_Nothing()
    {
        // R3.10, R5.6
        var vm = new HostVM(_hub);
        var calls = 0;
        var memo = vm.Memo<int>(_ => ++calls);
        var computed = vm.Computed("Calls", () => ++calls);
        _ = memo.Value;
        ReactiveActivation.Activate(vm);
        vm.Dispose();
        vm.Invoking(host => host.Invalidate("Calls")).Should().NotThrow();
        memo.Invalidate();
        memo.Value.Should().Be(1);
        computed.Value.Should().Be(2);
    }

    // ── A disposal during a drain or a destruct (attack-r2) ─────────────────

    [Fact]
    public void A_ViewModel_Disposed_During_A_Producer_Flush_Announces_Its_Accepted_Writes()
    {
        // R9.5, R9.8, R12.3: the direct send after the disposal is dropped.
        using var reports = new StreamFedReports();
        var vm = new MixedVM(_hub, "mixed");
        var a = vm.ObservableState("A", 0);
        var b = vm.ObservableState("B", 0);
        vm.Effect(() =>
        {
            var n = vm.N;
            if (n == 0) return;
            a.Value = n;
            b.Value = n;
            vm.Ping();
        });
        vm.Construct();
        _hub.OnHub(vm, "A", vm.Dispose);
        var names = _hub.HubNames();
        vm.N = 1;
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        names.Should().Equal("mixed.N", "mixed.A", "mixed.B");
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void A_Write_Accepted_Before_The_Disposal_During_A_Drain_Is_Still_Announced()
    {
        // R9.5
        var dialog = new HostVM(_hub, "dialog");
        var trigger = new HostVM(_hub, "trigger");
        _hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            dialog.N = 1;
            dialog.Dispose();
        });
        var names = _hub.HubNames();
        trigger.N = 1;
        dialog.N.Should().Be(1);
        names.Should().Equal("trigger.N", "dialog.N");
    }

    [Fact]
    public void A_Cleanup_That_Disposes_Its_ViewModel_During_A_Destruct_Ends_Disposed()
    {
        // R13.2 step 3, R13.3: the destruct hook does not run.
        using var reports = new StreamFedReports();
        var vm = new HostVM(_hub)
        {
            WhileDestructing = () => _log.Add("destruct"),
            WhileDisposing = () => _log.Add("dispose"),
        };
        vm.Effect(() =>
        {
            _log.Add($"run:{vm.N}");
            return () =>
            {
                _log.Add("cleanup");
                vm.Dispose();
            };
        });
        vm.WhileConstructed(() => new Teardown(() => _log.Add("teardown")));
        vm.Construct();
        vm.Destruct();
        vm.N = 1;
        vm.Status.Should().Be(ConstructionStatus.Disposed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
        _log.Should().Equal("run:0", "teardown", "cleanup", "dispose");
        reports.Errors.Should().BeEmpty();
    }
}
