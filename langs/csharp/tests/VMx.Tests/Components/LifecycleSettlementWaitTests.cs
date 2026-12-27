using System.Reactive.Concurrency;
using System.Reflection;
using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Lifecycle.ConstructionStatus;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Tests.Components;

/// <summary>
/// Lifecycle calls while a transition publishes its settled status (spec/02
/// §2.4). In that window a call on the delivering thread is refused. A call on
/// another thread waits until the transition ended, and the state it then finds
/// decides it. A wait that would close a wait-for cycle is refused. While the
/// hook or the child walk still runs, every call is refused at once (LIFE-008).
/// </summary>
public class LifecycleSettlementWaitTests
{
    private static readonly string[] Kinds = ["inline", "background", "deferred"];
    private static readonly ConstructionStatus[] ConstructStatuses = [Constructing, Constructed];
    private static readonly ConstructionStatus[] DestructStatuses = [Destructing, Destructed];

    private sealed record Marker(string SenderName) : IMessage
    {
        public object SenderObject => SenderName;
    }

    /// <summary>A VM whose transitions end inline, on the background, or after a child settles.</summary>
    private sealed class Subject
    {
        private readonly QueueDispatcher _dispatcher = new(collectErrors: true);
        private Action? _duringDelivery;

        internal Subject(string kind, Action? onConstruct = null)
        {
            if (kind == "deferred")
            {
                var child = Leaf("child", background: true, onConstruct);
                Vm = CompositeVM<IComponentVM>.Builder()
                    .Name("vm").Services(Hub, _dispatcher).Children(() => [child]).Build();
            }
            else
            {
                Vm = Leaf("vm", kind == "background", onConstruct);
            }
            Hub.Messages.Subscribe(Observe);
        }

        internal MessageHub Hub { get; } = new();
        internal ComponentVMBase Vm { get; }
        internal List<ConstructionStatus> Statuses { get; } = [];

        private ComponentVM Leaf(string name, bool background, Action? onConstruct) => ComponentVM.Builder()
            .Name(name).Services(Hub, _dispatcher).Background(background)
            .OnConstruct(() => onConstruct?.Invoke()).Build();

        private void Observe(IMessage message)
        {
            if (message is not IConstructionStatusChangedMessage change || !ReferenceEquals(change.SenderObject, Vm))
                return;
            Statuses.Add(change.Status);
            if (_duringDelivery is not { } action || change.Status is not (Constructed or Destructed)) return;
            _duringDelivery = null;
            action();
        }

        internal Action Call(string operation) => () => Start(operation).GetAwaiter().GetResult();

        private Task Start(string operation)
        {
            switch (operation)
            {
                case "construct": Vm.Construct(); return Task.CompletedTask;
                case "destruct": Vm.Destruct(); return Task.CompletedTask;
                case "reconstruct": Vm.Reconstruct(); return Task.CompletedTask;
                case "constructAsync": return Vm.ConstructAsync();
                case "destructAsync": return Vm.DestructAsync();
                default: return Vm.ReconstructAsync();
            }
        }

        /// <summary>Runs an operation to its end, and an action while its status is delivered.</summary>
        internal void Settle(string operation, Action? duringDelivery = null)
        {
            _duringDelivery = duringDelivery;
            Call(operation)();
            RunUntil(() => !Vm.HasInFlightLifecycleForTesting);
        }

        internal void Finish(ForeignCall call)
        {
            RunUntil(() => call.Returned && !Vm.HasInFlightLifecycleForTesting);
            call.Join();
        }

        // A walk that waited for the child settles on another thread.
        private void RunUntil(Func<bool> done) => SpinWait.SpinUntil(() =>
        {
            _dispatcher.RunAll();
            return done();
        }, HangGuard).Should().BeTrue();
    }

    public static TheoryData<string> AllKinds => [.. Kinds];

