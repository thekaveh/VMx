using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The windows of the construct, destruct and dispose sequences in which a
/// reaction starts, waits or stops (R12.2, R13.1 to R13.3), also in a container,
/// where the starts come before the commit step (ADR-0484). Ports the lifecycle
/// windows of the prototype's <c>fix-r1</c> file.
/// </summary>
[Collection("Reactive")]
public class LifecycleWindowTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();

    /// <summary>Runs <paramref name="action"/> while <paramref name="vm"/> publishes <paramref name="status"/> on the hub.</summary>
    private void OnStatus(IComponentVM vm, ConstructionStatus status, Action action) => _hub.Messages.Subscribe(message =>
    {
        if (message is IConstructionStatusChangedMessage changed && changed.SenderName == vm.Name && changed.Status == status)
            action();
    });

    // ── The windows of fix-r1 ───────────────────────────────────────────────

    [Fact]
    public void A_Reaction_Registered_In_OnConstruct_Starts_Before_Constructed_Is_Published()
    {
        // R12.2, R13.1 step 5
        var vm = new HostVM(_hub);
        vm.WhileConstructing = () => vm.Effect(() => vm.Log.Add(vm.UntrackedStatus));
        vm.Construct();
        vm.Log.Should().Equal("Constructing");
    }

    [Fact]
    public void A_Reaction_Registered_During_A_Destruct_That_Fails_Starts_When_The_Rollback_Is_Published()
    {
        // R12.2, R13.2
        var vm = new HostVM(_hub);
        vm.WhileDestructing = () =>
        {
            vm.Effect(() => vm.Log.Add(vm.UntrackedStatus));
            throw new InvalidOperationException("destruct");
        };
        vm.Construct();
        OnStatus(vm, ConstructionStatus.Constructed, () => vm.Log.Add("published"));
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>();
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.Log.Should().Equal("published", "Constructed");
    }

    [Fact]
    public void An_Effect_Whose_First_Run_Writes_What_It_Read_And_Then_Throws_Fails_The_Construct_And_Runs_Once()
    {
        // R9.2, R13.1 step 5
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            var n = vm.N;
            vm.Log.Add($"run:{n}");
            if (n > 0) return;
            vm.N = 1;
            throw new InvalidOperationException("first run");
        });
        vm.Invoking(host => host.Construct()).Should().Throw<InvalidOperationException>().WithMessage("first run");
        vm.Log.Should().Equal("run:0");
        vm.N.Should().Be(1, "the write before the throw stays");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
    }

    [Fact]
    public void An_Owner_Hook_That_Fails_After_The_Members_Destructed_Runs_The_Paused_Effect_Once()
    {
        // R13.2; a member that reached Destructed is not undone (spec/02 §6.1).
        var owner = new HostVM(_hub) { WhileDestructing = ReactionSupport.Failing("destruct") };
        var part = owner.Member(new HostVM(_hub, "part"));
        owner.Effect(() => owner.Log.Add(part.IsConstructed.ToString()));
        owner.Construct();
        owner.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>();
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        part.Status.Should().Be(ConstructionStatus.Destructed);
        owner.Log.Should().Equal("True", "False");
    }

    [Fact]
    public void A_Reconstruct_That_Another_ViewModels_Effect_Issues_Adds_No_Dependency_To_It()
    {
        // R5.7, R13.1, R13.2
        var target = new HostVM(_hub, "target");
        target.WhileConstructed(() =>
        {
            target.Log.Add("setup");
            return null;
        });
        var driver = new HostVM(_hub, "driver");
        driver.Effect(() =>
        {
            driver.Log.Add($"run:{driver.N}");
            if (driver.N > 0) target.Reconstruct();
        });
        target.Construct();
        driver.Construct();
        driver.N = 1;
        target.Destruct();
        target.Construct();
        target.Log.Should().Equal("setup", "setup", "setup");
        driver.Log.Should().Equal("run:0", "run:1");
    }

    [Fact]
    public void The_Owner_Still_Announces_While_Its_Members_Are_Disposed_And_Nothing_After_Disposed()
    {
        // R9.5, R13.3 steps 3 to 6
        var owner = new PairVM(_hub, "owner");
        var member = owner.Member(new HostVM(_hub, "member"));
        member.WhileDisposing = () => owner.A = 5;
        owner.OwnForAlias(new Teardown(() => owner.A = 6));
        owner.Construct();
        var names = _hub.HubNames();
        owner.Dispose();
        names.Should().Equal("owner.A", "owner.Label");
        owner.A.Should().Be(5);
        owner.Label.Should().Be("x5");
    }

    // ── The destruct pause (R13.2 steps 2 and 3) ────────────────────────────

    [Fact]
    public void A_Destructing_Subscriber_That_Writes_The_Input_Of_An_Effect_Runs_No_Effect_Before_Destructed()
    {
        // R13.2 step 2
        var vm = new HostVM(_hub);
        vm.Effect(() => vm.Log.Add($"run:{vm.N}"));
        OnStatus(vm, ConstructionStatus.Destructing, () =>
        {
            vm.Log.Add("destructing");
            vm.N = 1;
        });
        OnStatus(vm, ConstructionStatus.Destructed, () => vm.Log.Add("destructed"));
        vm.Construct();
        vm.Destruct();
        vm.Log.Should().Equal("run:0", "destructing", "destructed");
    }

    [Fact]
    public void A_Failed_Publication_Of_Destructing_Resumes_The_Paused_Reactions()
    {
        // R13.2: the reactions were paused, not stopped, so no setup runs again.
        var vm = new HostVM(_hub);
        vm.Effect(() => vm.Log.Add($"run:{vm.N}"));
        vm.WhileConstructed(() =>
        {
            vm.Log.Add("setup");
            return null;
        });
        vm.Construct();
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != nameof(vm.Status) || vm.Status != ConstructionStatus.Destructing) return;
            vm.N = 1;
            throw new InvalidOperationException("subscriber");
        };
        vm.Invoking(host => host.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("subscriber");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.Log.Should().Equal("run:0", "setup", "run:1");
        vm.N = 2;
        vm.Log.Should().EndWith("run:2");
    }

    [Fact]
    public void A_Run_That_Destructs_Its_Own_ViewModel_Keeps_No_Reads()
    {
        // R12.4, R13.2 step 3: the reaction stops during its own run.
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            if (vm.N > 0) vm.Destruct();
            return () => vm.Log.Add($"cleanup:{vm.UntrackedStatus}");
        });
        vm.Construct();
        vm.N = 1;
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.ObserversOf(nameof(vm.N)).Should().Be(0);
        vm.ReactionsForTesting.Should().ContainSingle().Which.Sources.Should().BeEmpty();
        vm.Log.Should().Equal("cleanup:Constructed", "cleanup:Destructed");
    }

    // ── The construct window (R13.1 step 5) ─────────────────────────────────

    [Fact]
    public void A_First_Reaction_Registered_During_The_Constructed_Publication_Starts_At_Once()
    {
        // R12.2: the scope is open from step 5 on.
        var vm = new HostVM(_hub);
        OnStatus(vm, ConstructionStatus.Constructed, () => vm.Effect(() => vm.Log.Add($"first@{vm.UntrackedStatus}")));
        vm.Construct();
        vm.Effect(() => vm.Log.Add("second"));
        vm.Log.Should().Equal("first@Constructed", "second");
    }

    [Fact]
    public void A_Reaction_Registered_After_The_Starts_And_Before_Constructed_Starts_At_Once()
    {
        // R12.2, R12.10, R13.1 steps 5 and 6: the construct runs inside a drain,
        // a member writes the owner's state, and the flush after the starts
        // delivers that write to the observer that registers the reaction.
        var owner = new HostVM(_hub, "owner");
        var writer = owner.Member(new HostVM(_hub, "writer"));
        writer.WhileConstructing = () => owner.N = 1;
        var trigger = new HostVM(_hub, "trigger");
        _hub.OnHub(trigger, nameof(trigger.N), owner.Construct);
        // The local event: the hub delivers a nested send after the outer one.
        owner.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(owner.N)) owner.Effect(() => owner.Log.Add(owner.UntrackedStatus));
        };
        trigger.N = 1;
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        owner.Log.Should().Equal("Constructing");
        owner.Destruct();
        owner.ReactionsForTesting.Should().BeEmpty("it belonged to the construct");
    }

    [Fact]
    public void A_Reconstruct_Stops_Removes_And_Restarts_The_Reactions_In_Order()
    {
        // R12.7, R12.10, R13.1, R13.2
        var log = new List<string>();
        Action Logged(string name) => () => log.Add(name);
        var owner = new HostVM(_hub, "owner");
        Func<Action?> Reaction(string name) => () =>
        {
            log.Add($"{name}:start");
            return Logged($"{name}:stop");
        };
        owner.Effect(Reaction("instance"));
        var registrations = 0;
        owner.WhileConstructing = () =>
        {
            log.Add("owner:construct");
            owner.Effect(Reaction($"scoped{++registrations}"));
        };
        owner.WhileDestructing = Logged("owner:destruct");
        owner.Member(new HostVM(_hub, "member")
        {
            WhileConstructing = Logged("member:construct"),
            WhileDestructing = Logged("member:destruct"),
        });
        foreach (var status in Enum.GetValues<ConstructionStatus>()) OnStatus(owner, status, Logged($"owner:{status}"));

        owner.Construct();
        log.Take().Should().Equal("owner:Constructing", "owner:construct", "member:construct",
            "instance:start", "scoped1:start", "owner:Constructed");
        owner.Reconstruct();
        log.Take().Should().Equal("owner:Destructing", "scoped1:stop", "instance:stop", "member:destruct",
            "owner:destruct", "owner:Destructed", "owner:Constructing", "owner:construct", "member:construct",
            "instance:start", "scoped2:start", "owner:Constructed");
        owner.ReactionsForTesting.Should().HaveCount(2, "the reaction of the first construct was removed");
    }

    [Fact]
    public void A_Reconstruct_Whose_Destruct_Hook_Fails_Restarts_The_Reactions()
    {
        // R13.2
        var vm = new HostVM(_hub) { WhileDestructing = ReactionSupport.Failing("destruct") };
        vm.Effect(() => vm.Log.Add($"run:{vm.N}"));
        vm.Construct();
        vm.Invoking(host => host.Reconstruct()).Should().Throw<InvalidOperationException>().WithMessage("destruct");
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        vm.N = 1;
        vm.Log.Should().Equal("run:0", "run:0", "run:1");
    }

    [Fact]
    public void A_Reconstruct_Whose_Effect_Fails_To_Start_Ends_Destructed()
    {
        // R13.1 step 5
        var vm = new HostVM(_hub);
        vm.Effect(() =>
        {
            if (vm.N > 0) throw new InvalidOperationException("start");
        });
        vm.WhileDestructing = () => vm.N = 1;
        vm.Construct();
        vm.Invoking(host => host.Reconstruct()).Should().Throw<InvalidOperationException>().WithMessage("start");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
        vm.HasInFlightLifecycleForTesting.Should().BeFalse();
    }

    // ── Containers (R13.1 step 5, ADR-0484) ─────────────────────────────────

    private CompositeVM<ComponentVMBase> Shelf(IDispatcher? dispatcher = null)
        => CompositeVM<ComponentVMBase>.Builder().Name("list").Services(_hub, dispatcher ?? new TestDispatcher())
            .Children(() => []).AutoConstructOnAdd(true).Build();

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Container_Starts_Its_Reactions_After_Its_Children_And_Before_Its_Commit_Step(bool group)
    {
        // R12.1, R15.2: the first run sees Constructing.
        ComponentVMBase list = group
            ? VMx.Groups.GroupVM<ComponentVMBase>.Builder().Name("list").Services(_hub, new TestDispatcher())
                .Children(() => []).AutoConstructOnAdd(true).Build()
            : Shelf();
        var log = new List<string>();
        var child = new HostVM(_hub, "child") { WhileConstructing = () => log.Add("child") };
        ((ICollection<ComponentVMBase>)list).Add(child);
        list.Effect(() => log.Add($"effect:{list.IsConstructed}@{ReactiveGraph.Untracked(() => list.Status)}"));
        OnStatus(list, ConstructionStatus.Constructed, () => log.Add("constructed"));
        list.Construct();
        log.Should().Equal("child", "effect:False@Constructing", "constructed", "effect:True@Constructed");
    }

    [Fact]
    public void A_Failing_Start_Of_A_Container_Rolls_Its_Construct_Back_Before_The_Commit_Step()
    {
        // R13.1 step 5
        var list = Shelf();
        var seen = new List<string>();
        list.PropertyChanged += (_, _) => seen.Add($"{list.Status}");
        list.WhileConstructed(() => new Teardown(() => seen.Add("teardown")));
        list.Effect(ReactionSupport.Failing("start"));
        list.Invoking(shelf => shelf.Construct()).Should().Throw<InvalidOperationException>().WithMessage("start");
        list.Status.Should().Be(ConstructionStatus.Destructed);
        seen.Should().NotContain("Constructed").And.Contain("teardown");
    }

    [Fact]
    public async Task A_Container_Construct_That_Rolls_Back_After_Its_Reactions_Started_Stops_Them()
    {
        // R12.7, R13.1 step 5: the first run adds a background child, which the
        // commit step joins and which fails.
        var dispatcher = new QueueDispatcher(collectErrors: true);
        var list = Shelf(dispatcher);
        var log = new List<string>();
        var late = new HostVM(_hub, "late", dispatcher, background: true)
        {
            WhileConstructing = ReactionSupport.Failing("late"),
        };
        var added = false;
        list.Effect(() =>
        {
            if (!added) list.Add(late);
            added = true;
            log.Add("effect:start");
            return () => log.Add("effect:stop");
        });
        list.WhileConstructed(() => new Teardown(() => log.Add("setup:stop")));
        OnStatus(list, ConstructionStatus.Destructed, () => log.Add("destructed"));
        var construct = list.ConstructAsync();
        log.Take().Should().Equal("effect:start");
        list.Status.Should().Be(ConstructionStatus.Constructing, "the commit step waits for the child");
        dispatcher.RunAll();
        await construct.Awaiting(task => task.WaitAsync(Liveness.HangGuard))
            .Should().ThrowAsync<InvalidOperationException>().WithMessage("late");
        list.Status.Should().Be(ConstructionStatus.Destructed);
        log.Should().Equal("setup:stop", "effect:stop", "destructed");
    }

    [Fact]
    public void A_Construct_Inside_A_Drain_Delivers_What_Its_Starts_Queued_Before_The_Commit_Step()
    {
        // R9.8, R13.1 steps 5 and 6, R15.2
        var list = Shelf();
        var n = list.ObservableState("N", 0);
        list.Effect(() => n.Value = 1);
        var trigger = new HostVM(_hub, "trigger");
        _hub.OnHub(trigger, nameof(trigger.N), list.Construct);
        var seen = new List<string>();
        list.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "N") seen.Add($"N@{list.Status}");
        };
        trigger.N = 1;
        list.Status.Should().Be(ConstructionStatus.Constructed);
        seen.Should().Equal("N@Constructing");
    }
}
