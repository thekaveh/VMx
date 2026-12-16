using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-023: a failing start observer does not cancel the run. The
/// execution-start <c>CanExecuteChanged</c> is stream-fed, so C# discards its
/// failure and the task runs (spec/04 §10.2, spec/03 §3.6, ADR-0276).
/// </summary>
public class CMD_023_FailingStartObserver_Tests
{
    [Fact, Trait("Conformance", "CMD-023")]
    public async Task CMD_023_Failing_Start_Observer_Does_Not_Cancel_The_Run()
    {
        var calls = 0;
        var notifications = new List<bool>();
        var command = AsyncRelayCommand.Builder()
            .Task(_ =>
            {
                calls++;
                return Task.CompletedTask;
            })
            .Build();
        var failing = true;
        command.CanExecuteChanged += (_, _) =>
        {
            if (failing)
            {
                failing = false;
                throw new InvalidOperationException("start observer failed");
            }
        };
        command.CanExecuteChanged += (_, _) => notifications.Add(command.IsExecuting);

        await command.ExecuteAsync();

        calls.Should().Be(1);
        command.IsExecuting.Should().BeFalse();
        notifications.Should().HaveCount(2);
        notifications[0].Should().BeTrue();
        notifications[1].Should().BeFalse();
    }
}