    private static TheoryData<string, string, string> ForEachKind(params (string SettlesBy, string Operation)[] cases)
    {
        var data = new TheoryData<string, string, string>();
        foreach (var kind in Kinds)
            foreach (var (settlesBy, operation) in cases)
                data.Add(kind, settlesBy, operation);
        return data;
    }

    // ── The delivering thread ────────────────────────────────────────────────

    public static TheoryData<string, string, string> RefusedReentrantCalls => ForEachKind(
        ("construct", "destruct"), ("construct", "reconstruct"), ("destruct", "construct"),
        ("construct", "destructAsync"), ("construct", "reconstructAsync"), ("destruct", "constructAsync"));

    [Theory]
    [MemberData(nameof(RefusedReentrantCalls))]
    public void A_Reentrant_Call_During_The_Settled_Delivery_Is_Refused(
        string kind, string settlesBy, string operation)
    {
        var subject = new Subject(kind);
        if (settlesBy == "destruct") subject.Settle("construct");
        Exception? error = null;

        subject.Settle(settlesBy, () => error = Record.Exception(subject.Call(operation)));

        error.Should().BeOfType<StatusTransitionException>();
        ConstructionStatus[] expected =
            settlesBy == "construct" ? ConstructStatuses : [.. ConstructStatuses, .. DestructStatuses];
        subject.Statuses.Should().Equal(expected);
        subject.Settle(operation.Replace("Async", "")); // The guard is clear once the call returned.
        subject.Statuses.Count.Should().BeGreaterThan(expected.Length);
    }

    [Theory]
    [MemberData(nameof(AllKinds))]
    public void A_Reentrant_Construct_During_The_Constructed_Delivery_Changes_Nothing(string kind)
    {
        var subject = new Subject(kind);

        subject.Settle("construct", () =>
        {
            subject.Vm.Construct();
            subject.Vm.ConstructAsync().IsCompletedSuccessfully.Should().BeTrue();
        });

        subject.Statuses.Should().Equal(ConstructStatuses);
    }

    // ── Another thread ───────────────────────────────────────────────────────

    public static TheoryData<string, string, string> WaitingCalls => ForEachKind(
        ("construct", "construct"), ("construct", "destruct"), ("construct", "reconstruct"),
        ("destruct", "construct"), ("destruct", "destruct"),
        ("construct", "constructAsync"), ("construct", "destructAsync"), ("construct", "reconstructAsync"),
        ("destruct", "constructAsync"), ("destruct", "destructAsync"));

    [Theory]
    [MemberData(nameof(WaitingCalls))]
    public void Another_Threads_Call_Waits_For_The_End_Of_The_Transition(
        string kind, string settlesBy, string operation)
    {
        var subject = new Subject(kind);
        if (settlesBy == "destruct") subject.Settle("construct");
        ForeignCall? call = null;
        var waited = false;
        var statusMeanwhile = Disposed;

        subject.Settle(settlesBy, () =>
        {
            call = new ForeignCall(subject.Call(operation));
            waited = call.Waits();
            statusMeanwhile = subject.Vm.Status;
        });
        var synchronous = operation.Replace("Async", "");
        subject.Finish(call!);

        waited.Should().BeTrue();
        statusMeanwhile.Should().Be(settlesBy == "construct" ? Constructed : Destructed);
        call!.Error.Should().BeNull();
        ConstructionStatus[] before =
            settlesBy == "construct" ? ConstructStatuses : [.. ConstructStatuses, .. DestructStatuses];
        ConstructionStatus[] published = synchronous == settlesBy ? [] : synchronous switch
        {
            "construct" => ConstructStatuses,
            "destruct" => DestructStatuses,
            _ => [.. DestructStatuses, .. ConstructStatuses],
        };
        subject.Statuses.Should().Equal([.. before, .. published]);
    }

