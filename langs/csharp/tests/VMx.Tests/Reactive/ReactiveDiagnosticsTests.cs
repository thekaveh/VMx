using System.Diagnostics;
using System.Reactive.Concurrency;
using System.Runtime.CompilerServices;
using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Capabilities;
using VMx.Commands;
using VMx.Components;
using VMx.Forwarding;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The development diagnostics (R19): each report, its later task, its switch and
/// its sink. Ports the prototype's <c>diagnostics</c> file and the R19 cases of
/// <c>fix-r1</c> and <c>fix-r2</c>. An async effect has no report in C#, because
/// <c>Effect</c> refuses it (R19.10).
/// </summary>
[Collection("Reactive")]
public class ReactiveDiagnosticsTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _reports = [];
    private readonly CountingScheduler _scheduler = new();

    /// <summary>The test's virtual time. It counts the scheduled actions.</summary>
    private sealed class CountingScheduler : IScheduler
    {
        private readonly TestScheduler _inner = new();

        internal int Count { get; private set; }

        public DateTimeOffset Now => _inner.Now;

        public IDisposable Schedule<TState>(TState state, Func<IScheduler, TState, IDisposable> action)
            => Schedule(state, TimeSpan.Zero, action);

        public IDisposable Schedule<TState>(TState state, TimeSpan dueTime, Func<IScheduler, TState, IDisposable> action)
        {
            Count++;
            dueTime.Should().Be(TimeSpan.Zero, "a set scheduler runs a later task with no delay");
            return _inner.Schedule(state, dueTime, action);
        }

        public IDisposable Schedule<TState>(TState state, DateTimeOffset dueTime, Func<IScheduler, TState, IDisposable> action)
            => throw new NotSupportedException();

        internal void RunLater() => _inner.AdvanceBy(1);
    }

    public ReactiveDiagnosticsTests()
    {
        ReactiveGraph.DevelopmentDiagnostics = true;
        ReactiveGraph.DiagnosticsScheduler = _scheduler;
        ReactiveGraph.ResetReports();
        ReactiveGraph.Report += _reports.Add;
    }

    protected override void Reset()
    {
        ReactiveGraph.Report -= _reports.Add;
        // The checks that this test left behind.
        _scheduler.RunLater();
        ReactiveGraph.ResetReports();
    }

    /// <summary>Runs the later task and returns the reports made since the last call.</summary>
    private string[] Later()
    {
        _scheduler.RunLater();
        return _reports.Take();
    }

    /// <summary>The prototype's <c>Listing</c>.</summary>
    private class Listing : RegisteringVM
    {
        private readonly State<bool> _wide;
        private readonly Computed<string> _totalText;
        private readonly Computed<string> _widthText;
        private int _untracked;

        internal Listing(IMessageHub hub) : base("listing", hub)
        {
            _wide = ObservableState(nameof(Wide), false);
            _totalText = Computed(nameof(TotalText), () =>
            {
                Evaluations++;
                return $"{_untracked} items";
            });
            _widthText = Computed(nameof(WidthText), () => Wide ? "Narrow" : "Widen");
        }

        internal int Evaluations { get; private set; }

        public bool Wide
        {
            get => _wide.Value;
            set => _wide.Value = value;
        }

        /// <summary>Stale: it reads a plain field that changes.</summary>
        public string TotalText => _totalText.Value;

        public string WidthText => _widthText.Value;

        internal void Add() => _untracked++;

        internal void Shout() => NotifyPropertyChanged(nameof(WidthText));

        internal void ShoutLocally() => RaisePropertyChanged(nameof(WidthText));
    }

    // ── R19.1 Staleness ─────────────────────────────────────────────────────

    [Fact]
    public void A_Computed_That_Changed_Without_A_Tracked_Dependency_Is_Reported_Once_On_The_Later_Task()
    {
        var vm = new Listing(_hub);
        ReactiveActivation.Activate(vm);
        Later().Should().BeEmpty();
        vm.Add();
        var evaluations = vm.Evaluations;
        vm.TotalText.Should().Be("0 items", "the memoized value is returned");
        _ = vm.TotalText;
        _reports.Should().BeEmpty("no diagnostic runs inside a read");
        vm.Evaluations.Should().Be(evaluations);
        Later().Should().Equal("Listing.TotalText changed without a tracked dependency");
        vm.TotalText.Should().Be("0 items", "a report changes no value");
        Later().Should().BeEmpty();
        _ = new Watch<string>(_hub, () => vm.TotalText).Value;
        Later().Should().BeEmpty();
    }

    [Fact]
    public void Only_A_Consumer_Read_Of_A_Memoized_Value_Schedules_A_Staleness_Check()
    {
        // R19.1: not a read in a frame, a read before the activation, an error or a read after Disposed.
        var vm = new Listing(_hub);
        _ = vm.TotalText;
        ReactiveActivation.Activate(vm);
        Later();
        var evaluations = vm.Evaluations;
        var reader = new HostVM(_hub, "reader");
        reader.Effect(() => reader.Log.Add(vm.TotalText));
        reader.Construct();
        Later();
        vm.Evaluations.Should().Be(evaluations, "a read in a frame is not checked");
        var scheduled = _scheduler.Count;
        _ = vm.TotalText;
        _ = vm.TotalText;
        Later();
        vm.Evaluations.Should().Be(evaluations + 1, "one check per node waits");
        _scheduler.Count.Should().Be(scheduled + 1);
        vm.Dispose();
        _ = vm.TotalText;
        Later().Should().BeEmpty();
        _scheduler.Count.Should().Be(scheduled + 1);
    }

    [Fact]
    public void A_New_Object_Of_The_Same_Structure_Is_Not_Stale()
    {
        // R19.1: a comparer that throws in the check is not reported, and the structure decides.
        using var reports = new StreamFedReports();
        var vm = new RegisteringVM("menu", _hub);
        var throws = false;
        var fails = false;
        var calls = 0;
        var entries = vm.Computed("Entries", () =>
        {
            calls++;
            if (fails) throw new InvalidOperationException("getter");
            var name = "Open";
            return new List<Func<string>> { () => name };
        }, new Throwing(() => throws));
        ReactiveActivation.Activate(vm);
        Later();
        throws = true;
        _ = entries.Value;
        Later().Should().BeEmpty();
        fails = true;
        _ = entries.Value;
        Later().Should().BeEmpty("a check whose function throws decides nothing");
        calls.Should().Be(3);
        reports.Errors.Should().BeEmpty();
    }

    private sealed class Throwing(Func<bool> throws) : IEqualityComparer<List<Func<string>>>
    {
        public bool Equals(List<Func<string>>? x, List<Func<string>>? y)
            => throws() ? throw new InvalidOperationException("comparer") : ReferenceEquals(x, y);

        public int GetHashCode(List<Func<string>> value) => 0;
    }

    [Fact]
    public void A_Waiting_Check_Does_Not_Keep_Its_ViewModel()
    {
        var weak = Read();
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();
        weak.IsAlive.Should().BeFalse();
        Later().Should().BeEmpty();

        [MethodImpl(MethodImplOptions.NoInlining)]
        WeakReference Read()
        {
            var vm = new Listing(_hub);
            vm.Wide = true;
            ReactiveActivation.Activate(vm);
            vm.Add();
            _ = vm.TotalText;
            return new WeakReference(vm);
        }
    }

    // ── R19.2 Unpublished getters ───────────────────────────────────────────

    /// <summary>A class with one getter of each kind that the probe meets.</summary>
    private sealed class Bound(IMessageHub hub, ReadonlyComponentVM<string> identity, Watch<int> cyclic) : Listing(hub)
    {
        public string WidthHint => Wide ? "wide" : "narrow";

        public string Title => $"{identity.Model} {identity.ModeledHint}";

        public string Plain => Name;

        public string Failing => Name.Length > 0 ? throw new InvalidOperationException("getter") : "";

        public string FailingLate => Wide ? "" : throw new InvalidOperationException("getter");

        public int Cyclic => cyclic.Value;

        public string this[int index] => Wide ? "" : $"{index}";

        public bool Writes
        {
            get
            {
                Wide = true;
                return true;
            }
        }

        internal string Internal => Wide ? "" : "internal";
    }

    [Fact]
    public void A_Public_Getter_That_Reads_Reactive_State_And_Is_Not_Registered_Is_Reported()
    {
        // R19.2, R15.1: the model of a read-only component is exempt.
        var identity = ReadonlyComponentVM<string>.Builder().Name("identity").Model("model").Services(_hub, new TestDispatcher()).Build();
        var cyclic = new Watch<int>(_hub, () => 1, "other");
        var vm = new Bound(_hub, identity, cyclic);
        ReactiveActivation.Activate(vm);
        _reports.Should().BeEmpty("the probe runs on a later task");
        Later().Should().BeEquivalentTo(
            "Bound.WidthHint reads reactive state but is not published; register it with Computed(nameof(WidthHint), ...)",
            "Bound.FailingLate reads reactive state but is not published; register it with Computed(nameof(FailingLate), ...)",
            "Bound.Cyclic reads reactive state but is not published; register it with Computed(nameof(Cyclic), ...)");
        vm.Wide.Should().BeFalse("a probe is an evaluation frame");
        vm.ObserversOf(nameof(vm.Wide)).Should().Be(1, "a probe keeps no edge");

        ReactiveActivation.Activate(new Bound(_hub, identity, cyclic));
        Later().Should().BeEmpty("once per class and name");
    }

    private class Shape(IMessageHub hub, HostVM source) : RegisteringVM("shape", hub)
    {
        protected HostVM Source => source;

        public virtual int Size => source.N;

        public int Area => source.N;
    }

    private sealed class Square(IMessageHub hub, HostVM source) : Shape(hub, source)
    {
        public override int Size => Source.N * 2;
    }

    [Fact]
    public void A_Getter_Is_Named_By_The_Class_That_Declares_It_And_An_Override_Is_Probed_Once()
    {
        // R19.2, R13.3 step 1: a view-model that was disposed meanwhile is not probed.
        var source = new HostVM(_hub, "source");
        var disposed = new Shape(_hub, source);
        ReactiveActivation.Activate(disposed);
        disposed.Dispose();
        Later().Should().BeEmpty();
        ReactiveActivation.Activate(new Square(_hub, source));
        Later().Select(report => report.Split(' ')[0]).Should().BeEquivalentTo("Square.Size", "Shape.Area");
    }

    // ── R19.3 Hand-written notification, R19.4 Explain ──────────────────────

    /// <summary>A decorator that registers one name and sends by hand.</summary>
    private sealed class Face : ForwardingComponentVM<int>
    {
        private readonly State<int> _own;

        internal Face(IComponentVM<int> wrapped) : base(wrapped) => _own = ObservableState(nameof(Mine), 0);

        public int Mine => _own.Value;

        internal void Send(string name) => NotifyPropertyChanged(name);
    }

    [Fact]
    public void A_Hand_Written_Send_Of_A_Registered_Name_Is_Reported_Once_And_The_Graphs_Own_Is_Not()
    {
        // R19.3
        var vm = new Listing(_hub);
        ReactiveActivation.Activate(vm);
        Later();
        vm.Wide = true;
        _reports.Should().BeEmpty();
        vm.Shout();
        vm.ShoutLocally();
        _reports.Take().Should().Equal("Listing.WidthText: hand-written NotifyPropertyChanged of a registered name; delete it");
        ReactiveGraph.ResetReports();
        vm.ShoutLocally();
        _reports.Take().Should().ContainSingle();

        var plain = new MixedVM(_hub, "mixed");
        plain.Ping();
        plain.Raise();
        _reports.Should().BeEmpty();

        var wrapped = ComponentVM<int>.Builder().Name("wrapped").Model(1).Services(_hub, new TestDispatcher()).Build();
        _ = wrapped.ObservableState("Inner", 0);
        var face = new Face(wrapped);
        face.Send("Mine");
        face.Send("Inner");
        face.Send("Other");
        _reports.Select(report => report.Split(':')[0]).Should().Equal("Face.Mine", "Face.Inner");
    }

    [Fact]
    public void Explain_Lists_The_Nodes_Of_The_Last_Evaluation()
    {
        // R19.4: also with the diagnostics off.
        ReactiveGraph.DevelopmentDiagnostics = false;
        var vm = new Listing(_hub);
        ReactiveGraph.Explain(vm, nameof(vm.WidthText)).Should().BeEmpty("nothing was evaluated before the activation");
        ReactiveActivation.Activate(vm);
        ReactiveGraph.Explain(vm, nameof(vm.WidthText)).Should().Equal(new ExplainEntry(vm, nameof(vm.Wide)));
        ReactiveGraph.Explain(vm, nameof(vm.TotalText)).Should().BeEmpty();
        ReactiveGraph.Explain(vm, nameof(vm.Wide)).Should().BeEmpty();
        ReactiveGraph.Explain(vm, "Unknown").Should().BeEmpty();

        var expandable = new ExpandableState();
        var reader = new Watch<bool>(_hub, () => expandable.IsExpanded && vm.IsConstructed);
        expandable.ToggleExpansion();
        var entries = ReactiveGraph.Explain(reader, nameof(reader.Value));
        entries.Select(entry => entry.Name).Should().Equal(nameof(expandable.IsExpanded), nameof(vm.IsConstructed));
        entries[1].Owner.Should().BeSameAs(vm);
        entries[0].Owner.Should().BeOfType<VersionNode>("the state is no view-model");
    }

    // ── R19.6 Predicates ────────────────────────────────────────────────────

    [Fact]
    public void A_Predicate_That_Writes_Or_Closes_A_Cycle_Reads_As_False_And_Is_Reported_Once_Per_Class_And_Error()
    {
        // R16.7, R16.8, R19.6
        var vm = new HostVM(_hub);
        Computed<bool>? loop = null;
        RelayCommand? cyclic = null;
        loop = vm.Computed("Loop", () => cyclic!.Allowed() || vm.N > 0);
        var writing = vm.Command(() => { }, () =>
        {
            vm.N = 5;
            return true;
        });
        cyclic = vm.Command(() => { }, () => loop.Value);
        writing.Allowed().Should().BeFalse();
        writing.Allowed().Should().BeFalse();
        vm.N.Should().Be(0);
        _reports.Take().Should().ContainSingle().Which.Should()
            .StartWith("HostVM: a command predicate raised ReactiveWriteException (").And.EndWith("; it reads as false");

        ReactiveActivation.Activate(vm);
        cyclic.Allowed().Should().BeFalse();
        _reports.Concat(Later()).Where(report => report.Contains("predicate")).Should().ContainSingle()
            .Which.Should().Contain("ReactiveCycleException");

        // A command without an owner is named by its class, and other failures are no misuse of the graph.
        var ownerless = RelayCommand.Builder().Predicate(() => vm.N++ == 0).Build();
        ownerless.Allowed().Should().BeFalse();
        RelayCommand.Builder().Predicate(() => throw new InvalidOperationException("predicate")).Build().Allowed().Should().BeFalse();
        _reports.Take().Should().ContainSingle().Which.Should().StartWith("RelayCommand: a command predicate raised");
    }

    [Fact]
    public void A_Report_Inside_An_Evaluation_Reaches_The_Handler_In_The_Later_Task()
    {
        // R19.12: the handler can write there.
        var log = new HostVM(_hub, "log");
        ReactiveGraph.Report += Count;
        try
        {
            var vm = new HostVM(_hub);
            var writing = vm.Command(() => { }, () => vm.N++ == 0);
            var reader = new Watch<bool>(_hub, () => writing.Allowed());
            log.N.Should().Be(0);
            Later().Should().ContainSingle(report => report.Contains("predicate"));
            log.N.Should().BeGreaterThan(0);
            reader.Value.Should().BeFalse();
        }
        finally
        {
            ReactiveGraph.Report -= Count;
        }

        void Count(string report) => log.N++;
    }

    // ── R19.7 Writes before the activation, R19.9 Late state ────────────────

    [Theory]
    [InlineData("state")]
    [InlineData("signal")]
    [InlineData("invalidate")]
    [InlineData("memo")]
    public void A_Write_To_A_ViewModel_That_Stays_Inactive_Is_Reported_Once(string kind)
    {
        // R19.7
        void Write(Listing vm)
        {
            if (kind == "state") vm.Wide = !vm.Wide;
            if (kind == "signal") vm.Signal(0).Value = 1;
            if (kind == "invalidate") vm.Invalidate(nameof(vm.WidthText));
            if (kind == "memo") vm.Memo<int>(_ => 0).Invalidate();
        }
        var active = new Listing(_hub);
        Write(active);
        ReactiveActivation.Activate(active);
        Later().Should().BeEmpty("it was activated before the check");
        Write(active);
        var disposed = new Listing(_hub);
        Write(disposed);
        disposed.Dispose();
        var without = new HostVM(_hub) { N = 1 };
        Later().Should().BeEmpty("a disposed one, and one without a computed");

        var vm = new Listing(_hub) { Wide = false };
        var scheduled = _scheduler.Count;
        _scheduler.Count.Should().Be(scheduled, "the write changed nothing");
        Write(vm);
        Write(vm);
        _scheduler.Count.Should().Be(scheduled + 1);
        Later().Should().ContainSingle().Which.Should().Be(
            "Listing: registered state changed while the view-model was not activated, so its computeds (TotalText, WidthText) were " +
            "not announced; construct, bind, own or contain it, or call ReactiveGraph.Activate()");
        Write(vm);
        Later().Should().BeEmpty();
        without.N.Should().Be(1);
    }

    [Fact]
    public void State_Registered_After_The_Activation_Is_Reported_Once_And_Evaluates_The_Computeds_Again()
    {
        // R3.13, R19.9
        var vm = new HostVM(_hub);
        State<int>? late = null;
        var sum = vm.Computed("Sum", () => vm.N + (late?.Peek() ?? 0));
        vm.WhileConstructing = () => late ??= vm.ObservableState("Late", 5);
        var names = vm.LocalComputedNames();
        vm.Construct();
        _ = vm.ObservableState("Later", 0);
        sum.Value.Should().Be(5);
        names.Should().Equal("Sum");
        _reports.Should().Equal(
            "HostVM: state Late registered after activation; readers in other view-models that read it before are not refreshed. " +
            "Register state in the constructor");
    }

    // ── R19.8 Equal keys ────────────────────────────────────────────────────

    private sealed class PageKey(int page)
    {
        public int Page => page;
    }

    private sealed class ByReference : IEqualityComparer<PageKey>
    {
        public bool Equals(PageKey? x, PageKey? y) => ReferenceEquals(x, y);

        public int GetHashCode(PageKey value) => 0;
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Reload_For_A_Key_Of_The_Same_Structure_Is_Reported_Once_And_Still_Happens(bool comparer)
    {
        // R19.8
        var loads = new List<int>();
        var vm = new HostVM(_hub);
        var page = vm.Signal(1);
        vm.KeyedResource(new KeyedResourceOptions<PageKey, int>(() =>
        {
            _ = vm.N;
            return new PageKey(page.Value);
        }, (key, _) =>
        {
            loads.Add(key.Page);
            return Task.FromResult(key.Page);
        })
        {
            AutoLoad = true,
            Comparer = comparer ? new ByReference() : null,
        });
        vm.Construct();
        page.Value = 2;
        _reports.Should().BeEmpty("the first load and a key of another structure");
        page.Value = 1;
        vm.N = 1;
        vm.N = 2;
        loads.Should().Equal(1, 2, 1, 1, 1);
        _reports.Should().ContainSingle().Which.Should().StartWith("HostVM: a keyed resource reloaded ")
            .And.Contain(comparer ? "compares the nested values" : "SequenceEqualityComparer<TItem>");
    }

    [Fact]
    public void A_Load_That_Another_Rule_Starts_Too_Is_Not_Reported()
    {
        // R19.8: a cancelled load and an Error load again whatever the key is.
        var pending = new TaskCompletionSource<int>();
        var fails = true;
        var vm = new HostVM(_hub);
        var enabled = vm.Signal(true);
        var resource = vm.KeyedResource(new KeyedResourceOptions<PageKey, int>(() => new PageKey(1),
            (_, _) => fails ? Task.FromException<int>(new InvalidOperationException("offline")) : pending.Task)
        {
            AutoLoad = true,
            Enabled = () => enabled.Value,
        });
        vm.Construct();
        fails = false;
        enabled.Value = false;
        enabled.Value = true;
        resource.State.Status.Should().Be(AsyncResourceStatus.Loading, "the enable retried the Error");
        enabled.Value = false;
        enabled.Value = true;
        _reports.Should().BeEmpty();
        NativeSupport.Inline(() => pending.SetResult(1));
        enabled.Value = false;
        enabled.Value = true;
        _reports.Should().ContainSingle("only the key differs");
    }

    // ── R19.11 to R19.13 The switch, the sink and the scheduler ─────────────

    /// <summary>Commits each misuse of this file once, and returns the hub messages.</summary>
    private static List<string> Misuse(IMessageHub hub, Action later)
    {
        var names = hub.HubNames();
        var inactive = new Listing(hub) { Wide = true };
        later();
        var vm = new Listing(hub);
        ReactiveActivation.Activate(vm);
        later();
        vm.Add();
        _ = vm.TotalText;
        later();
        vm.Shout();
        _ = vm.Command(() => { }, () => vm.Wide = true).Allowed();
        _ = vm.ObservableState("Late", 0);
        vm.KeyedResource(new KeyedResourceOptions<PageKey, int>(() => new PageKey(vm.Wide ? 1 : 1), (_, _) => Task.FromResult(1))
        {
            AutoLoad = true,
        });
        vm.Construct();
        vm.Wide = true;
        later();
        var bound = new Shape(hub, new HostVM(hub, "source"));
        ReactiveActivation.Activate(bound);
        later();
        inactive.Wide.Should().BeTrue();
        return names;
    }

    [Fact]
    public void With_The_Switch_Off_Nothing_Is_Reported_Or_Scheduled_And_The_Announcements_Are_The_Same()
    {
        // R19.11, R19.13
        var on = Misuse(new MessageHub(), () => _scheduler.RunLater());
        _reports.Select(report => report.Split(' ', ':')[0]).Should().BeEquivalentTo(
            "Listing", "Listing.TotalText", "Listing.WidthText", "Listing", "Listing", "Listing", "Shape.Size", "Shape.Area");
        _reports.Clear();
        ReactiveGraph.ResetReports();
        ReactiveGraph.DevelopmentDiagnostics = false;
        var scheduled = _scheduler.Count;
        var off = Misuse(new MessageHub(), () => _scheduler.RunLater());
        off.Should().Equal(on);
        _reports.Should().BeEmpty();
        _scheduler.Count.Should().Be(scheduled);
    }

    [Fact]
    public void Without_An_Override_The_Switch_Of_The_Hub_Decides_For_Its_ViewModels()
    {
        // R19.11: the hub's own switch, and the DEBUG default for a hub that is no MessageHub.
        ReactiveGraph.DevelopmentDiagnostics = null;
        var scheduled = _scheduler.Count;
        Misuse(new MessageHub(false), () => _scheduler.RunLater());
        _reports.Should().BeEmpty();
        _scheduler.Count.Should().Be(scheduled);
        Misuse(new MessageHub(true), () => _scheduler.RunLater());
        _reports.Should().NotBeEmpty();
        _reports.Clear();
        ReactiveGraph.ResetReports();
        Misuse(new OtherHub(_hub), () => _scheduler.RunLater());
#if DEBUG
        _reports.Should().NotBeEmpty();
#else
        _reports.Should().BeEmpty();
#endif
    }

    /// <summary>A hub that is no <see cref="MessageHub"/>.</summary>
    private sealed class OtherHub(MessageHub inner) : IMessageHub
    {
        public IObservable<IMessage> Messages => inner.Messages;

        public void Send<T>(T message) where T : IMessage => inner.Send(message);
    }

    [Fact]
    public void A_Check_Whose_Switch_Went_Off_Meanwhile_Reports_Nothing()
    {
        // R19.11: the later task reads the switch again.
        var inactive = new Listing(_hub) { Wide = true };
        var vm = new Listing(_hub);
        ReactiveActivation.Activate(vm);
        vm.Add();
        _ = vm.TotalText;
        ReactiveActivation.Activate(new Shape(_hub, new HostVM(_hub, "source")));
        _scheduler.Count.Should().Be(1, "one task runs all the waiting checks");
        ReactiveGraph.DevelopmentDiagnostics = false;
        Later().Should().BeEmpty();
        inactive.Wide.Should().BeTrue();
    }

    [Fact]
    public void A_Failing_Handler_Changes_Nothing_And_ResetReports_Allows_The_Report_Again()
    {
        // R19.12
        ReactiveGraph.Report -= _reports.Add;
        ReactiveGraph.Report += Fail;
        ReactiveGraph.Report += _reports.Add;
        try
        {
            var vm = new Listing(_hub);
            vm.Invoking(listing => listing.Shout()).Should().NotThrow();
            vm.Shout();
            _reports.Should().ContainSingle();
            ReactiveGraph.ResetReports();
            vm.Shout();
            _reports.Should().HaveCount(2);
        }
        finally
        {
            ReactiveGraph.Report -= Fail;
        }

        static void Fail(string report) => throw new InvalidOperationException(report);
    }

    [Fact]
    public void Without_A_Handler_A_Report_Is_Not_An_Error()
    {
        ReactiveGraph.Report -= _reports.Add;
        new Listing(_hub).Invoking(vm => vm.Shout()).Should().NotThrow();
        _reports.Should().BeEmpty();
    }

    [Fact]
    public void On_The_Default_Scheduler_A_Later_Task_Waits()
    {
        // ADR-0480
        ReactiveGraph.DiagnosticsScheduler.Should().BeSameAs(_scheduler);
        ReactiveGraph.DiagnosticsScheduler = DefaultScheduler.Instance;
        // A task that an earlier test left on the default scheduler ends first.
        Thread.Sleep(500);
        using var reported = new ManualResetEventSlim();
        var clock = Stopwatch.StartNew();
        var waited = TimeSpan.Zero;
        ReactiveGraph.Report += Set;
        try
        {
            var vm = new Listing(_hub) { Wide = true };
            reported.Wait(Liveness.HangGuard).Should().BeTrue();
            waited.Should().BeGreaterThan(TimeSpan.FromMilliseconds(80));
            vm.Wide.Should().BeTrue();
        }
        finally
        {
            ReactiveGraph.Report -= Set;
        }

        void Set(string report)
        {
            waited = clock.Elapsed;
            reported.Set();
        }
    }
}
