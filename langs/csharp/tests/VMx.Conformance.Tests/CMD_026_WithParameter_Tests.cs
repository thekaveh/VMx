using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMD-026: <c>WithParameter</c> turns a parameterized relay command and a parameter
/// source into a parameterless relay command. The source is read at call time, a change
/// of the parameterized command reaches the result's subscribers, and disposing the
/// result leaves the parameterized command usable (spec/04-commands.md §9.5, ADR-0329).
/// </summary>
public class CMD_026_WithParameter_Tests
{
    [Fact, Trait("Conformance", "CMD-026")]
    public async Task CMD_026_WithParameter_Reads_The_Source_At_Call_Time_And_Leaves_The_Command_On_Dispose()
    {
        var selected = "locked";
        var received = new List<string>();
        using var remove = RelayCommand<string>.Builder()
            .Predicate(tag => tag != "locked")
            .Task(received.Add)
            .Build();
        var bound = remove.WithParameter(() => selected);
        var notes = 0;
        bound.CanExecuteChanged += (_, _) => notes++;

        bound.CanExecute(null).Should().BeFalse("the source reads \"locked\"");

        selected = "beta";
        bound.Execute(null);
        selected = "gamma";
        using var confirmed = new ConfirmationDecoratorCommand(bound, () => Task.FromResult(true));
        await confirmed.ExecuteAsync(null);
        received.Should().Equal("beta", "gamma");

        remove.RaiseCanExecuteChanged();
        notes.Should().Be(1, "the parameterized command raised one change");

        ((IDisposable)bound).Dispose();
        bound.CanExecute(null).Should().BeFalse("a disposed result is inert");
        remove.Execute("delta");
        received.Should().Equal("beta", "gamma", "delta");
    }
}
