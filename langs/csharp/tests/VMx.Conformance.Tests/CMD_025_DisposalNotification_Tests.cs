using System.Windows.Input;
using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-025: disposing a live concrete command (relay, relay&lt;T&gt; or async) sends
/// exactly one <c>CanExecuteChanged</c> after the command is inert, and a repeated
/// disposal sends nothing. An async command disposed in flight sends its start
/// notification, then this one, and not the cancelled run's completion (spec/04 §5
/// and §10.2, ADR-0311).
/// </summary>
public class CMD_025_DisposalNotification_Tests
{
    public static TheoryData<string> Commands() => new() { "relay", "relay<T>", "async" };

    private static ICommand Build(string kind) => kind switch
    {
        "relay" => RelayCommand.Builder().Build(),
        "relay<T>" => RelayCommand<int>.Builder().Build(),
        _ => AsyncRelayCommand.Builder().Build(),
    };

    [Theory, Trait("Conformance", "CMD-025")]
    [MemberData(nameof(Commands))]
    public void CMD_025_Disposing_An_Idle_Command_Notifies_Once_While_Inert(string kind)
    {
        var command = Build(kind);
        var seen = new List<bool>();
        command.CanExecuteChanged += (_, _) => seen.Add(command.CanExecute(0));

        ((IDisposable)command).Dispose();
        ((IDisposable)command).Dispose();

        seen.Should().HaveCount(1, "one disposal notification")
            .And.OnlyContain(canExecute => !canExecute, "it is read after the command is inert");
    }

    [Fact, Trait("Conformance", "CMD-025")]
    public async Task CMD_025_Disposing_An_In_Flight_Async_Command_Notifies_Once_And_Drops_The_Completion()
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
        command.CanExecuteChanged += (_, _) => seen.Add(command.CanExecute(0));

        var run = command.ExecuteAsync();
        await started.Task;
        ((IDisposable)command).Dispose();
        ((IDisposable)command).Dispose();
        await run;

        seen.Should().HaveCount(2, "the start notification, then one disposal notification")
            .And.OnlyContain(canExecute => !canExecute, "both are read while the command is inert");
    }
}