    [Theory]
    [MemberData(nameof(AllKinds))]
    public void The_State_After_The_Wait_Refuses_An_Illegal_Call(string kind)
    {
        var subject = new Subject(kind);
        subject.Settle("construct");
        ForeignCall? call = null;
        var waited = false;

        subject.Settle("destruct", () =>
        {
            call = new ForeignCall(subject.Vm.Reconstruct);
            waited = call.Waits();
        });
        subject.Finish(call!);

        waited.Should().BeTrue();
        call!.Error.Should().BeOfType<StatusTransitionException>();
        subject.Statuses.Should().Equal([.. ConstructStatuses, .. DestructStatuses]);
    }

    [Theory]
    [MemberData(nameof(AllKinds))]
    public void Another_Thread_Can_Retry_After_A_Rollback(string kind)
    {
        var hookRuns = 0;
        var subject = new Subject(kind, () =>
        {
            if (++hookRuns == 1) throw new InvalidOperationException("first construct");
        });
        ForeignCall? call = null;
        var waited = false;

        var failure = Record.Exception(() => subject.Settle("construct", () =>
        {
            call = new ForeignCall(subject.Vm.Construct);
            waited = call.Waits();
        }));
        subject.Finish(call!);

        (failure is not null).Should().Be(kind == "inline", "only an inline construct has a caller to throw to");
        waited.Should().BeTrue();
        call!.Error.Should().BeNull();
        subject.Statuses.Should().Equal([Constructing, Destructed, .. ConstructStatuses]);
    }

    /// <summary>
    /// Runs work inline, and holds a failure until the test releases it before it
    /// leaves the schedule call.
    /// </summary>
    private sealed class InlineDispatcher(Action beforeThrow) : IDispatcher, IScheduler
    {
        public IScheduler Foreground => this;
        public IScheduler Background => this;
        public DateTimeOffset Now => DateTimeOffset.UtcNow;

        public IDisposable Schedule<TState>(TState state, Func<IScheduler, TState, IDisposable> action)
        {
            try
            {
                return action(this, state);
            }
            catch
            {
                beforeThrow();
                throw;
            }
        }

        public IDisposable Schedule<TState>(
            TState state, TimeSpan dueTime, Func<IScheduler, TState, IDisposable> action) => Schedule(state, action);

        public IDisposable Schedule<TState>(
            TState state, DateTimeOffset dueTime, Func<IScheduler, TState, IDisposable> action) => Schedule(state, action);
    }

    // The failure of a hook or an observer leaves the schedule call after the
    // failed transition ended. The waiting call has started the next transition
    // by then, and the handler of the failure must not end or roll back that one.
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Failure_That_An_Inline_Scheduler_Throws_Leaves_The_Next_Transition_Alone(bool hookFails)
    {
        using var nextHookRuns = new ManualResetEventSlim();
        using var failureHandled = new ManualResetEventSlim();
        var constructs = 0;
        var vm = ComponentVM.Builder().Name("vm")
            .Services(new MessageHub(), new InlineDispatcher(() => nextHookRuns.Wait(HangGuard).Should().BeTrue()))
            .Background(true)
            .OnConstruct(() =>
            {
                if (++constructs == 1 && hookFails) throw new InvalidOperationException("hook");
                if (constructs == 2) HoldNextHook();
            })
            .OnDestruct(HoldNextHook)
            .Build();
        void HoldNextHook()
        {
            nextHookRuns.Set();
            failureHandled.Wait(HangGuard).Should().BeTrue();
        }
        ForeignCall? call = null;
        vm.PropertyChanged += (_, change) =>
        {
            if (change.PropertyName != nameof(vm.Status) || vm.Status == Constructing || call is not null) return;
            call = new ForeignCall(hookFails ? vm.Construct : vm.Destruct);
            call.Waits().Should().BeTrue();
            if (!hookFails) throw new InvalidOperationException("observer");
        };

        var failure = Record.Exception(vm.Construct);
        var statusDuringNextHook = vm.Status;
        failureHandled.Set();
        call!.Join();

        failure.Should().BeOfType<InvalidOperationException>();
        call.Error.Should().BeNull();
        statusDuringNextHook.Should().Be(hookFails ? Constructing : Destructing);
        vm.Status.Should().Be(hookFails ? Constructed : Destructed);
    }

