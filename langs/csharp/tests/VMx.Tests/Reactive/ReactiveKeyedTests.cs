using System.Reflection;
using FluentAssertions;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.State.AsyncResourceStatus;

namespace VMx.Tests.Reactive;

/// <summary>
/// The keyed resources of a view-model (R14): <c>KeyedResource</c>,
/// <c>FollowKey</c>, the rules and the policy options of the keyed driver, its
/// error route (R14.7), and its handles and scopes (R12.10). Ports the
/// prototype's <c>keyed</c>, <c>attack-r1-keyed</c> and <c>attack-r2-keyed</c>
/// files without the case of a resource subclass, which only TypeScript and
/// Python have (R14.2).
/// </summary>
[Collection("Reactive")]
public class ReactiveKeyedTests : NativeTrackingTests
{
    private readonly MessageHub _hub = new();

    /// <summary>The loads of a resource: each records its key and runs until the test completes it.</summary>
    private sealed class Loads
    {
        private readonly List<(string Key, TaskCompletionSource<string> Task, CancellationToken Token)> _all = [];

        internal string[] Keys => _all.Select(load => load.Key).ToArray();

        internal Task<string> Load(string key, CancellationToken cancellationToken)
        {
            var load = new TaskCompletionSource<string>();
            _all.Add((key, load, cancellationToken));
            return load.Task;
        }

        /// <summary>Completes load <paramref name="index"/>, the latest by default; its publication happens here.</summary>
        internal void Complete(string value, int? index = null)
            => NativeSupport.Inline(() => _all[index ?? _all.Count - 1].Task.SetResult(value));

        internal void Fail(Exception? error = null)
            => NativeSupport.Inline(() => _all[_all.Count - 1].Task.SetException(error ?? new InvalidOperationException("offline")));

        internal bool Cancelled(int index) => _all[index].Token.IsCancellationRequested;
    }

    /// <summary>The prototype's <c>Owner</c>: a keyed resource over <see cref="Topic"/> that <see cref="Hidden"/> disables.</summary>
    private sealed class OwnerVM : RegisteringVM
    {
        private readonly State<string> _topic;
        private readonly State<bool> _hidden;

        internal OwnerVM(
            IMessageHub hub, Loads loads,
            Func<KeyedResourceOptions<string, string>, KeyedResourceOptions<string, string>>? options = null)
            : base("owner", hub)
        {
            _topic = ObservableState(nameof(Topic), "t1");
            _hidden = ObservableState(nameof(Hidden), false);
            var defaults = new KeyedResourceOptions<string, string>(() => Topic, loads.Load)
            {
                Enabled = () => !Hidden,
                AutoLoad = true,
            };
            Query = KeyedResource(options is null ? defaults : options(defaults));
        }

        public string Topic
        {
            get => _topic.Value;
            set => _topic.Value = value;
        }

        public bool Hidden
        {
            get => _hidden.Value;
            set => _hidden.Value = value;
        }

        internal AsyncResourceVM<string> Query { get; }

        internal Action? WhileConstructing { get; set; }

        internal Action? WhileDestructing { get; set; }

        internal AsyncResourceStatus State => ReactiveGraph.Untracked(() => Query.State.Status);

        /// <summary>Hides and shows the owner.</summary>
        internal void Toggle()
        {
            Hidden = true;
            Hidden = false;
        }

        protected override void OnConstruct() => WhileConstructing?.Invoke();

        protected override void OnDestruct() => WhileDestructing?.Invoke();
    }

