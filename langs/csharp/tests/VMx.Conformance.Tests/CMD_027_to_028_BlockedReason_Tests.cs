using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-027 and CMD-028: a reason function beside a predicate explains a blocked command.
/// The non-null reason gates <c>CanExecute</c> and is returned by <c>BlockedReason()</c>, and
/// a disposed or in-flight command reports no reason (spec/04-commands.md §5.1 and §10.2,
/// ADR-0330).
/// </summary>
public class CMD_027_to_028_BlockedReason_Tests
{
    [Fact, Trait("Conformance", "CMD-027")]
    public void CMD_027_Reason_Function_Gates_CanExecute_And_Reports_The_Reason()
    {
        string? reason = "busy";
        var invoked = 0;
        var notifications = 0;
        using var relay = RelayCommand.Builder()
            .Task(() => invoked++)
            .BlockedReason(() => reason)
            .Build();
        relay.CanExecuteChanged += (_, _) => notifications++;

        relay.CanExecute(null).Should().BeFalse("the reason function returns \"busy\"");
        relay.BlockedReason().Should().Be("busy");
        relay.Execute(null);
        invoked.Should().Be(0, "Execute does not run the task while CanExecute is false");

        reason = null;
        relay.RaiseCanExecuteChanged();
        notifications.Should().Be(1, "the subscriber was notified once");
        relay.CanExecute(null).Should().BeTrue("the reason function returns null");
        relay.BlockedReason().Should().BeNull("a null reason says nothing");

        using var gated = RelayCommand.Builder()
            .Predicate(() => false)
            .BlockedReason(() => null)
            .Build();
        gated.CanExecute(null).Should().BeFalse("the predicate returns false");
        gated.BlockedReason().Should().BeNull("the reason function returns null");

        var seen = new List<int>();
        using var sized = RelayCommand<int>.Builder()
            .Task(_ => { })
            .BlockedReason(n =>
            {
                seen.Add(n);
                return n > 2 ? $"{n} is over the limit" : null;
            })
            .Build();
        sized.CanExecute(5).Should().BeFalse("the reason function returns a reason for 5");
        sized.BlockedReason(5).Should().Be("5 is over the limit", "the parameter reaches the reason function");
        sized.BlockedReason(1).Should().BeNull("the reason function returns null for 1");
        seen.Should().Equal(5, 5, 1);
        ((IReasonedCommand)sized).BlockedReason(5).Should().Be("5 is over the limit", "the non-generic query reaches the same function");
    }

    [Fact, Trait("Conformance", "CMD-028")]
    public async Task CMD_028_Disposed_And_In_Flight_Commands_Report_No_Reason()
    {
        var calls = 0;
        var disposed = RelayCommand.Builder()
            .BlockedReason(() =>
            {
                calls++;
                return "busy";
            })
            .Build();
        disposed.Dispose();
        disposed.BlockedReason().Should().BeNull("a disposed command reports no reason");
        calls.Should().Be(0, "the reason function is not called after Dispose");

        // The reason is null until the task is waiting, so the run is admitted; then it reads "busy".
        var waiting = false;
        var started = new TaskCompletionSource<bool>();
        var release = new TaskCompletionSource<bool>();
        using var busy = AsyncRelayCommand.Builder()
            .Task(async _ =>
            {
                waiting = true;
                started.SetResult(true);
                await release.Task;
            })
            .BlockedReason(() => waiting ? "busy" : null)
            .Build();
        var run = busy.ExecuteAsync();
        await started.Task.WaitAsync(TimeSpan.FromSeconds(10));
        busy.IsExecuting.Should().BeTrue();
        busy.BlockedReason().Should().BeNull("an in-flight command reports no reason, even though its function returns \"busy\"");
        release.SetResult(true);
        await run;
        busy.BlockedReason().Should().Be("busy", "the command is no longer in flight, so its reason is reported");
    }
}