    // The walk of the parent resumes on another thread than the one that ends
    // the child's transition, so the waiting call can destruct the child first.
    // The walk uses the status at which the child settled.
    [Fact]
    public void A_Parent_That_Joined_The_Transition_Does_Not_Fail_For_The_Waiting_Call()
    {
        for (var round = 0; round < 50; round++)
        {
            var hub = new MessageHub();
            var dispatcher = new QueueDispatcher();
            var child = ComponentVM.Builder().Name("child").Services(hub, dispatcher).Background(true).Build();
            var parent = CompositeVM<IComponentVM>.Builder()
                .Name("parent").Services(hub, dispatcher).Children(() => [child]).Build();
            ForeignCall? call = null;
            using var observer = hub.Messages.Subscribe(message =>
            {
                if (message is not IConstructionStatusChangedMessage { Status: Constructed } change ||
                    !ReferenceEquals(change.SenderObject, child))
                    return;
                call = new ForeignCall(child.Destruct);
                call.Waits().Should().BeTrue();
            });

            parent.Construct();
            dispatcher.RunAll();
            call!.Join();
            dispatcher.RunAll();
            SpinWait.SpinUntil(() => !parent.HasInFlightLifecycleForTesting, HangGuard).Should().BeTrue();

            call.Error.Should().BeNull();
            child.Status.Should().Be(Destructed);
            parent.Status.Should().Be(Constructed);
        }
    }

    [Fact]
    public void Another_Threads_Walk_Waits_For_A_Child_That_Publishes_Its_Settled_Status()
    {
        // On its own hub, the parent publishes while the child's hub delivers.
        var childHub = new MessageHub();
        var child = ComponentVM.Builder().Name("child").Services(childHub, NullDispatcher.Instance).Build();
        var parent = CompositeVM<IComponentVM>.Builder()
            .Name("parent").Services(new MessageHub(), NullDispatcher.Instance).Children(() => [child]).Build();
        parent.Construct();
        child.Destruct();
        ForeignCall? call = null;
        var waited = false;
        using var observer = childHub.Messages.Subscribe(message =>
        {
            if (message is not IConstructionStatusChangedMessage { Status: Constructed }) return;
            call = new ForeignCall(parent.Destruct);
            waited = call.Waits();
        });

        child.Construct();
        call!.Join();

        waited.Should().BeTrue();
        call.Error.Should().BeNull();
        child.Status.Should().Be(Destructed);
        parent.Status.Should().Be(Destructed);
    }

    // ── A transition that still runs ─────────────────────────────────────────

    public static TheoryData<string, string, string> CallsWhileTheTransitionRuns => ForEachKind(
        ("construct", "construct"), ("construct", "destruct"), ("construct", "reconstruct"));

    [Theory]
    [MemberData(nameof(CallsWhileTheTransitionRuns))]
    public void Another_Threads_Call_Is_Refused_At_Once_While_The_Transition_Runs(
        string kind, string settlesBy, string operation)
    {
        Subject subject = null!;
        ForeignCall? call = null;
        var waited = true;
        // The hook of the VM, or for "deferred" the hook of the child it waits for.
        subject = new Subject(kind, () =>
        {
            call = new ForeignCall(subject.Call(operation));
            waited = call.Waits();
            call.Join();
        });

        subject.Settle(settlesBy);

        waited.Should().BeFalse();
        call!.Error.Should().BeOfType<StatusTransitionException>();
        subject.Statuses.Should().Equal(ConstructStatuses);
    }

