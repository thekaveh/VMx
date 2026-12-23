using FluentAssertions;
using VMx.Commands;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The native node of <see cref="AsyncRelayCommand"/> (R10.5, R15.1, R15.2).
/// The tasks complete on the test thread, so both commits run there (foreign
/// threads: #2162).
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeAsyncRelayCommandTests : NativeTrackingTests
{
    /// <summary>Runs <paramref name="complete"/> without a synchronization context, so a continuation runs inline.</summary>
    private static void Inline(Action complete)
    {
        var context = SynchronizationContext.Current;
        SynchronizationContext.SetSynchronizationContext(null);
        try
        {
            complete();
        }
        finally
        {
            SynchronizationContext.SetSynchronizationContext(context);
        }
    }

    [Fact]
    public async Task IsExecuting_Is_Announced_At_The_Start_And_The_End_And_The_Raises_Keep_Their_Count()
    {
        // R10.5, R15.2: each commit comes before the raise that follows it.
        var command = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        Watch<bool>? busy = null;
        var raises = new List<bool>();
        command.CanExecuteChanged += (_, _) => raises.Add(busy!.Value);
        busy = new Watch<bool>(new MessageHub(), () => command.IsExecuting);

        await command.ExecuteAsync();
        busy.Announced.Should().Equal(true, false);
        raises.Should().Equal(true, false);
        busy.Evaluations.Should().Be(3);
    }

    [Fact]
    public async Task The_Start_And_The_End_Are_One_Publication_Each_Settled_Before_The_Task_Runs()
    {
        // R15.2.
        var hub = new MessageHub();
        var other = new SourceVM(hub, "other");
        var log = new List<string>();
        var command = AsyncRelayCommand.Builder().Task(_ =>
        {
            log.Add("task");
            return Task.CompletedTask;
        }).Build();
        command.CanExecuteChanged += (_, _) => other.N++;
        command.CanExecuteChanged += (_, _) => log.Add("raise");
        hub.Messages.Subscribe(_ => log.Add("other"));

        await command.ExecuteAsync();
        log.Should().Equal("raise", "other", "task", "raise", "other");
    }

    [Fact]
    public async Task A_Failing_Observer_Of_A_Dependent_Fails_Neither_The_Start_Nor_The_Task()
    {
        // R16.10: the execution reports through its task, so the failure goes to the stream-fed route.
        using var reports = new StreamFedReports();
        var ran = false;
        var command = AsyncRelayCommand.Builder().Task(_ =>
        {
            ran = true;
            return Task.CompletedTask;
        }).Build();
        var busy = new Watch<bool>(new MessageHub(), () => command.IsExecuting);
        busy.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");

        await command.ExecuteAsync();
        ran.Should().BeTrue();
        command.IsExecuting.Should().BeFalse();
        reports.Messages.Should().Equal("observer failed", "observer failed");
    }

    [Fact]
    public void A_Command_That_Is_Disposed_While_It_Runs_Still_Commits_Its_End_And_Then_Drops_The_Node()
    {
        // R15.1: IsExecuting changes after the disposal, so the node outlives it.
        var gate = new TaskCompletionSource<bool>();
        var command = AsyncRelayCommand.Builder().Task(_ => gate.Task).Build();
        var hub = new MessageHub();
        var busy = new Watch<bool>(hub, () => command.IsExecuting, "busy");
        var run = command.ExecuteAsync();

        command.Dispose();
        NativeNodes.HasTable(command).Should().BeTrue();
        var late = new Watch<bool>(hub, () => command.IsExecuting, "late");
        Inline(() => gate.SetResult(true));
        run.IsCompletedSuccessfully.Should().BeTrue();
        busy.Announced.Should().Equal(true, false);
        late.Announced.Should().Equal(false);
        NativeNodes.HasTable(command).Should().BeFalse();
    }

    [Fact]
    public async Task A_Command_That_A_Start_Handler_Disposes_Also_Commits_Its_End()
    {
        // R15.1.
        var command = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        var busy = new Watch<bool>(new MessageHub(), () => command.IsExecuting);
        command.CanExecuteChanged += (_, _) => command.Dispose();

        await command.ExecuteAsync();
        busy.Announced.Should().Equal(true, false);
        NativeNodes.HasTable(command).Should().BeFalse();
    }

    [Fact]
    public void An_Idle_Command_Drops_Its_Node_At_The_Disposal()
    {
        // R15.1, R5.6.
        var command = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        _ = new Watch<bool>(new MessageHub(), () => command.IsExecuting);

        command.Dispose();
        NativeNodes.HasTable(command).Should().BeFalse();
        new Watch<bool>(new MessageHub(), () => command.IsExecuting).Sources().Should().BeEmpty();
    }

    [Fact]
    public void An_Execution_Inside_An_Evaluation_Commits_When_The_Evaluation_Returns()
    {
        // R15.2: deferred, not dropped (the refusal of executions is #2138).
        var hub = new MessageHub();
        var gate = new TaskCompletionSource<bool>();
        var command = AsyncRelayCommand.Builder().Task(_ => gate.Task).Build();
        var busy = new Watch<bool>(hub, () => command.IsExecuting, "busy");
        var runs = false;
        var starter = new Watch<int>(hub, () =>
        {
            if (runs) _ = command.ExecuteAsync();
            return 0;
        }, "starter");

        runs = true;
        starter.Invalidate(nameof(starter.Value));
        busy.Value.Should().BeTrue();
        busy.Announced.Should().Equal(true);
    }
}
