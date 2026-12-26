using FluentAssertions;
using Microsoft.Reactive.Testing;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The threads of the reactive drain (R18.1 to R18.9), the wait of a diagnostics
/// task (R19.12) and a disposal while a hook runs on another thread (R13.4). Each
/// foreign call runs on a thread of its own, and every wait is bounded.
/// </summary>
[Collection("Reactive")]
public class ReactiveThreadingTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();
    private readonly List<string> _log = [];

    private void Log(string entry)
    {
        lock (_log) _log.Add(entry);
    }

    private string[] Logged()
    {
        lock (_log) return _log.ToArray();
    }

    private static void Wait(ManualResetEventSlim gate) => gate.Wait(Liveness.HangGuard).Should().BeTrue();

    private static void Until(Func<bool> condition) => SpinWait.SpinUntil(condition, Liveness.HangGuard).Should().BeTrue();

    /// <summary>The refused or accepted wait decisions of the calls made while it is open, by thread.</summary>
    private sealed class Decisions : IDisposable
    {
        private readonly List<(int Thread, bool Accepted)> _all = [];

        internal Decisions() => WaitForGraph.Shared.WaitDecidedForTesting += Add;

        internal bool[] Of(int thread)
        {
            lock (_all) return _all.Where(entry => entry.Thread == thread).Select(entry => entry.Accepted).ToArray();
        }

        private void Add(int thread, bool accepted)
        {
            lock (_all) _all.Add((thread, accepted));
        }

        public void Dispose() => WaitForGraph.Shared.WaitDecidedForTesting -= Add;
    }

    // ── Writes (R18.1, R18.2, R18.5) ────────────────────────────────────────

    [Fact]
    public void Writes_Of_Two_Threads_Settle_One_At_A_Time()
    {
        // R18.1, R18.5
        var vm = new HostVM(_hub);
        var b = vm.Computed("B", () => vm.N + 1);
        var active = 0;
        var overlaps = 0;
        var foreign = 0;
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != "B") return;
            if (Interlocked.Increment(ref active) > 1) Interlocked.Increment(ref overlaps);
            if (!ReactiveGraph.HoldsDrain) Interlocked.Increment(ref foreign);
            Interlocked.Decrement(ref active);
        };
        var before = vm.NodeOf(nameof(vm.N)).Version;
        ForeignCall Write(int start) => new(() =>
        {
            for (var value = start; value <= 20_000; value += 2) vm.N = value;
        });
        var calls = new[] { Write(1), Write(2) };
        foreach (var call in calls)
        {
            call.Join();
            call.Error.Should().BeNull();
        }
        vm.NodeOf(nameof(vm.N)).Version.Should().Be(before + 20_000);
        b.Value.Should().Be(vm.N + 1);
        (overlaps, foreign).Should().Be((0, 0));
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Foreign_Write_Waits_For_The_Drain_And_Then_Settles()
    {
        // R18.2
        var vm = new HostVM(_hub);
        var names = _hub.HubNames();
        ForeignCall? write = null;
        _hub.OnHub(vm, nameof(vm.N), () =>
        {
            if (write is not null) return;
            write = new ForeignCall(() => vm.N = 2);
            write.Waits().Should().BeTrue();
            WaitForGraph.Shared.WaitResourceForTesting(write.ThreadId).Should().BeSameAs(ReactiveGraph.DrainResource);
            vm.N.Should().Be(1);
        });
        vm.N = 1;
        write!.Join();
        vm.N.Should().Be(2);
        names.Should().Equal("host.N", "host.N");
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Refused_Write_Commits_At_Once_And_The_Holder_Settles_It(bool scope)
    {
        // R18.2: T holds the batch that the drainer D waits for, so T cannot wait for D.
        using var decisions = new Decisions();
        var other = new MessageHub();
        var vm = new HostVM(_hub);
        var b = vm.Computed("B", () => vm.N + 1);
        var name = vm.ObservableState("Title", "name");
        using var batching = new ManualResetEventSlim();
        using var waiting = new ManualResetEventSlim();
        var first = true;
        vm.PropertyChanged += (_, args) =>
        {
            Log($"{args.PropertyName}={vm.N}/{b.Peek()}");
            if (args.PropertyName != "B" || !first) return;
            first = false;
            other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
            Log("sent");
        };
        var batch = new ForeignCall(() => other.Batch(() =>
        {
            batching.Set();
            Wait(waiting);
            if (scope)
                vm.Change(() =>
                {
                    vm.N = 5;
                    vm.N = 2;
                    // A state that has its settled value again did not change (R6.5).
                    name.Value = "other";
                    name.Value = "name";
                });
            else
                vm.N = 2;
            Log($"committed {vm.N}/{b.Peek()}");
        }));
        Wait(batching);
        var drainer = new ForeignCall(() => vm.N = 1);
        drainer.Waits().Should().BeTrue();
        waiting.Set();
        batch.Join();
        drainer.Join();
        batch.Error.Should().BeNull();
        drainer.Error.Should().BeNull();
        decisions.Of(batch.ThreadId).Should().NotBeEmpty().And.OnlyContain(accepted => !accepted);
        Logged().Should().Equal("N=1/2", "B=1/2", "committed 2/3", "sent", "N=2/3", "B=2/3");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Foreign_Write_Waits_For_The_End_Of_A_Change_Scope()
    {
        // R18.1
        var vm = new HostVM(_hub);
        var values = new List<int>();
        _hub.OnHub(vm, nameof(vm.N), () => values.Add(vm.N));
        ForeignCall? write = null;
        vm.Change(() =>
        {
            vm.N = 1;
            write = new ForeignCall(() => vm.N = 2);
            write.Waits().Should().BeTrue();
            vm.N = 3;
        });
        write!.Join();
        values.Should().Equal(3, 2);
    }

    // ── Reads (R18.3, R18.4) ────────────────────────────────────────────────

    [Fact]
    public void A_Foreign_Read_Of_A_Dirty_Node_Stores_Nothing_And_The_Enclosing_Frame_Records_It()
    {
        // R18.4
        var vm = new HostVM(_hub);
        var extra = vm.Signal(false);
        var b = vm.Computed("B", () => vm.N + 1);
        var failing = vm.Computed("Failing", () => vm.N > 0 ? throw new InvalidOperationException("getter") : 0);
        Memo<int>? loop = null;
        loop = vm.Memo<int>(_ => vm.N > 0 ? loop!.Value : 0);
        ReactiveActivation.Activate(vm);
        _ = loop.Value;
        var node = (DerivedNode<int>)vm.NodeOf("B");
        var command = vm.Command(() => { }, () => b.Value > 1 || extra.Value);
        var raises = new RaiseCounter(command);
        vm.Change(() =>
        {
            vm.N = 5;
            var version = node.Version;
            var observers = node.Observers.Count;
            var read = new ForeignCall(() =>
            {
                Log($"{b.Value}");
                Log(NativeSupport.ThrownBy(() => _ = failing.Value)!.Message);
                Log(NativeSupport.ThrownBy(() => _ = loop.Value)!.GetType().Name);
                Log($"{command.Allowed()}");
            });
            read.Join();
            read.Error.Should().BeNull();
            (node.Value, node.Version).Should().Be((1, version));
            node.Sources.Select(source => source.Name).Should().Equal("B:invalidate", "N");
            node.Observers.Count.Should().Be(observers + 1, "the predicate read it");
            command.Tracked().Dependencies().Select(source => source.Name).Should().Equal("B");
        });
        Logged().Should().Equal("6", "getter", nameof(ReactiveCycleException), "True");
        raises.Count.Should().Be(1, "the settle of the scope changed what the predicate read");
        _ = command.Allowed();
        vm.N = 6;
        raises.Count.Should().Be(2);
    }

    [Fact]
    public void A_Getter_That_Waits_For_A_Foreign_Read_Finishes()
    {
        // R18.3: no VMx lock is held while a getter runs.
        var vm = new HostVM(_hub);
        var other = vm.Computed("Other", () => vm.N * 10);
        var b = vm.Computed("B", () =>
        {
            var read = new ForeignCall(() => Log($"{other.Value}"));
            read.Join();
            return vm.N;
        });
        ReactiveActivation.Activate(vm);
        vm.N = 1;
        b.Value.Should().Be(1);
        Logged().Should().Equal("0", "10");
    }

    [Fact]
    public void A_Commit_During_The_Evaluation_Of_Its_Reader_Is_Not_Lost()
    {
        // R18.2: the holder evaluates B from the old value while the refused write commits.
        var other = new MessageHub();
        var vm = new HostVM(_hub);
        using var batching = new ManualResetEventSlim();
        using var waiting = new ManualResetEventSlim();
        var send = false;
        var b = vm.Computed("B", () =>
        {
            var n = vm.N;
            if (send)
            {
                send = false;
                other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
            }
            return n + 1;
        });
        ReactiveActivation.Activate(vm);
        send = true;
        var batch = new ForeignCall(() => other.Batch(() =>
        {
            batching.Set();
            Wait(waiting);
            vm.N = 2;
        }));
        Wait(batching);
        var names = vm.LocalComputedNames();
        var drainer = new ForeignCall(() => vm.N = 1);
        drainer.Waits().Should().BeTrue();
        waiting.Set();
        batch.Join();
        drainer.Join();
        (vm.N, b.Value).Should().Be((2, 3));
        names.Should().Equal(["N", "B", "N"], "the first settle evaluated B again with the new value");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void What_Another_Thread_Appended_During_A_Read_Is_Delivered_When_The_Read_Returns(bool predicate)
    {
        // R18.2: the read holds the drain, and no write follows it.
        var other = new MessageHub();
        var vm = new HostVM(_hub);
        using var batching = new ManualResetEventSlim();
        using var waiting = new ManualResetEventSlim();
        var memo = vm.Memo<int>(_ =>
        {
            other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
            return 1;
        });
        var command = vm.Command(() => { }, () => memo.Value == 1);
        var names = vm.LocalComputedNames();
        var batch = new ForeignCall(() => other.Batch(() =>
        {
            batching.Set();
            Wait(waiting);
            vm.N = 1;
        }));
        Wait(batching);
        var read = new ForeignCall(() =>
        {
            if (predicate) command.Allowed();
            else _ = memo.Value;
        });
        read.Waits().Should().BeTrue();
        waiting.Set();
        batch.Join();
        read.Join();
        names.Should().Equal("N");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    // ── Sends (R18.7, R18.8) ────────────────────────────────────────────────

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Foreign_Send_Follows_The_Queued_Announcements_Of_Its_ViewModel(bool refused)
    {
        // R18.8, R9.8
        using var decisions = new Decisions();
        var other = new MessageHub();
        var u = new HostVM(_hub, "u");
        var v = new MixedVM(_hub, "v");
        var names = _hub.HubNames();
        using var blocked = new ManualResetEventSlim();
        using var opened = new ManualResetEventSlim();
        using var batching = new ManualResetEventSlim();
        u.PropertyChanged += (_, _) =>
        {
            blocked.Set();
            if (refused) other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
            else Wait(opened);
        };
        ForeignCall? send = null;
        if (refused)
        {
            send = new ForeignCall(() => other.Batch(() =>
            {
                batching.Set();
                Wait(opened);
                v.Notify("Y");
            }));
            Wait(batching);
        }
        var scope = new ForeignCall(() => ReactiveGraph.Change(() =>
        {
            u.N = 1;
            v.N = 1;
        }));
        Wait(blocked);
        if (refused)
        {
            scope.Waits().Should().BeTrue();
        }
        else
        {
            send = new ForeignCall(() => v.Notify("Y"));
            send.Waits().Should().BeTrue();
        }
        opened.Set();
        send!.Join();
        scope.Join();
        send.Error.Should().BeNull();
        decisions.Of(send.ThreadId).Should().Equal(!refused);
        names.Where(name => name.StartsWith("v.", StringComparison.Ordinal)).Should().Equal("v.N", "v.Y");
    }

    [Fact]
    public void A_Continuation_That_A_Send_Inside_A_Getter_Resumes_Adds_No_Dependency()
    {
        // R18.7, R16.7
        using var reports = new StreamFedReports();
        var vm = new MixedVM(_hub, "v");
        var c = vm.Signal(1);
        var reads = 0;
        var source = new TaskCompletionSource<int>();
        _ = source.Task.ContinueWith(_ => reads = c.Value, CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously, TaskScheduler.Default);
        _hub.OnHub(vm, "Ping", () => source.TrySetResult(1));
        var reader = vm.Computed("Reader", () =>
        {
            vm.Ping();
            return vm.N;
        });
        NativeSupport.Inline(() => ReactiveActivation.Activate(vm));
        reads.Should().Be(1);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
        ReactiveGraph.Explain(vm, "Reader").Select(entry => entry.Name).Should().Equal("N");
        reader.Value.Should().Be(0);
    }

    // ── Diagnostics and members (R19.12, R18.9) ─────────────────────────────

    [Fact]
    public void A_Diagnostics_Task_Waits_For_The_Drain()
    {
        // R19.12, R18.1
        ReactiveGraph.DevelopmentDiagnostics = true;
        var scheduler = new TestScheduler();
        ReactiveGraph.DiagnosticsScheduler = scheduler;
        var vm = new HostVM(_hub);
        var evaluations = 0;
        var b = vm.Computed("B", () => Interlocked.Increment(ref evaluations));
        ReactiveActivation.Activate(vm);
        scheduler.AdvanceBy(1);
        _ = b.Value;
        ForeignCall? task = null;
        ReactiveGraph.Change(() =>
        {
            task = new ForeignCall(() => scheduler.AdvanceBy(1));
            task.Waits().Should().BeTrue();
            WaitForGraph.Shared.WaitResourceForTesting(task.ThreadId).Should().BeSameAs(ReactiveGraph.DrainResource);
            evaluations.Should().Be(1);
        });
        task!.Join();
        task.Error.Should().BeNull();
        evaluations.Should().Be(2);
        ReactiveGraph.ResetReports();
    }

    [Fact]
    public void A_Walk_Sees_A_Consistent_Member_List_While_Another_Thread_Disposes_Members()
    {
        // R18.9, R11.5
        var owner = new HostVM(_hub, "owner");
        var members = Enumerable.Range(0, 500).Select(index => owner.Member(new HostVM(_hub, $"m{index}"))).ToArray();
        var disposal = new ForeignCall(() =>
        {
            foreach (var member in members) member.Dispose();
        });
        for (var walk = 0; walk < 1_000; walk++)
            VMx.Tree.Tree.Walk(owner).ToArray().Should().OnlyHaveUniqueItems();
        disposal.Join();
        disposal.Error.Should().BeNull();
        owner.LifecycleMembers().Should().BeEmpty();
    }

    // ── A disposal while a hook runs on another thread (R13.4) ──────────────

    [Theory]
    [InlineData("construct")]
    [InlineData("destruct")]
    [InlineData("deferred")]
    public void A_Foreign_Disposal_Announces_Then_Publishes_Disposed_And_Finishes_After_The_Hook(string kind)
    {
        // R13.4: steps 1, 2, 4 and 5 at the call, then 3 and 6 to 9 after the hook. An
        // alive reaction has no cleanup in C#, so its stop is checked instead of a teardown entry.
        using var decisions = new Decisions();
        var deferred = kind == "deferred";
        var other = new MessageHub();
        using var inHook = new ManualResetEventSlim();
        using var endHook = new ManualResetEventSlim();
        using var announcing = new ManualResetEventSlim();
        using var announce = new ManualResetEventSlim();
        using var batching = new ManualResetEventSlim();
        using var dispose = new ManualResetEventSlim();
        var u = new HostVM(_hub, "u");
        var v = new HostVM(_hub, "v");
        var w = new Watch<int>(_hub, () => v.N, "w");
        var edges = (DerivedNode)w.NodeOf("Value");
        v.Member(new HostVM(_hub, "m"));
        v.Reaction(() => v.N, (_, _) => Log("alive"), new() { Alive = true });
        ReactiveActivation.Activate(v);
        v.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(v.N)) Log("announce");
        };
        _hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage { Status: ConstructionStatus.Disposed } status)
                Log(status.SenderName == "v" ? "Disposed" : "member");
        });
        u.PropertyChanged += (_, _) =>
        {
            announcing.Set();
            Wait(announce);
        };
        v.WhileDisposing = () => Log($"OnDispose:{edges.Sources.Count(node => node.Name == "N")}");
        v.OwnForAlias(new Teardown(() => Log($"own:{edges.Sources.Count(node => node.Name == "N")}")));
        void Hook()
        {
            inHook.Set();
            if (deferred) other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
            else Wait(endHook);
            Log("hook end");
        }

        ForeignCall disposal;
        if (deferred)
        {
            disposal = new ForeignCall(() => other.Batch(() =>
            {
                batching.Set();
                Wait(dispose);
                v.Dispose();
            }));
            Wait(batching);
        }
        else
        {
            disposal = null!;
        }
        if (kind == "destruct")
        {
            v.Construct();
            v.WhileDestructing = Hook;
        }
        else
        {
            v.WhileConstructing = Hook;
        }
        var lifecycle = new ForeignCall(kind == "destruct" ? v.Destruct : v.Construct);
        Wait(inHook);
        ForeignCall? scope = null;
        if (deferred)
        {
            lifecycle.Waits().Should().BeTrue();
            dispose.Set();
        }
        else
        {
            scope = new ForeignCall(() => ReactiveGraph.Change(() =>
            {
                u.N = 1;
                v.N = 1;
            }));
            Wait(announcing);
            disposal = new ForeignCall(v.Dispose);
            disposal.Waits().Should().BeTrue();
            v.ReactionsForTesting.Should().OnlyContain(reaction => !reaction.IsStarted);
            Logged().Should().BeEmpty();
            announce.Set();
            Until(() => Logged().Contains("Disposed"));
            endHook.Set();
        }
        disposal.Join();
        lifecycle.Join();
        scope?.Join();
        (disposal.Error, lifecycle.Error).Should().Be((null, null));
        if (deferred) decisions.Of(disposal.ThreadId).Should().Equal(false);
        string[] first = deferred ? [] : ["announce"];
        Logged().Should().Equal([.. first, "Disposed", "hook end", "member", "OnDispose:1", "own:0"]);
        v.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void An_Effect_That_Another_Thread_Stops_During_Its_Run_Has_Its_Cleanup_Run_Once()
    {
        // R12.3, R18.3: the teardown does not wait for the run.
        var vm = new HostVM(_hub);
        using var running = new ManualResetEventSlim();
        using var end = new ManualResetEventSlim();
        vm.Effect(() =>
        {
            var n = vm.N;
            if (n == 1)
            {
                running.Set();
                Wait(end);
            }
            return () => Log($"cleanup:{n}");
        });
        vm.Construct();
        var write = new ForeignCall(() => vm.N = 1);
        Wait(running);
        var stop = new ForeignCall(() => vm.ReactionsForTesting.Single().Remove());
        stop.Join();
        end.Set();
        write.Join();
        Logged().Should().Equal("cleanup:0", "cleanup:1");
        vm.ObserversOf(nameof(vm.N)).Should().Be(0);
        vm.ReactionsForTesting.Should().BeEmpty();
    }

    [Fact]
    public void An_Activation_That_Is_Refused_The_Drain_Is_Made_By_Its_Holder()
    {
        // R4.2, R18.1
        var other = new MessageHub();
        var vm = new HostVM(_hub);
        var late = new HostVM(_hub, "late");
        var b = late.Computed("B", () => late.N + 1);
        using var batching = new ManualResetEventSlim();
        using var waiting = new ManualResetEventSlim();
        vm.PropertyChanged += (_, _) => other.Send(PropertyChangedMessage<object>.Create(this, "test", "sent"));
        var batch = new ForeignCall(() => other.Batch(() =>
        {
            batching.Set();
            Wait(waiting);
            ReactiveActivation.Activate(late);
            Log($"{b.Value}");
        }));
        Wait(batching);
        var drainer = new ForeignCall(() => vm.N = 1);
        drainer.Waits().Should().BeTrue();
        waiting.Set();
        batch.Join();
        drainer.Join();
        batch.Error.Should().BeNull();
        late.IsActivated().Should().BeTrue();
        var names = late.LocalComputedNames();
        late.N = 1;
        names.Should().Equal("N", "B");
        Logged().Should().Equal("1");
    }
}