    [Theory]
    [MemberData(nameof(AllKinds))]
    public void Another_Threads_Construct_Is_Refused_At_Once_Between_The_Reconstruct_Phases(string kind)
    {
        var subject = new Subject(kind);
        subject.Settle("construct");
        ForeignCall? call = null;
        var waited = true;

        subject.Settle("reconstruct", () =>
        {
            call = new ForeignCall(subject.Vm.Construct);
            waited = call.Waits();
            call.Join();
        });

        waited.Should().BeFalse();
        call!.Error.Should().BeOfType<StatusTransitionException>();
        subject.Statuses.Should().Equal([.. ConstructStatuses, .. DestructStatuses, .. ConstructStatuses]);
    }

    // ── Wait-for cycles ──────────────────────────────────────────────────────

    public static TheoryData<string, bool> CycleOrders
    {
        get
        {
            var data = new TheoryData<string, bool>();
            foreach (var kind in Kinds)
            {
                data.Add(kind, false);
                data.Add(kind, true);
            }
            return data;
        }
    }

    private static void UntilWaiting(int thread) => SpinWait.SpinUntil(
        () => WaitForGraph.Shared.IsWaitingForTesting(thread), HangGuard).Should().BeTrue();

    // The delivering thread sends on a hub that the calling thread drains.
    // When the send waits first, the call is refused. When the call waits
    // first, the send is refused and queues its message for the calling
    // thread's drain.
    [Theory]
    [MemberData(nameof(CycleOrders))]
    public void A_Wait_That_Closes_A_Cycle_Is_Refused(string kind, bool callWaitsFirst)
    {
        var subject = new Subject(kind);
        var otherHub = new MessageHub();
        var delivering = 0;
        using var draining = new ManualResetEventSlim();
        var pings = 0;
        Exception? refusal = null;
        ForeignCall? call = null;
        using var observer = otherHub.Messages.Subscribe(message =>
        {
            if (message is not Marker marker) return;
            if (marker.SenderName == "ping")
            {
                Interlocked.Increment(ref pings);
                return;
            }
            draining.Set();
            if (!callWaitsFirst) UntilWaiting(Volatile.Read(ref delivering));
            refusal = Record.Exception(subject.Vm.Destruct);
        });

        subject.Settle("construct", () =>
        {
            Volatile.Write(ref delivering, Environment.CurrentManagedThreadId);
            call = new ForeignCall(() => otherHub.Send(new Marker("call")));
            draining.Wait(HangGuard).Should().BeTrue();
            if (callWaitsFirst) call.Waits().Should().BeTrue();
            otherHub.Send(new Marker("ping"));
        });
        subject.Finish(call!);

        call!.Error.Should().BeNull();
        pings.Should().Be(1);
        if (callWaitsFirst)
        {
            refusal.Should().BeNull();
            subject.Statuses.Should().Equal([.. ConstructStatuses, .. DestructStatuses]);
        }
        else
        {
            refusal.Should().BeOfType<StatusTransitionException>();
            subject.Statuses.Should().Equal(ConstructStatuses);
        }
    }

    /// <summary>
    /// Thread D delivers the Constructed that thread T commits. D drains the
    /// VM's deliveries before T starts. T commits Constructed and is held
    /// before it waits for D. An action then runs on D inside the delivery of
    /// Constructed. T goes on once <see cref="ReleaseT"/> is set.
    /// </summary>
    private sealed class DeliveredElsewhere : IDisposable
    {
        private const BindingFlags Private = BindingFlags.Instance | BindingFlags.NonPublic;
        private readonly ManualResetEventSlim _committed = new();
        private readonly MessageHub _hub = new();

