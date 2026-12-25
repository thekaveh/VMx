using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-029 and CMD-030: <c>WhenIdleAsync</c> completes after the run in flight has
/// settled, and at once on an idle command (spec/04 §10.7, ADR-0468).
/// </summary>
public class CMD_029_030_WhenIdle_Tests
{
    private static readonly TimeSpan HangGuard = TimeSpan.FromSeconds(30);

    [Fact, Trait("Conformance", "CMD-029")]
    public async Task CMD_029_The_Wait_Completes_After_The_Cancelled_Run_Has_Settled()
    {
        var inHandler = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var release = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var handlerFinished = false;
        var command = AsyncRelayCommand.Builder()
            .Task(async token =>
            {
                try
                {
                    await Task.Delay(Timeout.Infinite, token);
                }
                catch (OperationCanceledException)
                {
                    inHandler.TrySetResult();
                    await release.Task;
                    handlerFinished = true;
                    throw;
                }
            })
            .Build();
        Task? wait = null;
        var completions = new List<(bool HandlerFinished, bool WaitCompleted)>();
        command.CanExecuteChanged += (_, _) =>
        {
            if (!command.IsExecuting) completions.Add((handlerFinished, wait!.IsCompleted));
        };

        command.Execute(null);
        command.Cancel();
        wait = command.WhenIdleAsync();
        await inHandler.Task.WaitAsync(HangGuard);
        command.IsExecuting.Should().BeTrue();
        wait.IsCompleted.Should().BeFalse("the handler still runs");

        release.TrySetResult();
        await wait.WaitAsync(HangGuard);

        handlerFinished.Should().BeTrue();
        command.IsExecuting.Should().BeFalse();
        completions.Should().Equal([(true, false)], "the completion notification comes before the wait completes");
    }

    [Fact, Trait("Conformance", "CMD-030")]
    public async Task CMD_030_The_Wait_Completes_At_Once_On_An_Idle_Command()
    {
        var fresh = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        var used = AsyncRelayCommand.Builder().Task(_ => Task.CompletedTask).Build();
        await used.ExecuteAsync();
        foreach (var command in new[] { fresh, used })
        {
            var notifications = 0;
            command.CanExecuteChanged += (_, _) => notifications++;

            command.WhenIdleAsync().IsCompletedSuccessfully.Should().BeTrue();
            notifications.Should().Be(0);

            command.Dispose();
            notifications.Should().Be(1, "the one disposal notification");
            command.WhenIdleAsync().IsCompletedSuccessfully.Should().BeTrue();
            notifications.Should().Be(1);
        }
    }
}
