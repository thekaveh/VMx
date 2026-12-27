using System.Reactive;
using System.Reactive.Subjects;
using System.Windows.Input;
using FluentAssertions;
using VMx.Commands;
using VMx.Components;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Tracked command predicates and the helpers that create and own a command
/// (R10.1 to R10.9): the cases of the prototype's <c>commands</c> file, the
/// R10.7 and R19.6 cases of <c>fix-r1</c>, the R10.2 and R15.2 cases of
/// <c>fix-r2</c>, K1 to K3 of <c>attack-r1-commands</c>, and C1 and CC3 of the
/// cycle files, which close their cycle through a predicate. The combinators
/// are in <see cref="ReactiveCommandCombinatorTests"/>.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveCommandTests : TrackedCommandTests
{
    private readonly MessageHub _hub = new();

    // ── Tracked predicates (R10.2 to R10.4) ─────────────────────────────────

    [Fact]
    public void A_Command_Raises_Once_Per_Changing_Settle_And_The_Settle_Does_Not_Evaluate_The_Predicate()
    {
        // R10.2, R10.3, spec/04 §4: for a command built by the helper and by the builder.
        var calls = 0;
        var editor = new EditorVM(_hub);
        bool Allows()
        {
            calls++;
            return editor.Text.Length > 0 && !editor.Locked;
        }

        foreach (var command in new[]
                 {
                     editor.Command(() => { }, Allows),
                     RelayCommand.Builder().Predicate(Allows).Build(),
                 })
        {
            editor.Text = "";
            editor.Locked = false;
            var counter = new RaiseCounter(command);
            command.Allowed().Should().BeFalse();
            var evaluated = calls;

            editor.Change(() =>
            {
                editor.Text = "x";
                editor.Locked = true;
            });
            counter.Count.Should().Be(1);
            calls.Should().Be(evaluated);
            editor.Locked = false;
            counter.Count.Should().Be(1, "the raise cleared the set");

            command.Allowed().Should().BeTrue();
            editor.Text = "xy";
            counter.Count.Should().Be(2);
        }
    }

    [Fact]
    public void A_Write_Outside_The_Set_And_A_Change_That_Changes_Back_Raise_Nothing()
    {
        // R7.2, R10.3.
        var editor = new EditorVM(_hub) { Text = "x" };
        editor.Save.Allowed().Should().BeTrue();
        var counter = new RaiseCounter(editor.Save);

        editor.Note = "outside the set";
        editor.Change(() =>
        {
            editor.Locked = true;
            editor.Locked = false;
        });
        counter.Count.Should().Be(0);
    }

    [Fact]
    public void A_Throwing_Predicate_Reads_False_And_Keeps_The_Reads_Before_The_Throw()
    {
        // R10.4, R16.4.
        var editor = new EditorVM(_hub) { Locked = true };
        var counter = new RaiseCounter(editor.Throwing);
        editor.Throwing.Allowed().Should().BeFalse();

        editor.Text = "go";
        counter.Count.Should().Be(0, "the predicate did not read Text before it threw");
        editor.Locked = false;
        counter.Count.Should().Be(1);
        editor.Throwing.Allowed().Should().BeTrue();
    }

    [Fact]
    public void A_Parameterized_Command_Keeps_The_Union_Of_Its_Reads_Since_Its_Last_Raise()
    {
        // R10.2, R10.3.
        var editor = new EditorVM(_hub);
        var counter = new RaiseCounter(editor.Pick);
        editor.Pick.CanExecute("a").Should().BeFalse();
        editor.Pick.CanExecute("b").Should().BeTrue();

        editor.Text = "z";
        counter.Count.Should().Be(1, "the earlier evaluation read Text");
        editor.Locked = true;
        counter.Count.Should().Be(1, "the raise cleared the whole union");

        editor.Pick.CanExecute("a").Should().BeTrue();
        editor.Pick.CanExecute("b").Should().BeFalse();
        editor.Pick.Tracking.Dependencies().Should().HaveCount(2);
        editor.Text = "";
        counter.Count.Should().Be(2);
    }

    [Fact]
    public void The_Union_Over_Many_Rows_Grows_Linearly()
    {
        // R10.2 (K3).
        const int count = 8_000;
        var rows = Enumerable.Range(0, count).Select(index => new GateVM(_hub, $"row{index}")).ToArray();
        var remove = new EditorVM(_hub).CommandOf<GateVM>(_ => { }, row => row.Open);

        foreach (var row in rows) remove.CanExecute(row).Should().BeTrue();
        foreach (var row in rows) remove.CanExecute(row).Should().BeTrue();

        remove.Tracking.Dependencies().Should().HaveCount(count);
        remove.Tracking.Frame(owner: null)!.UnionChecks.Should().BeLessThanOrEqualTo(32 * count);
    }

    [Fact]
    public void A_Disposed_Command_Raises_Nothing_More_And_Keeps_No_Edge()
    {
        // R10.9 (fix-r2 "a command built directly with the VMx builder").
        var gate = new GateVM(_hub);
        var command = RelayCommand.Builder().Predicate(() => gate.Open).Build();
        var counter = new RaiseCounter(command);
        command.Allowed().Should().BeTrue();
        gate.Observers.Should().Be(1);

        command.Dispose();
        counter.Count.Should().Be(1, "the final notification");
        gate.Observers.Should().Be(0);
        gate.Open = false;
        counter.Count.Should().Be(1);
        command.Allowed().Should().BeFalse();
        NativeNodes.HasTable(command.Tracking).Should().BeFalse("a disposed command makes no node");
    }

    [Fact]
    public void A_Predicate_That_Disposes_Its_Command_Keeps_No_Edge()
    {
        // R10.9: the frame is released during its own run (CMDD-013).
        var gate = new GateVM(_hub);
        RelayCommand? command = null;
        command = RelayCommand.Builder().Predicate(() =>
        {
            var open = gate.Open;
            command!.Dispose();
            return open;
        }).Build();

        command.Allowed().Should().BeFalse();
        gate.Observers.Should().Be(0);
    }

    [Fact]
    public void A_Predicate_That_Writes_Reads_False_And_Applies_Nothing()
    {
        // R16.7 (the fix-r1 R19.6 case).
        var gate = new GateVM(_hub);
        var command = gate.Command(() => { }, () =>
        {
            gate.Open = false;
            return true;
        });

        command.Allowed().Should().BeFalse();
        gate.Open.Should().BeTrue();
    }

    [Fact]
    public void A_Reason_Function_Is_Tracked_With_Its_Predicate()
    {
        // R10.2, ADR-0330: a change of an input that only the reason function read raises once.
        var gate = new GateVM(_hub);
        var reasonGate = new GateVM(_hub, "reason");
        string? Reason() => reasonGate.Open ? null : "closed";
        var relay = RelayCommand.Builder().Predicate(() => gate.Open).BlockedReason(Reason).Build();
        var commands = new ICommand[]
        {
            relay,
            RelayCommand<int>.Builder().BlockedReason(_ => Reason()).Build(),
            AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).BlockedReason(Reason).Build(),
            relay.WrapWith(),
        };
        var counters = commands.Select(command => new RaiseCounter(command)).ToArray();
        foreach (var command in commands) command.CanExecute(1).Should().BeTrue();

        reasonGate.Open = false;
        counters.Select(counter => counter.Count).Should().Equal(1, 1, 1, 1);
        commands.OfType<IReasonedCommand>().Select(command => command.BlockedReason(1))
            .Should().OnlyContain(reason => reason == "closed");
    }

    [Fact]
    public void A_Cycle_Through_A_Predicate_Fails_The_Computed_Instead_Of_Reading_False()
    {
        // R16.8 (C1): the predicate swallows the cycle error, and the computed still fails with it.
        RelayCommand? share = null;
        var gate = new GateVM(_hub);
        var shows = new Watch<bool>(_hub, () => share!.Allowed());
        share = gate.Command(() => { }, () => gate.Open && shows.Value);

        shows.Invoking(watch => watch.Value).Should().Throw<ReactiveCycleException>();
    }

    [Fact]
    public void A_Cycle_Through_A_Parameterized_Predicate_Recovers_When_It_Opens()
    {
        // R16.8 (CC3).
        var locked = new GateVM(_hub, "locked") { Open = false };
        var looped = new GateVM(_hub, "looped") { Open = false };
        Watch<bool>? canRemove = null;
        var remove = RelayCommand<string>.Builder()
            .Predicate(_ => !locked.Open && (!looped.Open || canRemove!.Value)).Build();
        canRemove = new Watch<bool>(_hub, () => remove.CanExecute("row"));
        canRemove.Value.Should().BeTrue();

        // The announcement handler of the watch reads the failed value, so it is silenced here.
        using (new StreamFedReports()) NativeSupport.ThrownBy(() => looped.Open = true).Should().BeOfType<ReactiveCycleException>();
        canRemove.Invoking(watch => watch.Value).Should().Throw<ReactiveCycleException>();
        looped.Open = false;
        canRemove.Value.Should().BeTrue();
        canRemove.Announced.Should().Equal(true);
        locked.Open = true;
        canRemove.Value.Should().BeFalse();
    }

    [Fact]
    public void A_Node_That_A_Predicate_Read_Does_Not_Keep_A_Dropped_Command_Alive()
    {
        // R17.3: the frame refers to its command weakly.
        var gate = new GateVM(_hub);
        var dropped = Drop(gate);
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();

        dropped.IsAlive.Should().BeFalse();
        gate.Open = false;
        gate.Observers.Should().Be(0, "the raise cleared the set of the dropped command");
    }

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static WeakReference Drop(GateVM gate)
    {
        var command = RelayCommand.Builder().Predicate(() => gate.Open).Build();
        command.Allowed().Should().BeTrue();
        return new WeakReference(command);
    }

    // ── The raise node (R10.7, R15.1, R15.2) ────────────────────────────────

    [Fact]
    public void A_Computed_That_Calls_CanExecute_Depends_On_The_Nodes_That_The_Predicate_Read()
    {
        // R10.2, R10.7: the write's own settle announces the computed, before the raise.
        var editor = new EditorVM(_hub);
        var log = new List<string>();
        var visible = new Watch<bool>(_hub, () => editor.Save.Allowed());
        visible.PropertyChanged += (_, _) => log.Add("announced");
        editor.Save.CanExecuteChanged += (_, _) => log.Add("raise");

        editor.Text = "a";
        log.Should().Equal("announced", "raise");
        visible.Announced.Should().Equal(true);
    }

    [Fact]
    public void A_Computed_Follows_The_Raises_Of_A_Built_In_Command_Of_Another_ViewModel()
    {
        // R10.7, R10.10 (fix-r1).
        var list = NativeSupport.List(_hub);
        var row = NativeSupport.Row(_hub, "row");
        list.Add(row);
        var canPick = new Watch<bool>(_hub, () => row.SelectCommand.Allowed());
        canPick.Value.Should().BeFalse();

        list.Construct();
        canPick.Announced.Should().Equal(true);
    }

    [Fact]
    public void A_Computed_Follows_The_Trigger_And_Imperative_Raises_For_An_Input_Outside_The_Graph()
    {
        // R10.6, R10.7 (fix-r1).
        using var trigger = new Subject<Unit>();
        var ready = false;
        var owner = new EditorVM(_hub);
        var command = owner.Command(() => { }, () => ready, new CommandOptions { Triggers = [trigger] });
        var visible = new Watch<bool>(_hub, () => command.Allowed());

        ready = true;
        command.RaiseCanExecuteChanged();
        visible.Announced.Should().Equal(true);
        ready = false;
        trigger.OnNext(Unit.Default);
        visible.Announced.Should().Equal(true, false);
    }

    [Fact]
    public void A_Raise_Commits_Before_Its_Delivery_So_A_Handler_That_Subscribed_First_Reads_Fresh()
    {
        // R10.7, R15.2 (fix-r2).
        var ready = false;
        var command = RelayCommand.Builder().Predicate(() => ready).Build();
        Watch<bool>? visible = null;
        var seen = new List<bool>();
        command.CanExecuteChanged += (_, _) => seen.Add(visible!.Value);
        visible = new Watch<bool>(_hub, () => command.Allowed());

        ready = true;
        command.RaiseCanExecuteChanged();
        seen.Should().Equal(true);
        visible.Announced.Should().Equal(true);
    }

    [Fact]
    public void A_Raise_Holds_The_Drain_Until_Every_Handler_Ran()
    {
        // R15.2: a write that a handler makes is announced after the raise.
        var log = new List<string>();
        var other = new SourceVM(_hub, "other");
        _hub.Messages.Subscribe(_ => log.Add("other"));
        var command = RelayCommand.Builder().Build();
        command.CanExecuteChanged += (_, _) => other.N++;
        command.CanExecuteChanged += (_, _) => log.Add("second handler");

        command.RaiseCanExecuteChanged();
        log.Should().Equal("second handler", "other");
    }

    [Fact]
    public void A_Computed_Over_BlockedReason_Follows_The_Command()
    {
        // R10.7 for BlockedReason() (ADR-0330 rule 6), for each command class.
        string? reason = null;
        var relay = RelayCommand.Builder().BlockedReason(() => reason).Build();
        var relayOf = RelayCommand<int>.Builder().BlockedReason(_ => reason).Build();
        var asynchronous = AsyncRelayCommand.Builder().BlockedReason(() => reason).Build();
        var wrapper = (IReasonedCommand)relay.WrapWith();
        var shown = new[]
        {
            new Watch<string?>(_hub, relay.BlockedReason),
            new Watch<string?>(_hub, () => relayOf.BlockedReason(1)),
            new Watch<string?>(_hub, asynchronous.BlockedReason),
            new Watch<string?>(_hub, () => wrapper.BlockedReason(null)),
        };

        reason = "busy";
        relay.RaiseCanExecuteChanged();
        relayOf.RaiseCanExecuteChanged();
        asynchronous.RaiseCanExecuteChanged();
        foreach (var watch in shown) watch.Announced.Should().Equal("busy");
    }

    [Fact]
    public void A_Raise_Inside_An_Evaluation_Delivers_Commits_Nothing_And_Is_Reported()
    {
        // R16.7: a computed that raises the command it reads does not evaluate itself again.
        using var reports = new StreamFedReports();
        var command = RelayCommand.Builder().Build();
        var counter = new RaiseCounter(command);
        var watch = new Watch<bool>(_hub, () =>
        {
            var allowed = command.Allowed();
            command.RaiseCanExecuteChanged();
            return allowed;
        });

        watch.Value.Should().BeTrue();
        watch.Evaluations.Should().Be(1);
        counter.Count.Should().Be(1);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void A_Failing_Observer_Of_A_Dependent_Fails_An_Imperative_Raise_But_Not_A_Trigger()
    {
        // R16.10, spec/03 §3.6: a trigger has no caller to reach.
        using var reports = new StreamFedReports();
        using var trigger = new Subject<Unit>();
        var command = RelayCommand.Builder().Triggers(trigger).Build();
        var ready = false;
        var visible = new Watch<bool>(_hub, () => command.Allowed() && ready);
        visible.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");

        ready = true;
        command.Invoking(raised => raised.RaiseCanExecuteChanged()).Should().Throw<InvalidOperationException>()
            .WithMessage("observer failed");
        ready = false;
        trigger.OnNext(Unit.Default);
        reports.Messages.Should().Equal("observer failed");
    }

    [Fact]
    public void With_The_Switch_Off_A_Command_Makes_No_Frame_And_No_Node()
    {
        // Proposal §7.1.
        ReactiveGraph.TrackedPredicates = false;
        var gate = new GateVM(_hub);
        var command = gate.Command(() => { }, () => gate.Open);
        var counter = new RaiseCounter(command);
        _ = new Watch<bool>(_hub, () => command.Allowed());
        command.Allowed().Should().BeTrue();

        gate.Open = false;
        counter.Count.Should().Be(0);
        gate.Observers.Should().Be(1, "only the computed reads the gate");
        NativeNodes.HasTable(command.Tracking).Should().BeFalse();
        ((IReactiveHost)gate).Registry!.CommandFrames().Should().BeEmpty();
        gate.Dispose();
        command.Allowed().Should().BeFalse("the helper still owns the command");
    }

    // ── The helpers and ownership (R10.1, R10.6, R10.9) ─────────────────────

    /// <summary>Both owners of helper commands, with their helpers (R3.8).</summary>
    private static IEnumerable<(IComponentVM Owner, Func<Action, Func<bool>?, CommandOptions?, RelayCommand> Relay,
        Func<Func<CancellationToken, Task>, AsyncCommandOptions?, AsyncRelayCommand> Async,
        Func<Func<string, bool>, RelayCommand<string>> RelayOf)> Owners(IMessageHub hub)
    {
        var editor = new EditorVM(hub);
        yield return (editor, editor.Command, (task, options) => editor.AsyncCommand(task, null, options),
            predicate => editor.CommandOf(_ => { }, predicate));
        var inner = new LabelVM(hub);
        var face = new FaceVM(inner);
        yield return (inner, face.Command, (task, options) => face.AsyncCommand(task, null, options),
            predicate => face.CommandOf(_ => { }, predicate));
    }

    [Fact]
    public void The_Disposal_Of_The_ViewModel_Disposes_Its_Commands()
    {
        // R10.1, R10.9, R3.8.
        foreach (var (owner, relay, asynchronous, relayOf) in Owners(_hub))
        {
            var frames = ((IReactiveHost)owner).EnsureRegistry().CommandFrames().Count;
            var ran = 0;
            var save = relay(() => ran++, () => true, null);
            var run = asynchronous(_ => Task.CompletedTask, null);
            var pick = relayOf(_ => true);
            save.Execute(null);
            ran.Should().Be(1);
            ((IReactiveHost)owner).Registry!.CommandFrames().Should().HaveCount(frames + 2, "a command without a predicate needs no frame");

            owner.Dispose();
            save.Allowed().Should().BeFalse();
            run.Allowed().Should().BeFalse();
            pick.CanExecute("a").Should().BeFalse();
            save.Execute(null);
            ran.Should().Be(1);
        }
    }

    [Fact]
    public async Task The_Helpers_Pass_The_Triggers_And_ThrowOnCancel_Through()
    {
        // R10.1, R3.8.
        foreach (var (_, relay, asynchronous, _) in Owners(_hub))
        {
            using var trigger = new Subject<Unit>();
            var counter = new RaiseCounter(relay(() => { }, null, new CommandOptions { Triggers = [trigger] }));
            trigger.OnNext(Unit.Default);
            counter.Count.Should().Be(1);

            var run = asynchronous(token => Task.Delay(Timeout.Infinite, token), new AsyncCommandOptions { ThrowOnCancel = true });
            var running = run.ExecuteAsync();
            run.IsExecuting.Should().BeTrue();
            run.Cancel();
            await running.Invoking(task => task).Should().ThrowAsync<OperationCanceledException>();
        }
    }

    [Fact]
    public void A_Helper_Inside_An_Evaluation_Frame_Throws_And_Creates_Nothing()
    {
        // R5.7, R16.7.
        var editor = new EditorVM(_hub);
        foreach (var call in new Action[]
                 {
                     () => editor.Command(() => { }),
                     () => editor.CommandOf<int>(_ => { }),
                     () => editor.AsyncCommand(_ => Task.CompletedTask),
                 })
        {
            var watch = new Watch<int>(_hub, () =>
            {
                call();
                return 0;
            });
            watch.Invoking(computed => computed.Value).Should().Throw<ReactiveWriteException>();
        }
    }

    [Fact]
    public void A_Task_Is_No_Change_Scope()
    {
        // R10.6: two writes in a task are two settles.
        var pair = new PairVM(_hub);
        var log = _hub.HubNames();
        ReactiveGraph.Activate(pair);
        var run = pair.Command(() =>
        {
            pair.A = 2;
            pair.B = "y";
        });

        run.Execute(null);
        log.Should().Equal("pair.A", "pair.Label", "pair.B", "pair.Label");
    }

    [Fact]
    public void A_Queued_Raise_Of_A_Helper_Command_Is_Dropped_When_Its_Owner_Publishes_Disposed()
    {
        // R9.2: an announcement that is queued before the raise disposes the owner.
        var gate = new GateVM(_hub);
        var door = new EditorVM(_hub, "door");
        var pass = door.Command(() => { }, () => gate.Open);
        var log = new List<string>();
        pass.Allowed().Should().BeTrue();
        pass.CanExecuteChanged += (_, _) => log.Add($"raise:{door.Status}");
        gate.PropertyChanged += (_, _) => door.Dispose();

        gate.Open = false;
        log.Should().Equal("raise:Disposed");

        // A change scope that writes the input and disposes the owner raises for the disposal only.
        var second = new EditorVM(_hub, "second");
        var other = second.Command(() => { }, () => gate.Open);
        var counter = new RaiseCounter(other);
        _ = other.Allowed();
        ReactiveGraph.Change(() =>
        {
            gate.Open = true;
            second.Dispose();
            counter.Count.Should().Be(1, "the disposal raise");
        });
        counter.Count.Should().Be(1);
    }

    [Fact]
    public void An_Overflow_Names_The_Command()
    {
        // R9.6.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var gate = new GateVM(_hub);
        var pass = gate.Command(() => { }, () => gate.Open);
        pass.CanExecuteChanged += (_, _) =>
        {
            _ = pass.Allowed();
            gate.Open = !gate.Open;
        };
        _ = pass.Allowed();

        gate.Invoking(vm => vm.Open = false).Should().Throw<ReactiveOverflowException>()
            .WithMessage("*GateVM(gate):command#*");

        var ownerless = RelayCommand.Builder().Predicate(() => gate.Open).Build();
        ownerless.CanExecuteChanged += (_, _) =>
        {
            _ = ownerless.Allowed();
            gate.Open = !gate.Open;
        };
        _ = ownerless.Allowed();
        gate.Invoking(vm => vm.Open = !vm.Open).Should().Throw<ReactiveOverflowException>()
            .WithMessage("*RelayCommand:command#*");
    }

    // ── Across view-models (K1, K2) ─────────────────────────────────────────

    [Fact]
    public void A_Predicate_Over_Another_ViewModel_Raises_Nothing_After_That_ViewModel_Is_Disposed()
    {
        // R5.6, R10.3 (K1).
        using var reports = new StreamFedReports();
        var gate = new GateVM(_hub);
        var pass = new EditorVM(_hub).Command(() => { }, () => gate.Open);
        var counter = new RaiseCounter(pass, () => _ = pass.Allowed());
        pass.Allowed().Should().BeTrue();
        gate.Open = false;
        gate.Open = true;
        counter.Count.Should().Be(2);

        gate.Dispose();
        gate.Open = false;
        counter.Count.Should().Be(2);
        pass.Allowed().Should().BeTrue("the last value of the disposed gate");
        pass.Tracking.Dependencies().Should().BeEmpty();
        reports.Errors.Should().BeEmpty();
    }

    [Fact]
    public void An_Async_Command_Tracks_At_Its_Admission_And_Rearms_After_Its_Completion()
    {
        // R10.2, R10.5 (K2).
        var gate = new GateVM(_hub);
        var run = new TaskCompletionSource<bool>();
        var start = new EditorVM(_hub).AsyncCommand(_ => run.Task, () => gate.Open);
        var counter = new RaiseCounter(start, () => _ = start.Allowed());

        var done = start.ExecuteAsync();
        counter.Count.Should().Be(1, "the start raise");
        start.Tracked().Dependencies().Should().ContainSingle("the admission arms the set, without IsExecuting");
        gate.Open = false;
        counter.Count.Should().Be(2);

        NativeSupport.Inline(() => run.SetResult(true));
        done.IsCompletedSuccessfully.Should().BeTrue();
        counter.Count.Should().Be(3, "the completion raise");
        gate.Open = true;
        counter.Count.Should().Be(4);
        start.Allowed().Should().BeTrue();
    }

    // ── Library operations (R5.7, R10.9, ADR-0479) ──────────────────────────

    [Fact]
    public void Each_Execution_Inside_A_Computed_Throws_And_Changes_Nothing()
    {
        // R5.7, R16.7.
        var ran = 0;
        Task Run(CancellationToken token)
        {
            ran++;
            return Task.CompletedTask;
        }
        Task<bool> Confirm()
        {
            ran++;
            return Task.FromResult(true);
        }
        var relay = RelayCommand.Builder().Task(() => ran++).Build();
        var relayOf = RelayCommand<int>.Builder().Task(_ => ran++).Build();
        var asynchronous = AsyncRelayCommand.Builder().Task(Run).Build();
        var composite = new CompositeCommand(relay);
        var decorator = new DecoratorCommand(relay, preExecute: () => ran++);
        var confirmation = new ConfirmationDecoratorCommand(relay, Confirm);
        var calls = new Dictionary<string, Action>
        {
            ["RelayCommand.Execute"] = () => relay.Execute(null),
            ["RelayCommand<T>.Execute"] = () => relayOf.Execute(1),
            ["AsyncRelayCommand.Execute"] = () => asynchronous.Execute(null),
            ["AsyncRelayCommand.ExecuteAsync"] = () => _ = asynchronous.ExecuteAsync(),
            ["AsyncRelayCommand.Cancel"] = asynchronous.Cancel,
            ["CompositeCommand.Execute"] = () => composite.Execute(null),
            ["DecoratorCommand.Execute"] = () => decorator.Execute(null),
            ["ConfirmationDecoratorCommand.Execute"] = () => confirmation.Execute(null),
            ["ConfirmationDecoratorCommand.ExecuteAsync"] = () => _ = confirmation.ExecuteAsync(),
        };

        foreach (var call in calls)
        {
            var watch = new Watch<int>(_hub, () =>
            {
                call.Value();
                return 0;
            });
            watch.Invoking(computed => computed.Value).Should().Throw<ReactiveWriteException>(call.Key);
        }
        ran.Should().Be(0);
        asynchronous.IsExecuting.Should().BeFalse();
    }

    [Fact]
    public void An_Execution_Is_Untracked_And_Tracks_Its_Predicate()
    {
        // R5.7, R10.2: the effect that executes the command depends on neither input.
        var gate = new GateVM(_hub);
        var other = new GateVM(_hub, "other");
        var command = RelayCommand.Builder().Predicate(() => gate.Open).Task(() => _ = other.Open).Build();
        var effect = new StubEffect(new TestOwner("owner"), () => command.Execute(null));

        effect.Start();
        effect.Sources.Should().BeEmpty();
        command.Tracking.Dependencies().Should().ContainSingle();
    }

    [Fact]
    public void Each_Command_Can_Be_Disposed_Inside_A_Computed()
    {
        // ADR-0479: the disposal takes effect and sends its final notification.
        var commands = new ICommand[]
        {
            RelayCommand.Builder().Build(),
            RelayCommand<int>.Builder().Build(),
            AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build(),
            new CompositeCommand(RelayCommand.Builder().Build()),
            new DecoratorCommand(RelayCommand.Builder().Build()),
            new ConfirmationDecoratorCommand(RelayCommand.Builder().Build(), () => Task.FromResult(true)),
        };
        foreach (var command in commands)
        {
            command.CanExecute(1).Should().BeTrue();
            var counter = new RaiseCounter(command);
            var watch = new Watch<bool>(_hub, () =>
            {
                ((IDisposable)command).Dispose();
                return command.CanExecute(1);
            });
            watch.Value.Should().BeFalse();
            counter.Count.Should().Be(1);
        }

        var crud = new ModeledCrudCommands<int, LabelVM>(() => null, () => { }, _ => { }, _ => { });
        new Watch<bool>(_hub, () =>
        {
            crud.Dispose();
            return crud.CreateNewCommand.Allowed();
        }).Value.Should().BeFalse();
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Frame_Follows_A_Disposal_That_The_Predicate_Makes(bool nativeTracking)
    {
        // R10.9, ADR-0479: the commit waits until the outermost evaluation returns.
        ReactiveGraph.NativeTracking = nativeTracking;
        var armed = false;
        RelayCommand? command = null;
        command = RelayCommand.Builder().Predicate(() =>
        {
            if (armed) command!.Dispose();
            return true;
        }).Build();
        var outer = RelayCommand.Builder().Predicate(() => command.Allowed()).Build();
        var counter = new RaiseCounter(outer);
        outer.Allowed().Should().BeTrue();

        armed = true;
        command.Allowed().Should().BeFalse();
        counter.Count.Should().Be(1);
        outer.Allowed().Should().BeFalse();
    }

    [Fact]
    public void A_Disposal_Whose_Commit_Settles_Later_Still_Reaches_The_Commands_Over_It()
    {
        // R10.7, R10.9: in a change scope, and inside the raise of another command.
        var inner = RelayCommand.Builder().Build();
        var outer = RelayCommand.Builder().Predicate(() => inner.Allowed()).Build();
        var counter = new RaiseCounter(outer);
        outer.Allowed().Should().BeTrue();
        ReactiveGraph.Change(inner.Dispose);
        counter.Count.Should().Be(1);
        outer.Allowed().Should().BeFalse();

        var first = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        var reader = RelayCommand.Builder().Predicate(() => first.Allowed()).Build();
        var readerCounter = new RaiseCounter(reader);
        reader.Allowed().Should().BeTrue();
        var trigger = RelayCommand.Builder().Build();
        trigger.CanExecuteChanged += (_, _) => first.Dispose();
        trigger.RaiseCanExecuteChanged();
        readerCounter.Count.Should().Be(1);
    }
}
