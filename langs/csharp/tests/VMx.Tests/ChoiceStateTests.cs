using FluentAssertions;
using VMx.Capabilities;
using Xunit;

namespace VMx.Tests;

/// <summary>Edge cases of <see cref="ChoiceState{T}"/> that no conformance ID covers (spec/14 §5).</summary>
public sealed class ChoiceStateTests
{
    [Fact]
    public void A_Failure_Of_Enabled_Reaches_The_Caller_And_Changes_Nothing()
    {
        // §5.2 rule 7.
        using var choice = new ChoiceState<string>(["a", "b"], enabled: _ => throw new InvalidOperationException("enabled"));
        var seen = new List<string>();
        using var subscription = choice.CurrentChanged.Subscribe(seen.Add);

        choice.Invoking(c => c.Select("b")).Should().Throw<InvalidOperationException>().WithMessage("enabled");
        choice.SelectCommand.CanExecute("b").Should().BeFalse();
        choice.Current.Should().Be("a");
        seen.Should().BeEmpty();
    }

    [Fact]
    public void Enabled_Can_Select_Or_Dispose()
    {
        ChoiceState<string>? selecting = null;
        var seen = new List<string>();
        var first = true;
        selecting = new ChoiceState<string>(["a", "b", "c"], enabled: _ =>
        {
            if (!first) return true;
            first = false;
            selecting!.Select("b");
            return true;
        });
        using var subscription = selecting.CurrentChanged.Subscribe(seen.Add);
        selecting.Select("b");
        seen.Should().Equal("b");

        ChoiceState<string>? disposing = null;
        disposing = new ChoiceState<string>(["a", "b"], enabled: _ =>
        {
            disposing!.Dispose();
            return true;
        });
        disposing.Select("b");
        disposing.Current.Should().Be("a");
    }

    [Fact]
    public void A_Subscriber_Can_Dispose_The_Helper_During_A_Delivery()
    {
        // §5.5 rule 4: a value that waits is not delivered.
        var choice = new ChoiceState<string>(["a", "b", "c"]);
        var log = new List<string>();
        using var subscription = choice.CurrentChanged.Subscribe(value =>
        {
            log.Add(value);
            choice.Select("c");
            choice.Dispose();
        }, () => log.Add("completed"));

        choice.Select("b");
        log.Should().Equal("b", "completed");
        choice.Current.Should().Be("c");
    }

    [Fact]
    public void Disposal_Runs_Every_Step_And_Rethrows_The_First_Failure()
    {
        // §5.5 rule 2.
        var choice = new ChoiceState<string>(["a", "b"]);
        choice.SelectCommand.CanExecuteChanged += (_, _) => throw new InvalidOperationException("command");
        var completed = 0;
        using var failing = choice.CurrentChanged.Subscribe(_ => { }, () => throw new InvalidOperationException("stream"));
        using var counting = choice.CurrentChanged.Subscribe(_ => { }, () => completed++);

        choice.Invoking(c => c.Dispose()).Should().Throw<InvalidOperationException>().WithMessage("command");
        completed.Should().Be(1);
        choice.SelectCommand.CanExecute("b").Should().BeFalse();
    }

    [Fact]
    public void Values_Use_The_Default_Equality_Comparer()
    {
        // §5.1 rule 7: this comparer holds a NaN equal to itself.
        using var choice = new ChoiceState<double>([1, double.NaN]);
        choice.Select(double.NaN);
        choice.Current.Should().Be(double.NaN);
    }

    [Fact]
    public void The_Command_Refuses_A_Null_Reference_That_Select_Accepts()
    {
        // §5.4 rule 6, ADR-0312.
        using var choice = new ChoiceState<string?>(["a", null], label: value => value ?? "none");
        choice.SelectCommand.CanExecute(null).Should().BeFalse();
        choice.Select(null);
        choice.Current.Should().BeNull();
        choice.Options[1].Label.Should().Be("none");

        using var optional = new ChoiceState<int?>([1, null], initial: null);
        optional.Current.Should().BeNull();
        optional.SelectCommand.Execute(1);
        optional.SelectCommand.Execute(null);
        optional.Current.Should().BeNull();
    }
}
