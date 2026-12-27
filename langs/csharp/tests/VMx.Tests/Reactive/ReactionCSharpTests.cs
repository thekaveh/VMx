using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// The C# parts of the reactions: the refusal of an async lambda (R12.3), a
/// background or deferred construct, whose starts run on the foreground (R13.1
/// step 5), and the helpers of the forwarding decorators (R3.8).
/// </summary>
[Collection("Reactive")]
public class ReactionCSharpTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    private void LogStatuses() => _hub.Messages.Subscribe(message =>
    {
        if (message is IConstructionStatusChangedMessage status) _log.Add($"{status.SenderName}:{status.Status}");
    });

    // ── Async lambdas (R12.3) ───────────────────────────────────────────────

    [Fact]
    public void An_Async_Lambda_Is_Refused_And_Nothing_Is_Registered()
    {
        var vm = new HostVM(_hub);
        vm.Invoking(host => host.Effect(async () => await Task.Yield())).Should().Throw<ArgumentException>()
            .WithParameterName("run").WithMessage("*AsyncCommand()*");
        vm.Invoking(host => host.Reaction(() => host.N, async (_, _) => await Task.Yield())).Should()
            .Throw<ArgumentException>().WithParameterName("handler");
        vm.ReactionsForTesting.Should().BeEmpty();
    }

    [Fact]
    public void A_Null_Function_Is_A_Bad_Argument()
    {
        var vm = new HostVM(_hub);
        vm.Invoking(host => host.Effect((Action)null!)).Should().Throw<ArgumentNullException>().WithParameterName("run");
        vm.Invoking(host => host.Effect((Func<Action?>)null!)).Should().Throw<ArgumentNullException>().WithParameterName("run");
        vm.Invoking(host => host.Reaction<int>(null!, (_, _) => { })).Should().Throw<ArgumentNullException>().WithParameterName("select");
        vm.Invoking(host => host.Reaction(() => 0, null!)).Should().Throw<ArgumentNullException>().WithParameterName("handler");
        vm.Invoking(host => host.WhileConstructed(null!)).Should().Throw<ArgumentNullException>().WithParameterName("setup");
    }

    // ── Background and deferred constructs (R13.1 step 5) ───────────────────

    [Fact]
    public async Task With_A_Background_Dispatcher_The_Effects_Start_On_The_Foreground_Before_Constructed()
    {
        // R12.1, R13.1 step 5, R13.2 step 3
        var dispatcher = new TestDispatcher();
        LogStatuses();
        var vm = new HostVM(_hub, "host", dispatcher, background: true) { WhileConstructing = () => _log.Add("hook") };
        vm.Effect(() =>
        {
            _log.Add($"start@{vm.UntrackedStatus}");
            return () => _log.Add($"stop@{vm.UntrackedStatus}");
        });
        var construct = vm.ConstructAsync();
        dispatcher.BackgroundScheduler.AdvanceBy(1);
        _log.Take().Should().Equal("host:Constructing", "hook");
        dispatcher.ForegroundScheduler.AdvanceBy(1);
        await construct.WaitAsync(Liveness.HangGuard);
        _log.Take().Should().Equal("start@Constructing", "host:Constructed");

        // The stop runs on the calling thread, before the background hook.
        var destruct = vm.DestructAsync();
        _log.Take().Should().Equal("host:Destructing", "stop@Destructing");
        dispatcher.AdvanceAll();
        dispatcher.ForegroundScheduler.AdvanceBy(1);
        await destruct.WaitAsync(Liveness.HangGuard);
        _log.Should().Equal("host:Destructed");
    }

    [Fact]
    public async Task A_Failing_Start_On_The_Foreground_Leaves_Destructed_And_Faults_ConstructAsync()
    {
        // R13.1 step 5, ADR-0109: also when a subscriber of the rollback fails.
        var dispatcher = new TestDispatcher();
        var vm = new HostVM(_hub, "host", dispatcher, background: true);
        vm.Effect(ReactionSupport.Failing("start"));
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.Status) && vm.Status == ConstructionStatus.Destructed)
                throw new InvalidOperationException("subscriber");
        };
        var construct = vm.ConstructAsync();
        dispatcher.BackgroundScheduler.AdvanceBy(1);
        dispatcher.ForegroundScheduler.Invoking(scheduler => scheduler.AdvanceBy(1)).Should()
            .Throw<InvalidOperationException>().WithMessage("start");
        await construct.Awaiting(task => task.WaitAsync(Liveness.HangGuard)).Should()
            .ThrowAsync<InvalidOperationException>().WithMessage("start");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task A_Construct_That_Waits_For_A_Background_Member_Starts_The_Effects_After_It(bool fails)
    {
        // R13.1 steps 4 and 5; a deferred construct has no caller, so a failure faults the waiters only.
        var dispatcher = new QueueDispatcher();
        var vm = new HostVM(_hub, "host", dispatcher);
        vm.Member(new HostVM(_hub, "member", dispatcher, background: true));
        LogStatuses();
        vm.Effect(() =>
        {
            _log.Add("start");
            if (fails) throw new InvalidOperationException("start");
        });
        var construct = vm.ConstructAsync();
        _log.Take().Should().Equal("host:Constructing", "member:Constructing");
        dispatcher.RunAll();
        if (fails)
            await construct.Awaiting(task => task.WaitAsync(Liveness.HangGuard)).Should()
                .ThrowAsync<InvalidOperationException>().WithMessage("start");
        else
            await construct.WaitAsync(Liveness.HangGuard);
        _log.Should().Equal("member:Constructed", "start", fails ? "host:Destructed" : "host:Constructed");
    }

    // ── Forwarding decorators (R3.8) ────────────────────────────────────────

    /// <summary>A decorator with a computed over the wrapped model and another view-model, and an effect that logs it.</summary>
    private sealed class DoublingVM : ForwardingComponentVM<int>
    {
        private readonly Computed<int> _doubled;

        internal DoublingVM(IComponentVM<int> wrapped, HostVM factor, List<string> log) : base(wrapped)
        {
            _doubled = Computed(nameof(Doubled), () => Model * factor.N);
            Effect(() => log.Add($"doubled:{Doubled}"));
        }

        internal int Doubled => _doubled.Value;
    }

    /// <summary>A decorator of a composite that registers one reaction of each kind.</summary>
    private sealed class CountingVM : ForwardingCompositeVM<ComponentVM>
    {
        internal CountingVM(ICompositeVM<ComponentVM> wrapped, List<string> log) : base(wrapped)
        {
            Effect(() => log.Add($"effect:{Count}"));
            Effect(() => () => log.Add("cleanup"));
            Reaction(() => Count, (value, previous) => log.Add($"{previous}->{value}"));
            WhileConstructed(() => new Teardown(() => log.Add("teardown")));
        }
    }

    [Fact]
    public void The_Reactions_Of_A_Decorator_Follow_The_ViewModel_It_Wraps()
    {
        // R3.8, R12.1, R17.1
        var wrapped = ComponentVM<int>.Builder().Name("wrapped").Model(1).Services(_hub, new TestDispatcher()).Build();
        var factor = new HostVM(_hub, "factor") { N = 2 };
        var decorator = new DoublingVM(wrapped, factor, _log);
        decorator.Construct();
        wrapped.Model = 5;
        _log.Take().Should().Equal("doubled:2", "doubled:10");

        decorator.WhileConstructed(() =>
        {
            _log.Add("setup");
            return new Teardown(() => _log.Add("teardown"));
        });
        decorator.Reaction(() => decorator.Doubled, (value, previous) => _log.Add($"{previous}->{value}"));
        wrapped.Model = 6;
        _log.Take().Should().Equal("setup", "doubled:12", "10->12");
        wrapped.Destruct();
        wrapped.Model = 7;
        _log.Take().Should().Equal("teardown");

        decorator.Dispose();
        ((ComponentVMBase)wrapped).ReactionsForTesting.Should().BeEmpty();
        factor.ObserversOf(nameof(factor.N)).Should().Be(0, "the graph release takes the nodes of the decorator too");
        decorator.Doubled.Should().Be(14);
    }

    [Fact]
    public void The_Reactions_Of_A_Composite_Decorator_Follow_The_Composite_It_Wraps()
    {
        // R3.8
        var list = List(_hub);
        var decorator = new CountingVM(list, _log);
        decorator.Construct();
        _log.Take().Should().Equal("effect:0");
        list.Add(Row(_hub, "row"));
        _log.Take().Should().Equal("effect:1", "0->1");
        decorator.Dispose();
        _log.Should().Equal("teardown", "cleanup");
    }
}