        internal DeliveredElsewhere(Action deliver)
        {
            Vm = ComponentVM.Builder().Name("vm").Services(_hub, NullDispatcher.Instance).Build();
            Vm.AfterStatusCommittedForTesting = () =>
            {
                if (Vm.Status != Constructed || _committed.IsSet) return;
                _committed.Set();
                ReleaseT.Wait(HangGuard).Should().BeTrue();
            };
            _hub.Messages.Subscribe(message =>
            {
                if (message is not IConstructionStatusChangedMessage change) return;
                // Keeps D the drainer until T committed Constructed.
                if (change.Status == Constructing) Drain(() => _committed.Wait(HangGuard).Should().BeTrue());
                else if (change.Status == Constructed) deliver();
            });
        }

        internal ComponentVMBase Vm { get; }
        internal ManualResetEventSlim ReleaseT { get; } = new();

        private void Drain(Action action)
        {
            var type = typeof(ComponentVMBase);
            var gate = type.GetField("_gate", Private)!.GetValue(Vm)!;
            object?[] queued = [action, null];
            object? delivery;
            lock (gate) delivery = type.GetMethod("QueueLifecycleDeliveryLocked", Private)!.Invoke(Vm, queued);
            type.GetMethod("DrainAndThrow", Private)!.Invoke(Vm, [delivery, queued[1]]);
        }

        /// <summary>Starts D and T, and returns their calls.</summary>
        internal (ForeignCall Drainer, ForeignCall Constructor) Run()
        {
            using var draining = new ManualResetEventSlim();
            var constructor = 0;
            var drainer = new ForeignCall(() => Drain(() =>
            {
                draining.Set();
                SpinWait.SpinUntil(() => Volatile.Read(ref constructor) != 0, HangGuard).Should().BeTrue();
                UntilWaiting(Volatile.Read(ref constructor));
            }));
            // T must find D as the drainer.
            draining.Wait(HangGuard).Should().BeTrue();
            var call = new ForeignCall(Vm.Construct);
            Volatile.Write(ref constructor, call.ThreadId);
            return (drainer, call);
        }

        public void Dispose()
        {
            _committed.Dispose();
            ReleaseT.Dispose();
        }
    }

    [Fact]
    public void The_Delivering_Thread_Is_Refused_Before_The_Committing_Thread_Waits()
    {
        Exception? error = null;
        DeliveredElsewhere scenario = null!;
        using (scenario = new DeliveredElsewhere(() =>
        {
            error = Record.Exception(scenario.Vm.Destruct);
            scenario.ReleaseT.Set();
        }))
        {
            var (drainer, constructor) = scenario.Run();
            foreach (var call in new[] { drainer, constructor })
            {
                call.Join();
                call.Error.Should().BeNull();
            }

            error.Should().BeOfType<StatusTransitionException>();
            scenario.Vm.Status.Should().Be(Constructed);
        }
    }

    // D waits for W's hub drain, W waits for T, and T's wait for D is refused.
    // T then ends the transition and wakes W itself. A wake that T queued for
    // D would never run.
    [Fact]
    public void A_Waiting_Call_Wakes_While_The_Delivering_Thread_Waits_For_Its_Thread()
    {
        var otherHub = new MessageHub();
        ForeignCall? waiting = null;
        using var callWaits = new ManualResetEventSlim();
        DeliveredElsewhere scenario = null!;
        using var observer = otherHub.Messages.Subscribe(message =>
        {
            if (message is Marker { SenderName: "call" }) scenario.Vm.Destruct();
        });
        using (scenario = new DeliveredElsewhere(() =>
        {
            waiting = new ForeignCall(() => otherHub.Send(new Marker("call")));
            waiting.Waits().Should().BeTrue();
            callWaits.Set();
            otherHub.Send(new Marker("ping"));
        }))
        {
            var (drainer, constructor) = scenario.Run();
            callWaits.Wait(HangGuard).Should().BeTrue();
            UntilWaiting(drainer.ThreadId);
            scenario.ReleaseT.Set();
            foreach (var call in new[] { constructor, waiting!, drainer })
            {
                call.Join();
                call.Error.Should().BeNull();
            }

            scenario.Vm.Status.Should().Be(Destructed);
        }
    }
}
