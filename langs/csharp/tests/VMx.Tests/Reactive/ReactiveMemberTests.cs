using FluentAssertions;
using VMx.Aggregates;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// A view-model that logs its hooks as <c>name.construct</c>, <c>name.destruct</c>
/// and <c>name.dispose</c>, and runs an optional step inside each.
/// </summary>
internal sealed class MemberVM(
    string name, List<string> log, IMessageHub hub, IDispatcher? dispatcher = null, bool background = false)
    : ComponentVMBase(name, hub, dispatcher ?? NullDispatcher.Instance, background: background)
{
    public override ViewModelType Type => ViewModelType.Component;

    internal Action? WhileConstructing { get; set; }

    internal Action? WhileDestructing { get; set; }

    internal Action? WhileDisposing { get; set; }

    internal IDispatcher InjectedDispatcher => Dispatcher;

    internal T Hold<T>(T vm) where T : IComponentVM => OwnMember(vm);

    /// <summary>Defers this view-model's transition to a walk of <paramref name="children"/> (spec/02 §6.1).</summary>
    internal void Walk(bool construct, params IComponentVM[] children)
        => CompleteLifecycleHookAfter(TransitionChildrenAsync(children, construct));

    internal void Defer(Task task) => CompleteLifecycleHookAfter(task);

    protected override void OnConstruct() => Run("construct", WhileConstructing);

    protected override void OnDestruct() => Run("destruct", WhileDestructing);

    protected override void OnDispose() => Run("dispose", WhileDisposing);

    private void Run(string hook, Action? step)
    {
        lock (log) log.Add($"{Name}.{hook}");
        step?.Invoke();
    }
}

/// <summary>A composite that logs its own hooks around its children's.</summary>
internal sealed class ShelfVM(string name, List<string> log, IMessageHub hub, bool autoConstructOnAdd = false)
    : CompositeVMBase<IComponentVM>(name, hub, NullDispatcher.Instance, autoConstructOnAdd: autoConstructOnAdd)
{
    protected override void OnConstruct()
    {
        log.Add($"{Name}.construct");
        base.OnConstruct();
    }

    protected override void OnDestruct()
    {
        base.OnDestruct();
        log.Add($"{Name}.destruct");
    }

    protected override void OnDispose() => log.Add($"{Name}.dispose");
}

/// <summary>A group that logs its own hooks around its children's.</summary>
internal sealed class CrateVM(string name, List<string> log, IMessageHub hub, bool autoConstructOnAdd)
    : GroupVMBase<IComponentVM>(name, hub, NullDispatcher.Instance, autoConstructOnAdd: autoConstructOnAdd)
{
    protected override void OnConstruct()
    {
        log.Add($"{Name}.construct");
        base.OnConstruct();
    }

    protected override void OnDestruct()
    {
        base.OnDestruct();
        log.Add($"{Name}.destruct");
    }

    protected override void OnDispose() => log.Add($"{Name}.dispose");
}

