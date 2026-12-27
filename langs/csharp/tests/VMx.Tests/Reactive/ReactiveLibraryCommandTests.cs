using System.Reactive;
using System.Reactive.Concurrency;
using System.Reactive.Subjects;
using System.Windows.Input;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Commands;
using VMx.Components;
using VMx.Forms;
using VMx.Messages;
using VMx.Notifications;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;
using Notification = VMx.Notifications.Notification;

namespace VMx.Tests.Reactive;

/// <summary>
/// The library commands (R10.10): every command that a VMx library class builds
/// for itself runs its predicate untracked and keeps the raises that its
/// chapter names, and so does the command of <c>WithParameter</c> (ADR-0329). A
/// frame that calls their <c>CanExecute</c> reads their raise node only (R10.7).
/// The second part repeats the raise counts of <c>EXP-006</c>, <c>FORM-032</c>,
/// <c>FORM-041</c>, <c>FORM-043</c>, <c>FORM-044</c> and <c>ARES-008</c> with
/// both switches on.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveLibraryCommandTests : TrackedCommandTests
{
    private sealed record Model(string Value);

    private readonly MessageHub _hub = new();

    // ── The closed list ─────────────────────────────────────────────────────

    private static void AssertUntracked(params ICommand[] commands)
    {
        commands.Should().NotBeEmpty();
        foreach (var command in commands)
        {
            var reader = RelayCommand.Builder().Predicate(() => command.CanExecute("b") || true).Build();
            reader.Allowed().Should().BeTrue();
            reader.Tracking.Dependencies().Select(node => node.Name).Should().Equal([CommandTracking.RaiseNode], "only the raise node is read");
            var tracked = command as ITrackedCommand
                ?? (command as RelayCommand)?.Tracking ?? ((RelayCommand<string>)command).Tracking;
            tracked.Frame(owner: null).Should().BeNull();
        }
    }

    [Fact]
    public void The_Commands_That_The_Library_Builds_Track_No_Predicate()
    {
        // R10.10, one group per class of the closed list.
        var list = NativeSupport.ConstructedList(_hub, "row");
        var row = list[0];
        AssertUntracked(row.SelectCommand, row.DeselectCommand, row.SelectNextCommand, row.SelectPreviousCommand, row.ReconstructCommand);

        using var form = new FormVM<Model>(new("a"), _ => Task.CompletedTask);
        AssertUntracked(form.ApproveCommand, form.DenyCommand);

        var expansion = new ExpandableState();
        AssertUntracked(expansion.ExpandCommand, expansion.CollapseCommand, expansion.ToggleExpansionCommand);
        AssertUntracked(new ChoiceState<string>(["a", "b"]).SelectCommand);

        using var crud = new ModeledCrudCommands<int, ComponentVM>(() => list.Current, () => { }, _ => { }, _ => { });
        AssertUntracked(crud.CreateNewCommand, crud.UpdateCurrentCommand, crud.DeleteCurrentCommand);

        var resource = new AsyncResourceVM<string>("resource", _ => Task.FromResult("data"), _hub, new TestDispatcher());
        AssertUntracked(resource.LoadCommand, resource.ReloadCommand, resource.CancelCommand);

        using var tokens = new TokenPagedComposition<int, string>(_ => Task.FromResult(new TokenPage<int, string>([1], null)));
        AssertUntracked(tokens.LoadMoreCommand, tokens.RefreshCommand);
        using var pages = new PagedComposition<int>(Enumerable.Range(0, 10).ToArray(), pageSize: 3);
        AssertUntracked(pages.MoveToFirstPageCommand, pages.MoveToPreviousPageCommand, pages.MoveToNextPageCommand, pages.MoveToLastPageCommand);

        using var notifications = new NotificationHub();
        using var toast = new NotificationVM(new Notification(NotificationType.Notification, "toast"), notifications, new HistoricalScheduler());
        using var question = new ConfirmationVM(new Notification(NotificationType.Confirmation, "sure?"), notifications, new HistoricalScheduler());
        AssertUntracked(toast.DismissCommand, question.ApproveCommand, question.RejectCommand);
    }

    [Fact]
    public void The_Command_Of_WithParameter_Raises_Once_Per_Inner_Change_And_Not_For_Its_Parameter()
    {
        // ADR-0329, R10.10: the inner raise reaches it through its trigger.
        var gate = new GateVM(_hub);
        var parameter = new GateVM(_hub, "parameter");
        var inner = RelayCommand<bool>.Builder().Predicate(_ => gate.Open).Build();
        var bound = inner.WithParameter(() => parameter.Open);
        AssertUntracked(bound);
        var counter = new RaiseCounter(bound);
        bound.Allowed().Should().BeTrue();

        parameter.Open = false;
        counter.Count.Should().Be(0);
        gate.Open = false;
        counter.Count.Should().Be(1);
    }

    // ── The raise counts with both switches on ──────────────────────────────

    [Fact]
    public void The_Expansion_Commands_Raise_Once_Per_Change()
    {
        // EXP-006.
        var state = new ExpandableState();
        var commands = new[] { state.ExpandCommand, state.CollapseCommand, state.ToggleExpansionCommand };
        var counters = commands.Select(command => new RaiseCounter(command, () => _ = command.Allowed())).ToArray();
        foreach (var command in commands) _ = command.Allowed();

        state.Expand();
        state.Expand();
        counters.Select(counter => counter.Count).Should().Equal(1, 1, 1);
        state.Collapse();
        counters.Select(counter => counter.Count).Should().Equal(2, 2, 2);
    }

    private static readonly Dictionary<string, Func<Model, string?>> s_rejectsBad = new()
    {
        ["Value"] = model => model.Value == "bad" ? "bad value" : null,
    };

    [Fact]
    public void The_Approve_Command_Raises_Once_At_Each_Edge_Of_An_Approval()
    {
        // FORM-032.
        TaskCompletionSource<bool>? persisted = null;
        using var form = new FormVM<Model>(new("initial"), _ => (persisted = new()).Task);
        form.SetModel(new("edited"));
        var counter = new RaiseCounter(form.ApproveCommand, () => _ = form.ApproveCommand.Allowed());
        form.ApproveCommand.Allowed().Should().BeTrue();

        var approval = form.ApproveAsync();
        counter.Count.Should().Be(1);
        form.ApproveCommand.Allowed().Should().BeFalse();
        NativeSupport.Inline(() => persisted!.SetResult(true));
        approval.IsCompletedSuccessfully.Should().BeTrue();
        counter.Count.Should().Be(2);

        approval = form.ApproveAsync();
        counter.Count.Should().Be(3);
        NativeSupport.Inline(() => persisted!.SetException(new InvalidOperationException("persist failed")));
        approval.IsFaulted.Should().BeTrue();
        counter.Count.Should().Be(4);
    }

    [Fact]
    public void A_Nested_Update_Of_A_Form_Raises_The_Approve_Command_Once()
    {
        // FORM-041.
        FormVM<Model>? form = null;
        var log = new List<string>();
        var nested = 0;
        form = new FormVM<Model>(new("initial"), _ => Task.CompletedTask, hub: _hub, snapshotter: model => model, validators:
            new Dictionary<string, Func<Model, string?>>
            {
                ["Value"] = model =>
                {
                    if (model.Value == "a" && nested++ == 0)
                    {
                        form!.SetModel(new("b"));
                        log.Add("nested returned");
                    }
                    return model.Value == "b" ? "b is rejected" : null;
                },
            });
        using var disposeForm = form;
        form.ApproveCommand.CanExecuteChanged += (_, _) =>
        {
            log.Add("raise");
            _ = form.ApproveCommand.Allowed();
        };
        form.ApproveCommand.Allowed().Should().BeTrue();

        form.SetModel(new("a"));
        log.Should().Equal("nested returned", "raise");
    }

    [Fact]
    public async Task A_Form_Update_Raises_The_Approve_Command_Once_When_It_Changes_The_Gate()
    {
        // FORM-043.
        using var form = new FormVM<Model>(new("snapshot"), _ => Task.CompletedTask, strict: true, validators: s_rejectsBad);
        form.SetModel(new("bad"));
        var counter = new RaiseCounter(form.ApproveCommand, () => _ = form.ApproveCommand.Allowed());
        form.ApproveCommand.Allowed().Should().BeFalse();

        form.SetModel(new("snapshot"));
        counter.Count.Should().Be(1);
        form.SetModel(new("a"));
        counter.Count.Should().Be(2);
        form.SetModel(new("b"));
        counter.Count.Should().Be(2, "neither IsValid nor IsDirty changed");

        FormVM<Model>? running = null;
        RaiseCounter? raised = null;
        var inside = new List<int>();
        running = new FormVM<Model>(new("valid"), _ =>
        {
            inside.Add(raised!.Count);
            running!.SetModel(new("bad"));
            inside.Add(raised.Count);
            return Task.CompletedTask;
        }, validators: s_rejectsBad);
        using var disposeRunning = running;
        raised = new RaiseCounter(running.ApproveCommand, () => _ = running.ApproveCommand.Allowed());
        await running.ApproveAsync().WaitAsync(Liveness.HangGuard);
        inside.Should().Equal(1, 2);
        raised.Count.Should().Be(3);
    }

    /// <summary>A hub that fails the first model message of a form.</summary>
    private sealed class FailingHub : IMessageHub
    {
        private bool _failed;

        public IObservable<IMessage> Messages { get; } = new Subject<IMessage>();

        public void Send<TMessage>(TMessage message) where TMessage : IMessage
        {
            if (_failed || message is not PropertyChangedMessage<FormVM<Model>> { PropertyName: "Model" }) return;
            _failed = true;
            throw new InvalidOperationException("send failed");
        }
    }

    [Fact]
    public void A_Failed_Queue_Send_Of_A_Form_Raises_The_Approve_Command_At_Both_Edges()
    {
        // FORM-044.
        FormVM<Model>? form = null;
        var nested = 0;
        var persisted = 0;
        form = new FormVM<Model>(new("initial"), _ =>
        {
            persisted++;
            return Task.CompletedTask;
        }, hub: new FailingHub(), snapshotter: model => model, validators: new Dictionary<string, Func<Model, string?>>
        {
            ["Value"] = model =>
            {
                if (model.Value == "a" && nested++ == 0)
                {
                    form!.ApproveCommand.Execute(null);
                    form.SetModel(new("b"));
                    form.SetModel(new("c"));
                }
                return null;
            },
        });
        using var disposeForm = form;
        var counter = new RaiseCounter(form.ApproveCommand, () => _ = form.ApproveCommand.Allowed());
        form.ApproveCommand.Allowed().Should().BeTrue();

        form.Invoking(vm => vm.SetModel(new("a"))).Should().Throw<InvalidOperationException>().WithMessage("send failed");
        counter.Count.Should().Be(2);
        persisted.Should().Be(0);
    }

    [Fact]
    public void The_Commands_Of_A_Resource_Raise_As_Often_As_With_The_Switches_Off()
    {
        // ARES-008, spec/23 §4: the raises of a load that a reload supersedes.
        var with = Raises();
        ReactiveGraph.NativeTracking = false;
        ReactiveGraph.TrackedPredicates = false;
        var without = Raises();
        with.Should().NotBeEmpty().And.Equal(without);

        List<string> Raises()
        {
            var results = new List<TaskCompletionSource<int>>();
            var resource = new AsyncResourceVM<int>("resource", _ =>
            {
                results.Add(new());
                return results[^1].Task;
            }, new MessageHub(), new TestDispatcher());
            var log = new List<string>();
            foreach (var (name, command) in new (string, ICommand)[]
                     {
                         ("load", resource.LoadCommand), ("reload", resource.ReloadCommand), ("cancel", resource.CancelCommand),
                     })
            {
                command.CanExecuteChanged += (_, _) => log.Add($"{name}:{command.Allowed()}");
                _ = command.Allowed();
            }

            _ = resource.LoadAsync();
            _ = resource.ReloadAsync();
            var started = log.Count;
            NativeSupport.Inline(() => results[0].SetResult(1));
            log.Should().HaveCount(started, "the superseded load raises nothing");
            NativeSupport.Inline(() => results[1].SetResult(2));
            resource.State.Value.Should().Be(2);
            return log;
        }
    }

    [Fact]
    public void The_Update_Command_Of_ModeledCrudCommands_Raises_Once_Per_Selection_Move()
    {
        // Spec/06 §7: the trigger raises it, and its predicate reads a native node.
        var list = NativeSupport.ConstructedList(_hub, "a", "b");
        using var moved = new Subject<Unit>();
        list.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(list.Current)) moved.OnNext(Unit.Default);
        };
        using var crud = new ModeledCrudCommands<int, ComponentVM>(
            () => list.Current, () => { }, _ => { }, _ => { }, currentChanged: moved);
        var counter = new RaiseCounter(crud.UpdateCurrentCommand, () => _ = crud.UpdateCurrentCommand.Allowed());
        _ = crud.UpdateCurrentCommand.Allowed();
        var before = counter.Count;

        list[1].Select();
        counter.Count.Should().Be(before + 1);
        list[0].Select();
        counter.Count.Should().Be(before + 2);
    }
}
