using FluentAssertions;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// The construct and destruct sequences with members and reactions (R11.4,
/// R12.1, R13.1, R13.2), and library calls inside an effect, which add no
/// dependency (R5.7). Ports the prototype's <c>attack-r1-lifecycle</c> and
/// <c>attack-r2-lifecycle</c> files; the plain order of the member walks is in
/// <see cref="ReactiveMemberTests"/>.
/// </summary>
[Collection("Reactive")]
public class ReactionLifecycleAttackTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    private HostVM Host(string name = "host") => new(_hub, name) { Log = _log };

    /// <summary>A view-model that logs its hooks as <c>open</c> and <c>close</c>.</summary>
    private HostVM Part(string name = "part") => new(_hub, name)
    {
        WhileConstructing = () => _log.Add($"{name}:open"),
        WhileDestructing = () => _log.Add($"{name}:close"),
        WhileDisposing = () => _log.Add($"{name}:dispose"),
    };

    // ── Registration during a transition (attack-r1) ────────────────────────

    [Theory]
    [InlineData("effect")]
    [InlineData("setup")]
    [InlineData("hook")]
    public void A_Member_Registered_During_The_Construct_Is_Constructed_With_The_Owner(string place)
    {
        // R11.4, R12.6, R13.1 steps 4 and 5
        var host = Host();
        HostVM? child = null;
        void Register() => child ??= host.Member(new HostVM(_hub, "late"));
        if (place == "effect") host.Effect(Register);
        if (place == "hook") host.WhileConstructing = Register;
        if (place == "setup")
            host.WhileConstructed(() =>
            {
                Register();
                return null;
            });
        host.Construct();
        host.Status.Should().Be(ConstructionStatus.Constructed);
        child!.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void An_Effect_Registered_In_OnDestruct_Does_Not_Run_While_Destructing()
    {
        // R12.2, R13.2 step 2
        var host = Host();
        host.WhileDestructing = () => host.Effect(() => _log.Add(host.UntrackedStatus));
        host.Construct();
        host.Destruct();
        _log.Should().BeEmpty();
        host.WhileDestructing = null;
        host.Construct();
        _log.Should().Equal("Constructing");
    }

    // ── Library calls inside an effect (attack-r1) ──────────────────────────

    [Fact]
    public void An_Effect_That_Disposes_A_ViewModel_It_Read_Runs_Once_Per_Cause()
    {
        // R5.7, R13.3
        var item = new HostVM(_hub, "item");
        var host = Host();
        host.Effect(() =>
        {
            _log.Add($"run:{item.N}");
            if (item.N > 0) item.Dispose();
        });
        host.Construct();
        item.N = 1;
        item.Status.Should().Be(ConstructionStatus.Disposed);
        _log.Should().Equal("run:0", "run:1");
    }

    [Fact]
    public void An_Effect_That_Constructs_A_Child_With_A_Member_Ignores_The_Childs_Later_Destruct()
    {
        // R5.7
        using var reports = new StreamFedReports();
        var child = new HostVM(_hub, "child");
        child.Member(new HostVM(_hub, "leaf"));
        var host = Host();
        host.Effect(() =>
        {
            _log.Add($"run:{host.N}");
            if (host.N == 0) child.Construct();
        });
        host.Construct();
        child.Destruct();
        child.Status.Should().Be(ConstructionStatus.Destructed);
        _log.Should().Equal("run:0");
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void An_Effect_That_Registers_A_Member_Is_Not_Run_Again_By_The_Owners_Constructed()
    {
        // R5.7, R11.4
        var host = Host();
        HostVM? child = null;
        host.Effect(() =>
        {
            _log.Add($"{host.N}@{host.UntrackedStatus}");
            child ??= host.Member(new HostVM(_hub, "a"));
        });
        host.Construct();
        child!.Status.Should().Be(ConstructionStatus.Constructed);
        _log.Should().Equal("0@Constructing");
    }

    [Fact]
    public void An_Effect_That_Adds_A_Child_To_A_Container_Does_Not_Follow_The_Status_Of_That_Child()
    {
        // R5.7, R9.2, R15.1: the add changes Count, which the run read before, so
        // the effect runs once more.
        var list = List(_hub);
        var host = Host();
        host.Effect(() =>
        {
            _log.Add($"run:{host.N}");
            if (host.N > 0 && list.Count == 0) list.Add(Row(_hub, "row"));
        });
        host.Construct();
        host.N = 1;
        _log.Take().Should().Equal("run:0", "run:1", "run:1");
        list.Construct();
        list[0].Status.Should().Be(ConstructionStatus.Constructed);
        _log.Should().BeEmpty();
    }

    [Fact]
    public void An_Effect_That_Reads_IsConstructed_Runs_Again_At_Constructed_And_Never_While_Destructing()
    {
        // R12.1, R13.2 step 2, R15.1
        var host = Host();
        host.Effect(() => _log.Add($"{host.IsConstructed}@{host.UntrackedStatus}"));
        host.Construct();
        host.Destruct();
        _log.Should().Equal("False@Constructing", "True@Constructed");
    }

    // ── Members and reactions (attack-r1, attack-r2) ────────────────────────

    [Fact]
    public void A_Member_Constructed_Or_Destructed_On_Its_Own_Is_Not_Transitioned_Twice()
    {
        // R13.1 step 4, R13.2 step 4
        var member = Part();
        var owner = Host("owner");
        owner.Member(member);
        member.Construct();
        owner.Construct();
        owner.Destruct();
        owner.Construct();
        _log.Take().Should().Equal("part:open", "part:close", "part:open");

        member.Destruct();
        owner.Destruct();
        owner.Construct();
        _log.Should().Equal("part:close", "part:open");
        member.Status.Should().Be(ConstructionStatus.Constructed);
    }

    [Fact]
    public void Each_Member_Runs_Its_Hook_And_Its_Effect_Before_The_Effect_Of_The_Owner()
    {
        // R13.1 steps 3 to 5
        HostVM Nested(string name)
        {
            var part = Part(name);
            part.Effect(() => _log.Add($"{name}:effect"));
            return part;
        }
        var owner = Nested("owner");
        owner.Member(Nested("a"));
        owner.Member(Nested("b"));
        owner.Construct();
        _log.Should().Equal("owner:open", "a:open", "a:effect", "b:open", "b:effect", "owner:effect");
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void The_Teardowns_Of_An_Owner_Run_While_The_Member_They_Use_Is_Still_Constructed(bool dispose)
    {
        // R12.6, R12.7, R13.2 step 3, R13.3 steps 2 and 3. A disposal runs no destruct hook.
        var owner = Host("owner");
        var connection = owner.Member(Part("connection"));
        string Status() => ReactiveGraph.Untracked(() => connection.Status.ToString());
        owner.Effect(() =>
        {
            _log.Add($"effect@{Status()}");
            return () => _log.Add($"cleanup@{Status()}");
        });
        owner.WhileConstructed(() =>
        {
            _log.Add($"setup@{Status()}");
            return new Teardown(() => _log.Add($"teardown@{Status()}"));
        });
        owner.Construct();
        _log.Take().Should().Equal("connection:open", "effect@Constructed", "setup@Constructed");
        if (dispose) owner.Dispose();
        else owner.Destruct();
        _log.Should().Equal("teardown@Constructed", "cleanup@Constructed",
            dispose ? "connection:dispose" : "connection:close");
    }

    [Fact]
    public void An_Effect_Registered_In_OnConstruct_Belongs_To_That_Construct_So_One_Copy_Runs()
    {
        // R12.10
        var host = Host();
        host.WhileConstructing = () => host.Effect(() => _log.Add($"run:{host.N}"));
        host.Construct();
        host.Reconstruct();
        host.Reconstruct();
        _log.Clear();
        host.N = 1;
        _log.Should().Equal("run:1");
    }

    [Fact]
    public void A_Member_That_Another_Members_OnDestruct_Registers_Is_Constructed_At_The_Next_Construct()
    {
        // R11.4, R13.2 step 4
        var owner = Host("owner");
        HostVM? late = null;
        var first = owner.Member(Part("first"));
        first.WhileDestructing = () => late ??= owner.Member(Part("late"));
        owner.Construct();
        owner.Destruct();
        late!.Status.Should().Be(ConstructionStatus.Destructed);
        owner.Construct();
        late.Status.Should().Be(ConstructionStatus.Constructed);
        _log.Should().Equal("first:open", "first:open", "late:open");
    }
}