    /// <summary>A constructed owner and its loads. The construct started the load of <c>t1</c>.</summary>
    private (OwnerVM Owner, Loads Loads) Loading(
        Func<KeyedResourceOptions<string, string>, KeyedResourceOptions<string, string>>? options = null)
    {
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads, options);
        owner.Construct();
        return (owner, loads);
    }

    /// <summary>As <see cref="Loading"/>, with the load of <c>t1</c> completed.</summary>
    private (OwnerVM Owner, Loads Loads) Loaded(
        Func<KeyedResourceOptions<string, string>, KeyedResourceOptions<string, string>>? options = null)
    {
        var (owner, loads) = Loading(options);
        loads.Complete("data(t1)");
        owner.State.Should().Be(Ready);
        return (owner, loads);
    }

    // ── KeyedResource (R14.1, R14.5) ────────────────────────────────────────

    [Fact]
    public void KeyedResource_Is_A_Member_With_The_Owners_Services_And_The_Given_Options()
    {
        // R14.1, R11.1, R11.6
        var loads = new Loads();
        var cleaned = new List<string>();
        var owner = new HostVM(_hub, "owner");
        var plain = owner.KeyedResource(new KeyedResourceOptions<int, string>(() => 1, (_, _) => Task.FromResult("")));
        plain.Name.Should().Be("owner:resource");
        plain.Hint.Should().BeEmpty();
        plain.Hub.Should().BeSameAs(owner.Hub);
        DispatcherOf(plain).Should().BeSameAs(DispatcherOf(owner));

        var named = owner.KeyedResource(new KeyedResourceOptions<int, string>(() => owner.N, (key, token) => loads.Load($"{key}", token))
        {
            Name = "named",
            AutoLoad = true,
            Retention = AsyncResourceRetention.RetainPrevious,
            CleanupValue = cleaned.Add,
        });
        named.Name.Should().Be("named");
        VMx.Tree.Tree.Walk(owner).Should().Contain(plain).And.Contain(named);

        owner.Construct();
        named.Status.Should().Be(ConstructionStatus.Constructed);
        plain.State.Status.Should().Be(Idle, "without AutoLoad the first load is on demand");
        loads.Complete("first");
        owner.N = 1;
        named.State.Value.Should().Be("first", "a reload retains the previous value");
        loads.Complete("second");
        cleaned.Should().Equal("first");
        owner.Dispose();
        named.Status.Should().Be(ConstructionStatus.Disposed);
        plain.Status.Should().Be(ConstructionStatus.Disposed);
        cleaned.Should().Equal("first", "second");
    }

    /// <summary>The protected dispatcher of <paramref name="vm"/>.</summary>
    private static object? DispatcherOf(ComponentVMBase vm)
        => typeof(ComponentVMBase).GetProperty("Dispatcher", BindingFlags.NonPublic | BindingFlags.Instance)!.GetValue(vm);

    [Fact]
    public void The_First_Load_Stays_On_Demand_Then_The_Key_Drives_The_Reloads_And_The_Latest_Start_Wins()
    {
        // R14.1, R14.4 rules 1, 2 and 5, R14.5
        var (owner, loads) = Loading(options => options with { AutoLoad = false });
        owner.Topic = "t0";
        loads.Keys.Should().BeEmpty();
        _ = owner.Query.LoadAsync();
        loads.Complete("data(t0)");
        owner.Query.State.Value.Should().Be("data(t0)");

        owner.Topic = "t2";
        owner.Topic = "t3";
        loads.Keys.Should().Equal("t0", "t2", "t3");
        loads.Complete("data(t3)");
        loads.Complete("data(t2)", index: 1);
        owner.State.Should().Be(Ready);
        owner.Query.State.Value.Should().Be("data(t3)");
    }

    [Fact]
    public void With_AutoLoad_The_Construct_Starts_One_Load_And_A_Computed_Over_The_State_Is_Announced()
    {
        // R14.4 rule 1, R15.1
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads);
        var status = new Watch<AsyncResourceStatus>(_hub, () => owner.Query.State.Status);
        owner.Construct();
        loads.Keys.Should().Equal("t1");
        loads.Complete("data(t1)");
        status.Announced.Should().Equal(AsyncResourceStatus.Loading, Ready);
    }

    [Fact]
    public void A_Key_That_Throws_When_The_Load_Starts_Fails_That_Load()
    {
        // R14.1: as any loader failure (spec/23 §7).
        using var reports = new StreamFedReports();
        var owner = new HostVM(_hub);
        var resource = owner.KeyedResource(new KeyedResourceOptions<int, string>(
            () => owner.N == 0 ? throw new InvalidOperationException("no key") : owner.N,
            (key, _) => Task.FromResult($"{key}")));
        resource.LoadAsync().IsCompletedSuccessfully.Should().BeTrue();
        resource.State.Status.Should().Be(Error);
        resource.State.Error!.Message.Should().Be("no key");
        reports.Errors.Should().BeEmpty("the driver has not evaluated the key");
    }

    [Fact]
    public void The_Loader_Reports_The_Exact_Key_Of_Its_Load()
    {
        // R14.1, R14.3: the key changes between the Loading entry and the loader.
        var loads = new Loads();
        var owner = new HostVM(_hub);
        var reads = 0;
        var resource = owner.KeyedResource(new KeyedResourceOptions<string, string>(() => $"{owner.N}:{++reads}", loads.Load)
        {
            Comparer = new Recording(),
        });
        owner.Construct();
        _ = resource.LoadAsync();
        // Read 1 was the driver's start, read 2 the Loading entry, read 3 the loader.
        loads.Keys.Should().Equal("0:3");
        owner.N = 1;
        Recording.Last.Should().Be(("0:3", "1:4"));
    }

    private sealed class Recording : IEqualityComparer<string>
    {
        internal static (string?, string?) Last { get; private set; }

        public bool Equals(string? x, string? y)
        {
            Last = (x, y);
            return true;
        }

        public int GetHashCode(string value) => 0;
    }

    // ── Disable, destruct and Error (R14.4 rules 1, 3 and 4) ────────────────

    [Fact]
    public void A_Disable_Cancels_The_Load_In_Flight_And_The_Next_Enable_Restarts_It()
    {
        // R14.4 rules 1 and 3
        var (owner, loads) = Loading();
        owner.Hidden = true;
        owner.State.Should().Be(Idle);
        loads.Cancelled(0).Should().BeTrue();
        loads.Keys.Should().Equal("t1");
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1", "t1");
    }

    [Fact]
    public void With_CancelWhenDisabled_False_A_Disable_Keeps_The_Load()
    {
        // R14.4 rule 3
        var (owner, loads) = Loading(options => options with { CancelWhenDisabled = false });
        owner.Hidden = true;
        owner.State.Should().Be(AsyncResourceStatus.Loading);
        loads.Cancelled(0).Should().BeFalse();
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1");
    }

    [Fact]
    public void A_Key_Change_While_Disabled_Loads_Once_At_The_Enable_And_A_Change_And_Back_Loads_Nothing()
    {
        // R14.4 rules 1 and 4
        var (owner, loads) = Loaded();
        owner.Hidden = true;
        owner.Topic = "t2";
        owner.Topic = "t1";
        owner.Hidden = false;
        owner.Toggle();
        loads.Keys.Should().Equal("t1");

        owner.Hidden = true;
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1");
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1", "t2");
    }

    [Fact]
    public void A_Destruct_Cancels_The_Load_And_The_Next_Construct_Loads_It_Or_The_New_Key()
    {
        // R14.4 rules 1 and 3, R13.1 step 5, R13.2 step 3
        var (owner, loads) = Loading();
        owner.Destruct();
        owner.State.Should().Be(Idle);
        loads.Cancelled(0).Should().BeTrue();
        owner.Construct();
        loads.Keys.Should().Equal("t1", "t1");
        loads.Complete("data(t1)");

        owner.Destruct();
        owner.Topic = "t3";
        loads.Keys.Should().Equal("t1", "t1");
        owner.Construct();
        loads.Keys.Should().Equal("t1", "t1", "t3");
    }

    [Fact]
    public void A_Destruct_That_Rolls_Back_Restarts_The_Driver()
    {
        // R13.2, R14.4 rule 1
        var (owner, loads) = Loading();
        owner.WhileDestructing = ReactionSupport.Failing("destruct");
        owner.Invoking(vm => vm.Destruct()).Should().Throw<InvalidOperationException>();
        owner.Status.Should().Be(ConstructionStatus.Constructed);
        loads.Cancelled(0).Should().BeTrue();
        loads.Keys.Should().Equal("t1", "t1");
        loads.Complete("data(t1)");
        owner.Invoking(vm => vm.Destruct()).Should().Throw<InvalidOperationException>();
        loads.Keys.Should().Equal("t1", "t1");
    }

    [Fact]
    public void A_Resource_Without_A_Driver_Does_Not_Follow_The_Lifecycle_Of_Its_Owner()
    {
        // R14.5
        var loads = new Loads();
        var owner = new HostVM(_hub);
        var resource = owner.Member((hub, dispatcher) => new AsyncResourceVM<string>("page", token => loads.Load("page", token), hub, dispatcher));
        owner.Construct();
        loads.Keys.Should().BeEmpty();
        _ = resource.LoadAsync();
        owner.Destruct();
        resource.State.Status.Should().Be(AsyncResourceStatus.Loading);
    }

    // ── Policy options (R14.6) ──────────────────────────────────────────────

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_Enable_Reloads_From_Error_Unless_RetryOnEnable_Is_False(bool retry)
    {
        // R14.4 rule 1, R14.6
        var (owner, loads) = Loading(options => options with { RetryOnEnable = retry });
        loads.Fail();
        owner.State.Should().Be(Error);
        owner.Toggle();
        loads.Keys.Should().Equal(retry ? ["t1", "t1"] : ["t1"]);
        owner.Topic = "t2";
        loads.Keys.Should().EndWith("t2");
    }

    [Fact]
    public void Without_ResumeCancelledFirstLoad_A_Cancelled_First_Load_Stays_On_Demand()
    {
        // R14.6
        var (owner, loads) = Loading(options => options with { AutoLoad = false, ResumeCancelledFirstLoad = false });
        _ = owner.Query.LoadAsync();
        owner.Hidden = true;
        loads.Cancelled(0).Should().BeTrue();
        owner.Hidden = false;
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1");
        owner.State.Should().Be(Idle);

        _ = owner.Query.LoadAsync();
        owner.Topic = "t3";
        loads.Keys.Should().Equal("t1", "t2", "t3");
        // That load is no first load: a disable marks it for the next enable.
        owner.Toggle();
        loads.Keys.Should().Equal("t1", "t2", "t3", "t3");
    }

    [Fact]
    public void By_Default_The_Enable_Restarts_A_Cancelled_First_Load()
    {
        // R14.6
        var (owner, loads) = Loading(options => options with { AutoLoad = false });
        _ = owner.Query.LoadAsync();
        owner.Toggle();
        loads.Keys.Should().Equal("t1", "t1");
    }

    // ── Failures of the selectors (R14.3, R14.4 rule 6) ─────────────────────

    [Fact]
    public void A_Throwing_Key_Keeps_The_Previous_Key_And_Is_Reported_Once_Per_Change_Into_Error()
    {
        // R14.4 rule 6: no failure reaches the writer.
        using var reports = new StreamFedReports();
        var loads = new Loads();
        var owner = new HostVM(_hub);
        var resource = owner.Member((hub, dispatcher) => new AsyncResourceVM<string>("page", token => loads.Load($"{owner.N}", token), hub, dispatcher));
        owner.N = -1;
        owner.FollowKey(resource, new FollowKeyOptions<int>(() => owner.N < 0 ? throw new InvalidOperationException($"page {owner.N}") : owner.N)
        {
            AutoLoad = true,
        });
        owner.Construct();
        loads.Keys.Should().BeEmpty("E needs a key (R14.3)");
        owner.N = -2;
        owner.N = 2;
        loads.Keys.Should().Equal("2");
        owner.N = -3;
        owner.N = 2;
        loads.Keys.Should().Equal("2");
        reports.Messages.Should().Equal("page -1", "page -3");
    }

    [Fact]
    public void A_Throwing_Enabled_Reads_As_False_And_Is_Reported_Once()
    {
        // R14.3, R14.4 rules 3 and 6
        using var reports = new StreamFedReports();
        var loads = new Loads();
        var owner = new HostVM(_hub);
        owner.KeyedResource(new KeyedResourceOptions<int, string>(() => 7, (key, token) => loads.Load($"{key}", token))
        {
            Enabled = () => owner.N == 0 ? true : throw new InvalidOperationException($"enabled {owner.N}"),
            AutoLoad = true,
        });
        owner.Construct();
        owner.N = 1;
        owner.N = 2;
        loads.Cancelled(0).Should().BeTrue();
        owner.N = 0;
        owner.N = 3;
        loads.Keys.Should().Equal("7", "7");
        reports.Messages.Should().Equal("enabled 1", "enabled 3");
    }

    // ── FollowKey, handles and scopes (R14.2, R12.10) ───────────────────────

    /// <summary>A resource outside every owner, whose loads record <c>page</c>.</summary>
    private AsyncResourceVM<string> Page(Loads loads) => new("page", token => loads.Load("page", token), _hub, new TestDispatcher());

    [Fact]
    public void FollowKey_On_A_Resource_That_Is_Not_Idle_Reloads_At_Its_First_Enable()
    {
        // R14.2, R14.3: the started key is unset, and an unset key differs from every key.
        var loads = new Loads();
        var resource = Page(loads);
        _ = resource.LoadAsync();
        loads.Complete("seed");
        var owner = new HostVM(_hub);
        owner.FollowKey(resource, new FollowKeyOptions<int>(() => owner.N));
        owner.Construct();
        loads.Keys.Should().Equal("page", "page");
        loads.Complete("data");
        owner.Destruct();
        owner.Construct();
        loads.Keys.Should().Equal("page", "page");
        owner.N = 1;
        loads.Keys.Should().Equal("page", "page", "page");
    }

    [Fact]
    public void The_Handle_Of_FollowKey_Stops_The_Driver_And_A_Second_Call_Does_Nothing()
    {
        // R12.10, R14.4 rule 3: the stop applies the disable rule. Two drivers can follow one resource.
        var loads = new Loads();
        var resource = Page(loads);
        var owner = new HostVM(_hub);
        var other = new HostVM(_hub, "other");
        owner.Construct();
        other.Construct();
        var handle = owner.FollowKey(resource, new FollowKeyOptions<int>(() => owner.N) { AutoLoad = true });
        loads.Keys.Should().Equal("page");
        handle.Dispose();
        loads.Cancelled(0).Should().BeTrue();
        handle.Dispose();
        owner.N = 1;
        loads.Keys.Should().Equal("page");
        owner.ReactionsForTesting.Should().BeEmpty();

        other.FollowKey(resource, new FollowKeyOptions<int>(() => other.N));
        _ = resource.LoadAsync();
        owner.N = 2;
        loads.Keys.Should().Equal("page", "page");
        other.N = 1;
        loads.Keys.Should().Equal("page", "page", "page");
    }

    [Fact]
    public void A_Driver_Registered_In_OnConstruct_Is_One_Driver_After_Two_Cycles()
    {
        // R12.10, R13.2 step 6
        var loads = new Loads();
        var resource = Page(loads);
        var owner = new HostVM(_hub);
        owner.WhileConstructing = () => owner.FollowKey(resource, new FollowKeyOptions<int>(() => owner.N) { AutoLoad = true });
        owner.Construct();
        loads.Complete("data");
        owner.Destruct();
        owner.ReactionsForTesting.Should().BeEmpty();
        owner.Construct();
        loads.Keys.Should().Equal("page", "page");
        loads.Complete("data");
        owner.ReactionsForTesting.Should().ContainSingle();
        owner.N = 1;
        loads.Keys.Should().Equal("page", "page", "page");
    }

    [Fact]
    public void Inside_A_Computed_KeyedResource_FollowKey_And_The_Handle_Throw_The_Write_Error()
    {
        // R12.10, R16.7
        var loads = new Loads();
        var resource = Page(loads);
        var owner = new HostVM(_hub);
        var handle = owner.FollowKey(resource, new FollowKeyOptions<int>(() => owner.N) { AutoLoad = true });
        (string Name, Action Call)[] calls =
        [
            ("The disposal of a reaction handle", handle.Dispose),
            ("FollowKey()", () => owner.FollowKey(resource, new FollowKeyOptions<int>(() => 1))),
            ("KeyedResource()", () => owner.KeyedResource(new KeyedResourceOptions<int, string>(() => 1, (_, _) => Task.FromResult("")))),
        ];
        foreach (var (name, call) in calls)
        {
            var reader = new Watch<int>(_hub, () =>
            {
                call();
                return 0;
            });
            reader.Invoking(watch => watch.Value).Should().Throw<ReactiveWriteException>().WithMessage($"{name} *");
        }
        owner.ReactionsForTesting.Should().ContainSingle();
        owner.LifecycleMembers().Should().BeEmpty();
        owner.Construct();
        loads.Keys.Should().Equal("page");
    }

    [Fact]
    public void Once_The_Disposal_Started_Nothing_Is_Installed_And_No_Key_Change_Loads()
    {
        // R12.2, R12.10, R13.3 steps 1 and 2, R14.1
        var (owner, loads) = Loading();
        var outside = Page(loads);
        AsyncResourceVM<string>? during = null;
        owner.WhileConstructed(() => new Teardown(() =>
        {
            during = owner.KeyedResource(new KeyedResourceOptions<string, string>(() => "during", loads.Load) { AutoLoad = true });
            owner.Topic = "t2";
        }));
        owner.Dispose();
        during!.Status.Should().Be(ConstructionStatus.Disposed);
        owner.Query.Status.Should().Be(ConstructionStatus.Disposed);
        loads.Cancelled(0).Should().BeTrue();

        var handle = owner.FollowKey(outside, new FollowKeyOptions<string>(() => "after") { AutoLoad = true });
        handle.Dispose();
        owner.Topic = "t3";
        owner.Toggle();
        loads.Keys.Should().Equal("t1");
        foreach (var resource in new[] { during, owner.Query, outside })
            resource.HasLoadingHandlersForTesting.Should().BeFalse();
    }

    [Fact]
    public void A_Decorator_Registers_On_The_ViewModel_It_Wraps()
    {
        // R3.8
        var loads = new Loads();
        var wrapped = new LabelVM(_hub);
        var decorator = new FaceVM(wrapped);
        var key = wrapped.Signal(1);
        var resource = decorator.KeyedResource(new KeyedResourceOptions<int, string>(() => key.Value, (k, token) => loads.Load($"{k}", token))
        {
            AutoLoad = true,
        });
        resource.GetMemberOwner().Should().BeSameAs(wrapped);
        resource.Name.Should().Be($"{wrapped.Name}:resource");
        var page = Page(loads);
        decorator.FollowKey(page, new FollowKeyOptions<int>(() => key.Value));
        decorator.Construct();
        key.Value = 2;
        loads.Keys.Should().Equal("1", "2");
        wrapped.ReactionsForTesting.Should().HaveCount(2);
    }

    // ── A consumer's Reset (an inference, chapter 23 §4) ────────────────────

    [Fact]
    public void A_Consumer_Reset_Starts_No_Load_And_A_Later_Key_Change_Loads()
    {
        // R14.3, R14.4, R14.6: as a consumer's Cancel(), it changes nothing of the driver.
        var (owner, loads) = Loaded(options => options with { ResumeCancelledFirstLoad = false });
        owner.Query.Reset();
        owner.State.Should().Be(Idle);
        owner.Toggle();
        loads.Keys.Should().Equal("t1");
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1", "t2");

        owner.Query.Reset();
        loads.Cancelled(1).Should().BeTrue();
        owner.Toggle();
        loads.Keys.Should().Equal("t1", "t2");
        owner.Topic = "t3";
        loads.Keys.Should().Equal("t1", "t2", "t3");

        var (first, firstLoads) = Loading(options => options with { ResumeCancelledFirstLoad = false });
        first.Query.Reset();
        first.Toggle();
        firstLoads.Keys.Should().Equal("t1");
        first.Topic = "t2";
        firstLoads.Keys.Should().Equal("t1", "t2");
    }

    // ── The error route (R14.7) ─────────────────────────────────────────────

    /// <summary>The faults of both commands of <paramref name="resource"/>, with its status when each arrived.</summary>
    private static List<string> Faults(AsyncResourceVM<string> resource)
    {
        var faults = new List<string>();
        resource.LoadCommand.Errors.Subscribe(error => faults.Add($"load:{error.Message}@{resource.State.Status}"));
        resource.ReloadCommand.Errors.Subscribe(error => faults.Add($"reload:{error.Message}@{resource.State.Status}"));
        return faults;
    }

    [Fact]
    public void An_Unexpected_Fault_Of_A_Drivers_Load_Reaches_The_Errors_Of_The_Command_Of_Its_Intent()
    {
        // R14.7: a handler that throws once, at the Ready publication.
        using var reports = new StreamFedReports();
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads);
        var faults = Faults(owner.Query);
        var throwing = true;
        void ThrowOnce(object? sender, EventArgs args)
        {
            if (!throwing || owner.State != Ready) return;
            throwing = false;
            throw new InvalidOperationException("handler");
        }
        owner.Query.LoadCommand.CanExecuteChanged += ThrowOnce;
        owner.Construct();
        loads.Complete("data(t1)");
        faults.Take().Should().Equal("load:handler@Ready");
        owner.Query.State.Value.Should().Be("data(t1)");

        owner.Query.LoadCommand.CanExecuteChanged -= ThrowOnce;
        owner.Query.ReloadCommand.CanExecuteChanged += ThrowOnce;
        owner.Topic = "t2";
        throwing = true;
        loads.Complete("data(t2)");
        faults.Should().Equal("reload:handler@Ready");
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void An_Expected_Failure_A_Cancellation_And_A_Failing_Loading_Observer_Emit_No_Fault()
    {
        // R14.7, spec/23 §7, ADR-0276
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads);
        var faults = Faults(owner.Query);
        owner.Query.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (owner.State == AsyncResourceStatus.Loading) throw new InvalidOperationException("loading");
        };
        owner.Construct();
        loads.Fail();
        owner.State.Should().Be(Error);
        owner.Topic = "t2";
        owner.Hidden = true;
        owner.State.Should().Be(Error, "the cancellation restores the baseline");
        faults.Should().BeEmpty();
    }

    [Fact]
    public void A_Fault_After_The_Disposal_Of_The_Resource_Is_Dropped()
    {
        // R14.7
        using var reports = new StreamFedReports();
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads);
        var faults = Faults(owner.Query);
        owner.Query.LoadCommand.CanExecuteChanged += (_, _) =>
        {
            if (owner.State != Ready) return;
            owner.Query.Dispose();
            throw new InvalidOperationException("handler");
        };
        owner.Construct();
        loads.Complete("data(t1)");
        owner.Query.Status.Should().Be(ConstructionStatus.Disposed);
        faults.Should().BeEmpty();
        reports.Errors.Should().BeEmpty();
    }

    // ── Attacks (attack-r1-keyed, attack-r2-keyed) ──────────────────────────

    [Fact]
    public void Two_Key_Changes_In_One_Drain_Start_One_Load_With_The_Latest_Key()
    {
        // KR1; R12.11, R14.4 rule 2
        var (owner, loads) = Loaded();
        _hub.OnHub(owner, nameof(owner.Topic), () =>
        {
            if (owner.Topic == "t2") owner.Topic = "t3";
        });
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1", "t3");
    }

    [Fact]
    public void Superseded_Loads_That_Complete_Late_Never_Replace_The_Latest_And_Are_Cleaned_Up()
    {
        // KR2; R14.4 rule 2
        var cleaned = new List<string>();
        var (owner, loads) = Loading(options => options with { CleanupValue = cleaned.Add });
        owner.Topic = "t2";
        owner.Topic = "t3";
        loads.Complete("data(t3)");
        // A superseded load is observed on the thread pool.
        loads.Complete("data(t2)", index: 1);
        SpinWait.SpinUntil(() => cleaned.Count == 1, Liveness.HangGuard).Should().BeTrue();
        loads.Complete("data(t1)", index: 0);
        SpinWait.SpinUntil(() => cleaned.Count == 2, Liveness.HangGuard).Should().BeTrue();
        owner.Query.State.Value.Should().Be("data(t3)");
        cleaned.Should().Equal("data(t2)", "data(t1)");
    }

    [Fact]
    public void A_Rapid_Hide_And_Show_While_Loading_Restarts_The_Load_Each_Time()
    {
        // KR3; R14.4 rules 1, 3 and 5
        var (owner, loads) = Loading();
        owner.Toggle();
        owner.Toggle();
        loads.Keys.Should().Equal("t1", "t1", "t1");
        loads.Complete("third");
        owner.Query.State.Value.Should().Be("third");
    }

    [Fact]
    public void The_Changes_Of_One_Change_Scope_Count_As_One()
    {
        // KR4, KR5, KR6; R7, R12.11, R14.4 rules 1, 3 and 4
        var (owner, loads) = Loaded();
        owner.Hidden = true;
        owner.Change(() =>
        {
            owner.Hidden = false;
            owner.Topic = "t2";
        });
        loads.Keys.Should().Equal("t1", "t2");

        // A hide and a show are no change: the load continues.
        owner.Change(owner.Toggle);
        loads.Cancelled(1).Should().BeFalse();
        loads.Complete("data(t2)");

        // The key changes first: outside one scope it would start a load.
        owner.Change(() =>
        {
            owner.Topic = "t3";
            owner.Hidden = true;
        });
        loads.Keys.Should().Equal("t1", "t2");
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1", "t2", "t3");
    }

    [Fact]
    public void A_Key_That_Equals_The_Started_Key_By_The_Comparer_Loads_Nothing()
    {
        // KR8; R14.4 rule 2
        var (owner, loads) = Loaded(options => options with { Comparer = StringComparer.OrdinalIgnoreCase });
        owner.Topic = "T1";
        loads.Keys.Should().Equal("t1");
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1", "t2");
    }

    [Fact]
    public void A_Cancelled_Load_Restarts_At_The_Enable_Also_After_A_Key_Round_Trip()
    {
        // KR9b; R14.4 rules 1, 3 and 4
        var (owner, loads) = Loading();
        owner.Hidden = true;
        owner.Topic = "t2";
        owner.Topic = "t1";
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1", "t1");
    }

    [Fact]
    public void A_Manual_Load_While_Disabled_Clears_The_Mark_Of_The_Cancelled_Load()
    {
        // KD2; R14.3
        var (owner, loads) = Loading();
        owner.Hidden = true;
        _ = owner.Query.LoadAsync();
        loads.Complete("data(t1)");
        owner.Hidden = false;
        loads.Keys.Should().Equal("t1", "t1");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Key_That_A_Loading_Observer_Writes_Is_Loaded_Once(bool byTheDriver)
    {
        // KD3, KD3c; R12.9, R14.3, R15.2: for a load of the driver and for a manual one.
        var loads = new Loads();
        var owner = new OwnerVM(_hub, loads, options => options with { AutoLoad = byTheDriver });
        _hub.OnHub(owner.Query, nameof(owner.Query.State), () =>
        {
            if (owner.State == AsyncResourceStatus.Loading && owner.Topic == "t1") owner.Topic = "t2";
        });
        owner.Construct();
        if (!byTheDriver) _ = owner.Query.LoadAsync();
        loads.Keys.Should().Equal("t2");
    }

    [Fact]
    public void A_Key_Change_During_A_Manual_Load_Supersedes_It()
    {
        // KD5; R14.4 rule 2
        var (owner, loads) = Loading(options => options with { AutoLoad = false });
        _ = owner.Query.LoadAsync();
        owner.Topic = "t2";
        loads.Keys.Should().Equal("t1", "t2");
        loads.Complete("data(t1)", index: 0);
        owner.State.Should().Be(AsyncResourceStatus.Loading);
        loads.Complete("data(t2)");
        owner.Query.State.Value.Should().Be("data(t2)");
    }
}
