using System.Reactive;
using System.Reactive.Linq;
using System.Reactive.Subjects;
using System.Reflection;
using FluentAssertions;
using VMx.Commands;
using Xunit;
using static VMx.Tests.Helpers.Liveness;

namespace VMx.Tests.Commands;

public class AsyncRelayCommandTests
{
    [Fact]
    public async Task Taskless_Execution_Is_A_NoOp()
    {
        var command = AsyncRelayCommand.Builder().Build();
        var notifications = 0;
        command.CanExecuteChanged += (_, _) => notifications++;

        command.Execute(null);
        await command.ExecuteAsync();

        command.IsExecuting.Should().BeFalse();
        notifications.Should().Be(0);
    }

    [Fact]
    public async Task Predicate_Can_Wait_For_Foreign_Dispose_Without_Deadlock()
    {
        using var disposeFinished = new ManualResetEventSlim();
        var disposeFinishedInsidePredicate = false;
        Thread? disposer = null;
        AsyncRelayCommand? command = null;
        command = AsyncRelayCommand.Builder()
            .Predicate(() =>
            {
                disposer = new Thread(() =>
                {
                    command!.Dispose();
                    disposeFinished.Set();
                });
                disposer.Start();
                disposeFinishedInsidePredicate = disposeFinished.Wait(HangGuard);
                return true;
            })
            .Task(_ => Task.CompletedTask)
            .Build();

        await command.ExecuteAsync();
        disposer!.Join(HangGuard).Should().BeTrue();

        disposeFinishedInsidePredicate.Should().BeTrue();
        command.IsExecuting.Should().BeFalse();
    }

    [Fact]
    public async Task Predicate_Disposal_Prevents_Task_Admission()
    {
        var calls = 0;
        AsyncRelayCommand? command = null;
        command = AsyncRelayCommand.Builder()
            .Predicate(() =>
            {
                command!.Dispose();
                return true;
            })
            .Task(_ =>
            {
                calls++;
                return Task.CompletedTask;
            })
            .Build();

        await command.ExecuteAsync();

        calls.Should().Be(0);
        command.IsExecuting.Should().BeFalse();
        command.CanExecute(null).Should().BeFalse();
    }

    [Fact]
    public async Task Reentrant_Predicate_Admits_Only_Outer_Execution()
    {
        var predicateCalls = 0;
        var taskCalls = 0;
        AsyncRelayCommand? command = null;
        command = AsyncRelayCommand.Builder()
            .Predicate(() =>
            {
                predicateCalls++;
                if (predicateCalls == 1)
                    _ = command!.ExecuteAsync();
                return true;
            })
            .Task(_ =>
            {
                taskCalls++;
                return Task.CompletedTask;
            })
            .Build();

        await command.ExecuteAsync();

        predicateCalls.Should().Be(1);
        taskCalls.Should().Be(1);
    }

    [Fact]
    public async Task External_Cancellation_Remains_Throwing_When_Command_Cancel_Follows()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancellationSeen = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var external = new CancellationTokenSource();
        using var command = AsyncRelayCommand.Builder()
            .Task(async token =>
            {
                started.SetResult();
                try
                {
                    await Task.Delay(Timeout.Infinite, token);
                }
                catch (OperationCanceledException)
                {
                    cancellationSeen.SetResult();
                    await release.Task;
                    throw;
                }
            })
            .Build();
        var run = command.ExecuteAsync(null, external.Token);
        await started.Task;