/// <summary>
/// Members registered with an owner (R11.1 to R11.5): injection, the refusals
/// and the containers that refuse an owned view-model, the member walks of
/// construct and destruct (R13.1 step 4, R13.2 step 4), late registration,
/// removal at disposal, and the member part of activation (R4.1 step 2, R4.2 c,
/// d). Ports the cases of the prototype's <c>members</c> file without their
/// effects, and the R11.5 case of <c>fix-r2</c>. An activation has no usage error
/// in C#, because the shadowing check is TypeScript's (R3.12). The tree walks are
/// in <see cref="ReactiveMemberWalkTests"/>.
/// </summary>
/// <remarks>Members need no switch: the tests run with native tracking off here, and on in <see cref="ReactiveMemberNativeTests"/>.</remarks>
[Collection("Reactive")]
public class ReactiveMemberTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];
    private readonly List<string> _statuses = [];

    public ReactiveMemberTests() : this(nativeTracking: false)
    {
    }

    protected ReactiveMemberTests(bool nativeTracking)
    {
        ReactiveGraph.NativeTracking = nativeTracking;
        _hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage status)
                lock (_statuses) _statuses.Add($"{status.SenderName}:{status.Status}");
        });
    }

    private MemberVM Leaf(string name, IDispatcher? dispatcher = null, bool background = false)
        => new(name, _log, _hub, dispatcher, background);

    private static string[] Names(IEnumerable<IComponentVM> vms) => vms.Select(vm => vm.Name).ToArray();

    private string[] StatusesOf(ConstructionStatus status)
        => _statuses.Where(entry => entry.EndsWith($":{status}", StringComparison.Ordinal)).ToArray();

    // ── Injection and registration (R11.1, R11.2) ───────────────────────────

    [Fact]
    public void The_Factory_Form_Passes_The_Owners_Hub_And_Dispatcher()
    {
        // R11.2, R3.8: also through a decorator, for the view-model it wraps.
        var dispatcher = new TestDispatcher();
        var owner = Leaf("O", dispatcher);
        var member = owner.Member((hub, injected) => new MemberVM("M", _log, hub, injected));
        member.Hub.Should().BeSameAs(owner.Hub);
        member.InjectedDispatcher.Should().BeSameAs(dispatcher);
        owner.LifecycleMembers().Should().Equal(member);

        var inner = new LabelVM(_hub);
        var faceMember = new FaceVM(inner).Member((hub, injected) => new MemberVM("F", _log, hub, injected));
        faceMember.Hub.Should().BeSameAs(_hub);
        inner.LifecycleMembers().Should().Equal(faceMember);
    }

    [Fact]
    public void A_Member_Gets_No_Parent_And_No_Selection_And_A_Repeat_Changes_Nothing()
    {
        // R11.1, R11.3, ADR-0236 §2.1 rule 3.
        var owner = Leaf("O");
        var member = owner.Member(Leaf("M"));
        owner.Member(member).Should().BeSameAs(member);
        owner.LifecycleMembers().Should().Equal(member);
        member.GetParent().Should().BeNull();
        member.IsCurrent.Should().BeFalse();
        member.CanSelect().Should().BeFalse();
        member.GetMemberOwner().Should().BeSameAs(owner);
    }

    [Fact]
    public void A_ViewModel_Registered_With_Both_Helpers_Is_One_Entry_In_Either_Order()
    {
        // R11.1.
        var owner = Leaf("O");
        var a = owner.Hold(Leaf("a"));
        var b = owner.Hold(Leaf("b"));
        var c = owner.Hold(Leaf("c"));
        owner.Member(c);
        owner.Member(a);
        var d = owner.Member(Leaf("d"));
        owner.Hold(d).Should().BeSameAs(d);
        Names(owner.LifecycleMembers()).Should().Equal(["a", "c", "d"], "a member keeps its place in the list");

        owner.Construct();
        _log.Take().Should().Equal("O.construct", "a.construct", "c.construct", "d.construct");
        b.Status.Should().Be(ConstructionStatus.Destructed, "OwnMember alone is disposal only");
        owner.Dispose();
        _log.Take().Should().Equal("a.dispose", "b.dispose", "c.dispose", "d.dispose", "O.dispose");
    }

    [Fact]
    public void Member_Inside_A_Computed_Throws_And_Registers_Nothing()
    {
        // R5.7, R16.7.
        var owner = Leaf("O");
        var candidate = Leaf("M");
        var created = 0;
        foreach (var call in new Action[]
                 {
                     () => owner.Member(candidate),
                     () => owner.Member((_, _) =>
                     {
                         created++;
                         return candidate;
                     }),
                 })
        {
            var watch = new Watch<int>(_hub, () =>
            {
                call();
                return 0;
            });
            watch.Invoking(computed => computed.Value).Should().Throw<ReactiveWriteException>();
        }
        created.Should().Be(0);
        owner.LifecycleMembers().Should().BeEmpty();
        candidate.GetMemberOwner().Should().BeNull();
    }

    // ── Refusals (R11.3) ────────────────────────────────────────────────────

    private static void AssertRefused(Action register, string reason)
        => register.Should().Throw<InvalidOperationException>().WithMessage($"*{reason}*");

    [Fact]
    public void A_ViewModel_Cannot_Be_Its_Own_Member()
    {
        var inner = new LabelVM(_hub);
        AssertRefused(() => inner.Member(inner), "its own member");
        AssertRefused(() => new FaceVM(inner).Member(inner), "its own member");
        inner.LifecycleMembers().Should().BeEmpty();
        inner.GetMemberOwner().Should().BeNull();
    }

    [Fact]
    public void A_ViewModel_With_Another_Owner_Is_Refused()
    {
        var other = Leaf("other");
        var member = other.Member(Leaf("M"));
        var held = other.Hold(Leaf("held"));
        var owner = Leaf("O");
        AssertRefused(() => owner.Member(member), "already has an owner");
        AssertRefused(() => owner.Member(held), "already has an owner");
        owner.LifecycleMembers().Should().BeEmpty();
        member.GetMemberOwner().Should().BeSameAs(other);
        held.GetMemberOwner().Should().BeSameAs(other);
    }

    [Fact]
    public void A_Container_Child_And_A_Hierarchical_Child_Are_Refused()
    {
        var owner = Leaf("O");
        var shelf = new ShelfVM("C", _log, _hub);
        var child = Leaf("child");
        shelf.Add(child);
        AssertRefused(() => owner.Member(child), "container parent");

        var root = new Node(_hub, "root");
        var node = new Node(_hub, "node");
        root.AddChild(node);
        AssertRefused(() => owner.Member(node), "container parent");
        owner.LifecycleMembers().Should().BeEmpty();
        child.GetMemberOwner().Should().BeNull();
        node.GetMemberOwner().Should().BeNull();
    }

    [Fact]
    public void An_Owner_Above_The_Owner_Closes_A_Cycle()
    {
        // Through members, through a container and through a hierarchy (#669's reading of R11.3).
        var top = Leaf("Q");
        var middle = top.Member(Leaf("P"));
        var owner = middle.Member(Leaf("O"));
        AssertRefused(() => owner.Member(top), "ownership cycle");

        var outer = new ShelfVM("outer", _log, _hub);
        var inside = new ShelfVM("inside", _log, _hub);
        var contained = Leaf("contained");
        inside.Add(contained);
        outer.Add(inside);
        AssertRefused(() => contained.Member(outer), "ownership cycle");

        var root = new Node(_hub, "root");
        var node = new Node(_hub, "node");
        root.AddChild(node);
        AssertRefused(() => node.Member(root), "ownership cycle");
        foreach (var vm in new ComponentVMBase[] { owner, contained, node }) vm.LifecycleMembers().Should().BeEmpty();
        foreach (var vm in new ComponentVMBase[] { top, outer, root }) vm.GetMemberOwner().Should().BeNull();
    }

    private sealed class HoldingNode(IMessageHub hub, string name)
        : HierarchicalVM<string, HoldingNode>(name, _ => [], hub, NullDispatcher.Instance, name)
    {
        internal void Hold(IComponentVM vm) => OwnMember(vm);
    }

    [Fact]
    public void OwnMember_Refuses_A_Hierarchical_Node_Above_Its_Owner_As_A_Cycle()
    {
        // One owner-cycle walk for both helpers (spec/02 §7.1).
        var root = new HoldingNode(_hub, "root");
        var node = new HoldingNode(_hub, "node");
        root.AddChild(node);
        AssertRefused(() => node.Hold(root), "ownership cycle");
        root.GetMemberOwner().Should().BeNull();
    }

    // ── Containers refuse an owned view-model (R11.3, proposal §5.3) ────────

    [Fact]
    public void A_Composite_And_A_Group_Refuse_An_Owned_ViewModel_And_Change_Nothing()
    {
        var owner = Leaf("O");
        var member = owner.Member(Leaf("M"));
        var held = owner.Hold(Leaf("held"));
        var wrapped = owner.Member(new LabelVM(_hub));
        var decorated = new FaceVM(wrapped);
        var composite = new PopulatedComposite("C", _hub) { Leaf("X") };
        var group = new PopulatedGroup("G", _hub) { Leaf("Y") };

        foreach (var owned in new IComponentVM[] { member, held, wrapped, decorated })
        {
            foreach (var attach in new Action[]
                     {
                         () => composite.Add(owned), () => composite.Insert(0, owned), () => composite[0] = owned,
                         () => composite.Populate(owned),
                         () => group.Add(owned), () => group.Insert(0, owned), () => group[0] = owned,
                         () => group.Populate(owned),
                     })
                AssertRefused(attach, "is a member of 'O'");
            owned.GetParent().Should().BeNull();
            owned.GetMemberOwner().Should().BeSameAs(owner);
        }
        Names(composite).Should().Equal("X");
        Names(group).Should().Equal("Y");
    }

    [Fact]
    public void A_Hierarchical_Node_Refuses_An_Owned_Child()
    {
        var owner = Leaf("O");
        var member = owner.Member(new Node(_hub, "m"));
        var root = new Node(_hub, "root");
        AssertRefused(() => root.AddChild(member), "is a member of 'O'");
        AssertRefused(() => root.ReparentChild(member), "is a member of 'O'");
        root.IsChildrenMaterialized.Should().BeFalse("the refusal comes before a materialization");

        var batch = root.AttachMany([member], node => node.Name, _ => BatchParentKey<string>.Root);
        batch.Rejections.Should().ContainSingle().Which.Reason.Should().Be(BatchAttachRejectionReason.AttachmentFailed);
        batch.Added.Should().BeEmpty();

        var lazy = new Node(_hub, "lazy", _ => [member]);
        AssertRefused(() => _ = lazy.Children, "a member of 'O'");
        lazy.IsChildrenMaterialized.Should().BeFalse();
        member.HierarchicalParent.Should().BeNull();
        member.GetMemberOwner().Should().BeSameAs(owner);
    }

    [Fact]
    public void An_Aggregate_Slot_Factory_That_Returns_A_Member_Fails_The_Population_And_Disposes_Nothing()
    {
        // ADR-0407.
        var owner = Leaf("O");
        var member = owner.Member(Leaf("M"));
        var aggregate = AggregateVM1<MemberVM>.Builder().Name("A").Services(_hub, NullDispatcher.Instance)
            .Component1(() => member).Build();
        AssertRefused(aggregate.Construct, "already has an owner");
        aggregate.Status.Should().Be(ConstructionStatus.Destructed);
        member.Status.Should().Be(ConstructionStatus.Destructed);
        member.GetMemberOwner().Should().BeSameAs(owner);
    }

    // ── Sequences (R13.1 step 4, R13.2 step 4, R13.3 step 3) ────────────────

    [Fact]
    public void Construct_And_Destruct_Run_The_Members_Around_The_Owners_Hooks()
    {
        var owner = Leaf("O");
        owner.Member(Leaf("M1"));
        owner.Member(Leaf("M2"));
        owner.Construct();
        _log.Take().Should().Equal("O.construct", "M1.construct", "M2.construct");
        StatusesOf(ConstructionStatus.Constructed).Should().Equal("M1:Constructed", "M2:Constructed", "O:Constructed");
        owner.Destruct();
        _log.Take().Should().Equal("M2.destruct", "M1.destruct", "O.destruct");

        owner.Construct();
        _ = _log.Take();
        owner.Reconstruct();
        _log.Take().Should().Equal(
            "M2.destruct", "M1.destruct", "O.destruct", "O.construct", "M1.construct", "M2.construct");
        owner.Dispose();
        _log.Take().Should().Equal("M1.dispose", "M2.dispose", "O.dispose");
        StatusesOf(ConstructionStatus.Disposed).Should().Equal("M1:Disposed", "M2:Disposed", "O:Disposed");
    }

    /// <summary>An owner O of <paramref name="kind"/>; a container holds the child X.</summary>
    private ComponentVMBase Owner(string kind, bool autoConstructOnAdd)
    {
        if (kind == "leaf") return Leaf("O");
        if (kind == "composite") return new ShelfVM("O", _log, _hub, autoConstructOnAdd) { Leaf("X") };
        return new CrateVM("O", _log, _hub, autoConstructOnAdd) { Leaf("X") };
    }

    [Theory]
    [InlineData("composite", false)]
    [InlineData("composite", true)]
    [InlineData("group", false)]
    [InlineData("group", true)]
    public void The_Children_Of_A_Container_Construct_Before_Its_Members_And_Destruct_After_Them(
        string kind, bool autoConstructOnAdd)
    {
        // R13.1 step 4, ADR-0484: with auto-construct the walk ends with the commit step, which comes after the members.
        var owner = Owner(kind, autoConstructOnAdd);
        var statuses = new List<ConstructionStatus>();
        var member = owner.Member(Leaf("M"));
        member.WhileConstructing = () => statuses.Add(owner.Status);
        owner.Construct();
        _log.Take().Should().Equal("O.construct", "X.construct", "M.construct");
        statuses.Should().Equal(ConstructionStatus.Constructing);
        owner.Status.Should().Be(ConstructionStatus.Constructed);

        owner.Destruct();
        _log.Take().Should().Equal("M.destruct", "X.destruct", "O.destruct");
        owner.Dispose();
        _log.Take().Should().Equal("X.dispose", "M.dispose", "O.dispose");
    }

    [Fact]
    public void A_Failing_Member_Rolls_The_Construct_Back_And_The_Earlier_Members_Stay_Constructed()
    {
        // Spec/02 §2.5, §6.1.
        var owner = Leaf("O");
        var first = owner.Member(Leaf("M1"));
        var second = owner.Member(Leaf("M2"));
        second.WhileConstructing = () => throw new InvalidOperationException("M2 failed");
        owner.Invoking(vm => vm.Construct()).Should().Throw<InvalidOperationException>().WithMessage("M2 failed");
        owner.Status.Should().Be(ConstructionStatus.Destructed);
        first.Status.Should().Be(ConstructionStatus.Constructed);

        second.WhileConstructing = null;
        owner.Construct();
        second.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void A_Failing_Member_Rolls_The_Destruct_Back_To_Constructed()
    {
        // LIFE-014.
        var owner = Leaf("O");
        var first = owner.Member(Leaf("M1"));
        var second = owner.Member(Leaf("M2"));
        owner.Construct();
        _ = _log.Take();
        first.WhileDestructing = () => throw new InvalidOperationException("M1 failed");
        owner.Invoking(vm => vm.Destruct()).Should().Throw<InvalidOperationException>().WithMessage("M1 failed");
        _log.Take().Should().Equal(["M2.destruct", "M1.destruct"], "OnDestruct did not run");
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        second.Status.Should().Be(ConstructionStatus.Destructed);
    }

    [Fact]
    public void A_Disposal_During_The_Member_Walk_Runs_No_OnDestruct()
    {
        // LIFE-015.
        var owner = Leaf("O");
        var member = owner.Member(Leaf("M"));
        owner.Construct();
        _ = _log.Take();
        member.WhileDestructing = owner.Dispose;
        owner.Destruct();
        _log.Take().Should().Equal("M.destruct", "M.dispose", "O.dispose");
        owner.Status.Should().Be(ConstructionStatus.Disposed);
    }

    // ── Background members and owners ───────────────────────────────────────

    [Theory]
    [InlineData("leaf", false)]
    [InlineData("composite", false)]
    [InlineData("composite", true)]
    [InlineData("group", false)]
    [InlineData("group", true)]
    public async Task A_Background_Member_Keeps_The_Owner_In_Transition_Until_It_Settles(string kind, bool autoConstructOnAdd)
    {
        // R13.1 step 4, R13.2 steps 4 and 5: OnDestruct then runs in a hook of its own.
        var dispatcher = new QueueDispatcher();
        var owner = Owner(kind, autoConstructOnAdd);
        owner.Member(Leaf("M1", dispatcher, background: true));
        var second = owner.Member(Leaf("M2"));
        string[] childConstruct = kind == "leaf" ? [] : ["X.construct"];
        string[] childDestruct = kind == "leaf" ? [] : ["X.destruct"];

        var construct = owner.ConstructAsync();
        owner.Status.Should().Be(ConstructionStatus.Constructing);
        second.Status.Should().Be(ConstructionStatus.Destructed, "the walk waits before the next member");
        dispatcher.RunAll();
        await construct.WaitAsync(Liveness.HangGuard);
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        _log.Take().Should().Equal(["O.construct", .. childConstruct, "M1.construct", "M2.construct"]);

        var destruct = owner.DestructAsync();
        owner.Status.Should().Be(ConstructionStatus.Destructing);
        _log.Take().Should().Equal("M2.destruct");
        dispatcher.RunAll();
        await destruct.WaitAsync(Liveness.HangGuard);
        owner.Status.Should().Be(ConstructionStatus.Destructed);
        _log.Take().Should().Equal(["M1.destruct", .. childDestruct, "O.destruct"]);
    }

    [Fact]
    public async Task An_OnDestruct_After_A_Background_Member_Can_Defer_And_A_Reconstruct_Waits_For_It()
    {
        // R13.2 step 5, spec/02 §6.1.
        var dispatcher = new QueueDispatcher();
        var helper = Leaf("H");
        var owner = Leaf("O");
        owner.Member(Leaf("M", dispatcher, background: true));
        owner.WhileConstructing = () => owner.Walk(construct: true, helper);
        owner.WhileDestructing = () => owner.Walk(construct: false, helper);
        var construct = owner.ConstructAsync();
        dispatcher.RunAll();
        await construct.WaitAsync(Liveness.HangGuard);
        _ = _log.Take();

        var reconstruct = owner.ReconstructAsync();
        dispatcher.RunFirst();
        dispatcher.RunFirstWhenQueued(Liveness.HangGuard);
        await reconstruct.WaitAsync(Liveness.HangGuard);
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        _log.Take().Should().Equal(
            "M.destruct", "O.destruct", "H.destruct", "O.construct", "H.construct", "M.construct");
    }

    [Fact]
    public async Task A_Failing_OnDestruct_After_A_Background_Member_Rolls_Back_And_Faults_The_Call()
    {
        // R13.2 step 5, LIFE-014, ADR-0109.
        var dispatcher = new QueueDispatcher();
        var owner = Leaf("O");
        owner.Member(Leaf("M", dispatcher, background: true));
        var construct = owner.ConstructAsync();
        dispatcher.RunAll();
        await construct.WaitAsync(Liveness.HangGuard);

        owner.WhileDestructing = () => throw new InvalidOperationException("O failed");
        var destruct = owner.DestructAsync();
        dispatcher.RunAll();
        await destruct.Invoking(task => task.WaitAsync(Liveness.HangGuard))
            .Should().ThrowAsync<InvalidOperationException>().WithMessage("O failed");
        owner.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public async Task A_Background_Owner_Runs_Its_Hooks_And_Its_Member_Walks_On_The_Background()
    {
        // R13.1 step 4, R13.2 steps 4 and 5: also the OnDestruct that waits for a background member.
        var dispatcher = new QueueDispatcher();
        var member = new QueueDispatcher();
        var owner = Leaf("O", dispatcher, background: true);
        owner.Member(Leaf("M1", member, background: true));
        var construct = owner.ConstructAsync();
        _log.Should().BeEmpty();
        dispatcher.RunFirst();
        member.RunFirst();
        await construct.WaitAsync(Liveness.HangGuard);
        _log.Take().Should().Equal("O.construct", "M1.construct");

        var destruct = owner.DestructAsync();
        dispatcher.RunFirst();
        member.RunFirst();
        // The background queue holds OnDestruct, which has not run.
        SpinWait.SpinUntil(() => _log.Count == 1, Liveness.HangGuard).Should().BeTrue();
        dispatcher.RunFirstWhenQueued(Liveness.HangGuard);
        await destruct.WaitAsync(Liveness.HangGuard);
        _log.Take().Should().Equal("M1.destruct", "O.destruct");
    }

    // ── Late registration (R11.4) ───────────────────────────────────────────

    [Fact]
    public void A_Late_Registration_Follows_The_Status_Of_The_Owner()
    {
        var owner = Leaf("O");
        var early = owner.Member(Leaf("early"));
        early.Status.Should().Be(ConstructionStatus.Destructed);
        MemberVM? inHook = null;
        owner.WhileConstructing = () =>
        {
            inHook ??= owner.Member(Leaf("inHook"));
            inHook.Status.Should().Be(ConstructionStatus.Destructed, "it joins the walk");
        };
        owner.Construct();
        owner.WhileConstructing = null;
        _log.Take().Should().Equal("O.construct", "early.construct", "inHook.construct");

        owner.Member(Leaf("immediate")).Status.Should().Be(ConstructionStatus.Constructed);
        var failing = Leaf("failing");
        failing.WhileConstructing = () => throw new InvalidOperationException("failing failed");
        owner.Invoking(vm => vm.Member(failing)).Should().Throw<InvalidOperationException>().WithMessage("failing failed");
        owner.LifecycleMembers().Should().Contain(failing, "it stays registered");
        failing.WhileConstructing = null;

        MemberVM? destructing = null;
        owner.WhileDestructing = () =>
        {
            destructing = owner.Member(Leaf("destructing"));
            destructing.Status.Should().Be(ConstructionStatus.Destructed);
        };
        owner.Destruct();
        owner.Member(Leaf("waiting")).Status.Should().Be(ConstructionStatus.Destructed);
        _ = _log.Take();
        owner.Construct();
        _log.Take().Should().Equal(
            "O.construct", "early.construct", "inHook.construct", "immediate.construct", "failing.construct",
            "destructing.construct", "waiting.construct");

        owner.Dispose();
        var late = Leaf("late");
        owner.Member(late).Should().BeSameAs(late);
        late.Status.Should().Be(ConstructionStatus.Disposed);
        late.GetMemberOwner().Should().BeNull();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Member_Registered_During_The_Walk_Is_Visited(bool autoConstructOnAdd)
    {
        // R11.4: the walk repeats until no unvisited member remains.
        var owner = new ShelfVM("O", _log, _hub, autoConstructOnAdd);
        var first = owner.Member(Leaf("M1"));
        owner.Member(Leaf("M2"));
        first.WhileConstructing = () =>
            owner.Member(Leaf("N")).Status.Should().Be(ConstructionStatus.Destructed);
        owner.Construct();
        _log.Take().Should().Equal("O.construct", "M1.construct", "M2.construct", "N.construct");
    }

    [Fact]
    public async Task A_Member_Registered_While_The_Hook_Waits_Joins_The_Walk_And_One_After_It_Constructs_At_Once()
    {
        // R11.4: before the walk, and Constructing after the walk.
        var dispatcher = new TestDispatcher();
        var pending = new TaskCompletionSource<bool>();
        var owner = Leaf("O", dispatcher);
        owner.WhileConstructing = () => owner.Defer(pending.Task);
        var construct = owner.ConstructAsync();
        var waiting = owner.Member(Leaf("waiting"));
        waiting.Status.Should().Be(ConstructionStatus.Destructed);

        NativeSupport.Inline(() =>
        {
            pending.SetResult(true);
            waiting.Status.Should().Be(ConstructionStatus.Destructed, "the walk returns to the foreground first");
            dispatcher.ForegroundScheduler.AdvanceBy(1);
        });
        waiting.Status.Should().Be(ConstructionStatus.Constructed);
        owner.Status.Should().Be(ConstructionStatus.Constructing, "the publication waits for the foreground");
        owner.Member(Leaf("late")).Status.Should().Be(ConstructionStatus.Constructed);
        dispatcher.ForegroundScheduler.AdvanceBy(1);
        await construct.WaitAsync(Liveness.HangGuard);
        owner.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public async Task A_Member_That_Is_Constructing_Already_Is_Joined()
    {
        // Spec/02 §6.1.
        var dispatcher = new QueueDispatcher();
        var owner = Leaf("O");
        owner.Construct();
        var member = Leaf("M", dispatcher, background: true);
        var construct = member.ConstructAsync();
        owner.Member(member).Should().BeSameAs(member);
        dispatcher.RunAll();
        await construct.WaitAsync(Liveness.HangGuard);
        _log.Take().Should().Equal("O.construct", "M.construct");
    }

    [Fact]
    public void An_Owner_Whose_Disposal_Started_Disposes_A_New_Member_At_Once()
    {
        // R11.4: during the cascade, and before a container's deferred disposal runs (R13.3 step 1).
        var owner = Leaf("O");
        owner.Member(Leaf("M")).WhileDisposing = () => owner.Member(Leaf("late"));
        owner.Dispose();
        _log.Take().Should().Equal("M.dispose", "late.dispose", "O.dispose");

        var shelf = new ShelfVM("C", _log, _hub);
        ConstructionStatus? atOnce = null;
        shelf.CollectionChanged += (_, _) =>
        {
            shelf.Dispose();
            atOnce = shelf.Member(Leaf("deferred")).Status;
        };
        shelf.Add(Leaf("X"));
        atOnce.Should().Be(ConstructionStatus.Disposed);
    }

    // ── Removal at disposal (R11.5) ─────────────────────────────────────────

    [Fact]
    public void A_Member_That_Is_Disposed_Elsewhere_Leaves_The_List()
    {
        var owner = Leaf("O");
        var first = owner.Member(Leaf("M1"));
        var held = owner.Hold(Leaf("held"));
        owner.Member(Leaf("M2"));
        first.Dispose();
        held.Dispose();
        Names(owner.LifecycleMembers()).Should().Equal("M2");
        first.GetMemberOwner().Should().BeNull();
        held.GetMemberOwner().Should().BeNull();
        _ = _log.Take();
        owner.Construct();
        _log.Take().Should().Equal("O.construct", "M2.construct");

        // A decorated entry leaves with the view-model that it wraps.
        var wrapped = new LabelVM(_hub);
        owner.Hold(new FaceVM(wrapped));
        owner.Member(wrapped);
        owner.LifecycleMembers().Should().HaveCount(2);
        wrapped.Dispose();
        Names(owner.LifecycleMembers()).Should().Equal("M2");
    }

    [Fact]
    public void A_ViewModel_Whose_Disposal_Started_Registers_Nothing()
    {
        // The fix-r2 case.
        var owner = Leaf("O");
        var done = Leaf("done");
        done.Dispose();
        owner.Member(done).Should().BeSameAs(done);
        owner.LifecycleMembers().Should().BeEmpty();
        done.GetMemberOwner().Should().BeNull();

        // Also before it publishes Disposed, on an owner that would construct it at once.
        owner.Construct();
        var disposing = Leaf("disposing");
        disposing.Member(Leaf("inner")).WhileDisposing = () =>
        {
            owner.Member(disposing).Should().BeSameAs(disposing);
            owner.LifecycleMembers().Should().BeEmpty();
        };
        disposing.Dispose();
        disposing.GetMemberOwner().Should().BeNull();
    }

    // ── Activation (R4.1 step 2, R4.2 c, d) ─────────────────────────────────

    private T Probed<T>(T vm) where T : ComponentVMBase
    {
        vm.Computed("Probe", () =>
        {
            _log.Add(vm.Name);
            return vm.Name == "failing" ? throw new InvalidOperationException("baseline failed") : 0;
        });
        return vm;
    }

    [Fact]
    public void Activation_Reaches_The_Members_Before_The_Children_And_A_Failing_Baseline_Stops_Nothing()
    {
        var owner = Probed(new ShelfVM("O", _log, _hub));
        owner.Add(Probed(Leaf("X")));
        var member = owner.Member(Probed(Leaf("failing")));
        member.Member(Probed(Leaf("nested")));
        owner.Member(Probed(Leaf("M2")));
        _log.Should().BeEmpty("a registration activates nothing on an owner that is not activated");

        ReactiveGraph.Activate(owner);
        _log.Take().Should().Equal("nested", "failing", "M2", "X", "O");
        owner.Member(Probed(Leaf("late")));
        _log.Take().Should().Equal("late");
    }
}

/// <summary>The member tests with native tracking on.</summary>
[Collection("Reactive")]
public sealed class ReactiveMemberNativeTests() : ReactiveMemberTests(nativeTracking: true)
{
}