        external.Cancel();
        await cancellationSeen.Task;
        command.Cancel();
        release.SetResult();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () => await run);
    }

    [Fact]
    public async Task Command_Cancellation_Remains_Nonthrowing_When_External_Cancel_Follows()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var cancellationSeen = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        using var external = new CancellationTokenSource();
        using var command = AsyncRelayCommand.Builder()
            .Task(async token =>
            {
                started.SetResult();
                try
                {
                    await Task.Delay(Timeout.Infinite, token);
                }
                catch (OperationCanceledException)
                {
                    cancellationSeen.SetResult();
                    await release.Task;
                    throw;
                }
            })
            .Build();
        var run = command.ExecuteAsync(null, external.Token);
        await started.Task;

        command.Cancel();
        await cancellationSeen.Task;
        external.Cancel();
        release.SetResult();

        await run;
    }

    [Fact]
    public async Task Cancel_Racing_Completion_Does_Not_Hide_External_Cancellation_Of_The_Next_Execution()
    {
        // #1342: Cancel() tags the cancellation origin under the gate that swaps
        // executions. The probe pauses Cancel() after it releases the gate. In
        // that window execution A completes and execution B starts with an
        // external token. A late tag would mark B as cancelled by the command,
        // and B would then swallow its external cancellation.
        var limit = TimeSpan.FromSeconds(30);
        var aStarted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var aRelease = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var bStarted = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var runs = 0;
        using var external = new CancellationTokenSource();
        using var command = AsyncRelayCommand.Builder()
            .Task(async token =>
            {
                if (Interlocked.Increment(ref runs) == 1)
                {
                    aStarted.SetResult();
                    await aRelease.Task;
                    return;
                }
                bStarted.SetResult();
                await Task.Delay(Timeout.Infinite, token);
            })
            .Build();
        using var paused = new ManualResetEventSlim();
        using var resume = new ManualResetEventSlim();
        command.AfterCancelReleasesGateForTesting = () =>
        {
            command.AfterCancelReleasesGateForTesting = null;
            paused.Set();
            resume.Wait(limit).Should().BeTrue("the test resumes Cancel()");
        };

        var a = command.ExecuteAsync();
        await aStarted.Task.WaitAsync(limit);
        var cancel = Task.Run(command.Cancel);
        paused.Wait(limit).Should().BeTrue("Cancel() reaches the probe");

        aRelease.SetResult();
        await a.WaitAsync(limit);
        var b = command.ExecuteAsync(null, external.Token);
        await bStarted.Task.WaitAsync(limit);

        resume.Set();
        await cancel.WaitAsync(limit);
        command.IsExecuting.Should().BeTrue("the paused Cancel() captured A's source, not B's");

        external.Cancel();
        await Assert.ThrowsAnyAsync<OperationCanceledException>(async () => await b.WaitAsync(limit));
    }

    [Fact]
    public async Task Start_Observer_Failure_Runs_The_Task_And_Restores_Idle()
    {
        var calls = 0;
        var command = AsyncRelayCommand.Builder()
            .Task(_ =>
            {
                calls++;
                return Task.CompletedTask;
            })
            .Build();
        command.CanExecuteChanged += (_, _) => throw new InvalidOperationException("start observer");

        Func<Task> act = () => command.ExecuteAsync();

        await act.Should().ThrowAsync<InvalidOperationException>()
            .WithMessage("start observer");
        calls.Should().Be(1);
        command.IsExecuting.Should().BeFalse();
        command.CanExecute(null).Should().BeTrue();
    }

    [Fact]
    public async Task Body_Failure_Precedes_Completion_Observer_Failure()
    {
        var notifications = 0;
        var command = AsyncRelayCommand.Builder()
            .Task(_ => Task.FromException(new ArgumentException("body failure")))
            .Build();
        command.CanExecuteChanged += (_, _) =>
        {
            notifications++;
            if (notifications == 2)
                throw new InvalidOperationException("completion observer");
        };

        Func<Task> act = () => command.ExecuteAsync();

        await act.Should().ThrowAsync<ArgumentException>()
            .WithMessage("body failure");
        command.IsExecuting.Should().BeFalse();
        command.CanExecute(null).Should().BeTrue();
    }

    [Fact]
    public async Task Fire_And_Forget_Routes_Body_Failure_Before_Completion_Observer()
    {
        var notifications = 0;
        var observed = new TaskCompletionSource<Exception>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        var command = AsyncRelayCommand.Builder()
            .Task(_ => Task.FromException(new ArgumentException("body failure")))
            .Build();
        command.CanExecuteChanged += (_, _) =>
        {
            notifications++;
            if (notifications == 2)
                throw new InvalidOperationException("completion observer");
        };
        using var subscription = command.Errors.Subscribe(observed.SetResult);

        command.Execute(null);
        var error = await observed.Task.WaitAsync(HangGuard);

        error.Should().BeOfType<ArgumentException>()
            .Which.Message.Should().Be("body failure");
    }

    [Fact]
    public void Dispose_Disposes_Error_Channel_When_Completion_Observer_Throws()
    {
        var command = AsyncRelayCommand.Builder().Build();
        using var subscription = command.Errors.Subscribe(
            _ => { },
            () => throw new InvalidOperationException("terminal observer"));

        Action dispose = command.Dispose;

        dispose.Should().Throw<InvalidOperationException>().WithMessage("terminal observer");
        var errors = (Subject<Exception>)typeof(AsyncRelayCommand)
            .GetField("_errors", BindingFlags.Instance | BindingFlags.NonPublic)!
            .GetValue(command)!;
        errors.IsDisposed.Should().BeTrue();
        dispose.Should().NotThrow("all terminal cleanup completed before rethrowing");
    }

    [Fact]
    public void Dispose_Of_An_Idle_Command_Notifies_Once_While_Inert()
    {
        var command = AsyncRelayCommand.Builder().Build();
        var seen = new List<bool>();
        command.CanExecuteChanged += (_, _) => seen.Add(command.CanExecute(null));

        command.Dispose();
        command.Dispose();

        seen.Should().HaveCount(1, "one disposal notification (CMD-025)")
            .And.OnlyContain(canExecute => !canExecute, "it is read after the command is inert");
    }

    [Fact]
    public async Task Dispose_In_Flight_Notifies_Once_And_Drops_The_Cancelled_Completion()
    {
        var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var command = AsyncRelayCommand.Builder()
            .Task(async token =>
            {
                started.TrySetResult();
                await Task.Delay(Timeout.Infinite, token);
            })
            .Build();
        var seen = new List<bool>();
        command.CanExecuteChanged += (_, _) => seen.Add(command.CanExecute(null));

        var run = command.ExecuteAsync();
        await started.Task;
        command.Dispose();
        command.Dispose();
        await run;

        seen.Should().HaveCount(
            2,
            "the execution-start notification, then one disposal notification; the cancelled run's completion is not sent (CMD-025)")
            .And.OnlyContain(canExecute => !canExecute, "both are read while the command is inert");
    }

    [Fact]
    public void Triggers_Are_Immutable_Per_Builder_Step()
    {
        var first = new Subject<Unit>();
        var second = new Subject<Unit>();
        var withFirst = AsyncRelayCommand.Builder().Triggers(first);
        var withBoth = withFirst.Triggers(second);
        using var fromWithFirst = withFirst.Build();
        using var fromWithBoth = withBoth.Build();
        var firstNotifications = 0;
        var bothNotifications = 0;
        fromWithFirst.CanExecuteChanged += (_, _) => firstNotifications++;
        fromWithBoth.CanExecuteChanged += (_, _) => bothNotifications++;

        first.OnNext(Unit.Default);

        firstNotifications.Should().Be(1);
        bothNotifications.Should().Be(1);

        second.OnNext(Unit.Default);

        firstNotifications.Should().Be(1, "the earlier builder step never gained the second trigger");
        bothNotifications.Should().Be(2);
    }

    [Fact]
    public async Task BlockedReason_That_Throws_Blocks_Admission_And_Reports_No_Reason()
    {
        var ran = false;
        var command = AsyncRelayCommand.Builder()
            .Task(_ =>
            {
                ran = true;
                return Task.CompletedTask;
            })
            .BlockedReason(() => throw new InvalidOperationException("reason failed"))
            .Build();

        command.CanExecute(null).Should().BeFalse("a throwing reason function is treated like a throwing predicate");
        command.BlockedReason().Should().BeNull("a throwing reason function reports no reason");
        await command.ExecuteAsync();
        command.IsExecuting.Should().BeFalse("admission is refused when the reason function throws");
        ran.Should().BeFalse("the task must not run when the reason function throws");
    }

    // spec 04 §10.1, ADR-0416: the task receives only the cancellation token.
    [Fact]
    public async Task ExecuteAsync_Ignores_A_Passed_Parameter()
    {
        var calls = 0;
        var command = AsyncRelayCommand.Builder()
            .Task(_ =>
            {
                calls++;
                return Task.CompletedTask;
            })
            .Build();

        await command.ExecuteAsync("note-42");

        calls.Should().Be(1, "the parameter is ignored and the task runs once");
        command.IsExecuting.Should().BeFalse();
    }
    // spec 04 §10.7, ADR-0468: the wait covers the end of the run, not its result.
    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public async Task WhenIdleAsync_Completes_After_A_Faulting_Run_Without_Throwing(bool fireAndForget)
    {
        var release = NewGate();
        var command = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                await release.Task;
                throw new InvalidOperationException("boom");
            })
            .ThrowOnCancel()
            .Build();
        var error = new TaskCompletionSource<Exception>(TaskCreationOptions.RunContinuationsAsynchronously);
        using var errors = command.Errors.Subscribe(e => error.TrySetResult(e));
        Task? run = null;
        if (fireAndForget) command.Execute(null);
        else run = command.ExecuteAsync();
        var wait = command.WhenIdleAsync();

        release.TrySetResult();
        await wait.WaitAsync(HangGuard);

        command.IsExecuting.Should().BeFalse();
        if (run is null)
            (await error.Task.WaitAsync(HangGuard)).Message.Should().Be("boom", "the fault keeps its route");
        else
            await run.Awaiting(r => r).Should().ThrowAsync<InvalidOperationException>().WithMessage("boom");
    }

    [Fact]
    public async Task WhenIdleAsync_Does_Not_Wait_For_A_Run_That_The_Completion_Notification_Starts()
    {
        TaskCompletionSource[] releases = [NewGate(), NewGate()];
        var runs = 0;
        var command = AsyncRelayCommand.Builder().Task(_ => releases[runs++].Task).Build();
        command.CanExecuteChanged += (_, _) =>
        {
            if (!command.IsExecuting && runs == 1) command.Execute(null);
        };
        command.Execute(null);
        var first = command.WhenIdleAsync();

        releases[0].TrySetResult();
        await first.WaitAsync(HangGuard);
        command.IsExecuting.Should().BeTrue("the second run is still in flight");

        var second = command.WhenIdleAsync();
        second.IsCompleted.Should().BeFalse("a wait that starts now covers the second run");
        releases[1].TrySetResult();
        await second.WaitAsync(HangGuard);
        command.IsExecuting.Should().BeFalse();
    }

    [Fact]
    public async Task WhenIdleAsync_After_Dispose_Waits_For_The_Run_That_Ignores_The_Cancellation()
    {
        var release = NewGate();
        var command = AsyncRelayCommand.Builder().Task(_ => release.Task).Build();
        var notifications = 0;
        command.CanExecuteChanged += (_, _) => notifications++;
        command.Execute(null);
        var before = command.WhenIdleAsync();
        command.Dispose();
        var after = command.WhenIdleAsync();

        command.IsExecuting.Should().BeTrue();
        before.IsCompleted.Should().BeFalse();
        after.IsCompleted.Should().BeFalse();

        release.TrySetResult();
        await Task.WhenAll(before, after).WaitAsync(HangGuard);
        command.IsExecuting.Should().BeFalse();
        notifications.Should().Be(2, "the start and the one disposal notification");
    }

    [Fact]
    public async Task WhenIdleAsync_From_A_Handler_Covers_The_Rest_Of_The_Notification()
    {
        var release = NewGate();
        var command = AsyncRelayCommand.Builder().Task(_ => release.Task).Build();
        var waits = new List<Task>();
        var completedInLastHandler = new List<bool>();
        command.CanExecuteChanged += (_, _) => waits.Add(command.WhenIdleAsync());
        command.CanExecuteChanged += (_, _) => throw new InvalidOperationException("handler failed");
        command.CanExecuteChanged += (_, _) => completedInLastHandler.Add(waits[^1].IsCompleted);

        command.Execute(null);
        release.TrySetResult();
        await command.WhenIdleAsync().WaitAsync(HangGuard);

        await Task.WhenAll(waits).WaitAsync(HangGuard);
        completedInLastHandler.Should().Equal([false, false], "start and completion, although a handler failed");
    }

    [Fact]
    public async Task WhenIdleAsync_Resumes_Its_Awaiter_Off_The_Thread_That_Ends_The_Run()
    {
        var release = NewGate();
        var command = AsyncRelayCommand.Builder().Task(_ => release.Task).Build();
        var run = command.ExecuteAsync();

        async Task<bool> BlockOnTheRunAfterTheWait()
        {
            await command.WhenIdleAsync().ConfigureAwait(false);
            // The run's own task completes only after the run has settled its waiters.
            return run.Wait(HangGuard);
        }

        var waiter = BlockOnTheRunAfterTheWait();
        release.TrySetResult();
        (await waiter).Should().BeTrue("a waiter must not run inside the end of the run");
    }

    private static TaskCompletionSource NewGate() => new(TaskCreationOptions.RunContinuationsAsynchronously);
}
