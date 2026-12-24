using FluentAssertions;
using VMx.Capabilities;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: CHOICE-001 to CHOICE-005 — ChoiceState&lt;T&gt;, one value among N
/// (spec/14-capabilities.md §5; ADR-0449).
/// </summary>
public class ChoiceStateConformanceTests
{
    private static readonly string[] s_values = ["a", "b", "c"];
    private static readonly string[] s_parameters = ["a", "b", "c", "d", "z"];

    // The values of the rows for which flag is true.
    private static IEnumerable<string> RowsWith(ChoiceState<string> choice, Func<ChoiceOption<string>, bool> flag)
        => choice.Options.Where(flag).Select(row => row.Value);

    /// <summary>CHOICE-001: Current starts at the first value or at a valid initial value.</summary>
    [Fact, Trait("Conformance", "CHOICE-001")]
    public void CHOICE_001_StartsAtTheFirstOrTheInitialValue()
    {
        using var first = new ChoiceState<string>(s_values);
        using var second = new ChoiceState<string>(s_values, "b", enabled: value => value != "b");

        first.Current.Should().Be("a");
        second.Current.Should().Be("b");
        first.Values.Should().Equal("a", "b", "c");
        second.Values.Should().Equal("a", "b", "c");
    }

    /// <summary>CHOICE-001: Values does not change when the caller changes its list.</summary>
    [Fact, Trait("Conformance", "CHOICE-001")]
    public void CHOICE_001_KeepsItsValues_WhenTheCallerChangesTheList()
    {
        var values = new List<string> { "a", "b", "c" };
        using var choice = new ChoiceState<string>(values);

        values.Add("d");
        values[0] = "z";

        choice.Values.Should().Equal("a", "b", "c");
        choice.Current.Should().Be("a");
    }

    /// <summary>CHOICE-001: an empty list, a value twice and an unknown initial value fail.</summary>
    [Fact, Trait("Conformance", "CHOICE-001")]
    public void CHOICE_001_InvalidConstructionFails()
    {
        FluentActions.Invoking(() => new ChoiceState<string>([])).Should().Throw<ArgumentException>();
        FluentActions.Invoking(() => new ChoiceState<string>(["a", "b", "a"])).Should().Throw<ArgumentException>();
        FluentActions.Invoking(() => new ChoiceState<string>(s_values, "z")).Should().Throw<ArgumentException>();
    }

    /// <summary>CHOICE-002: each effective selection emits once, and a re-entrant one waits its turn.</summary>
    [Fact, Trait("Conformance", "CHOICE-002")]
    public void CHOICE_002_EmitsOncePerEffectiveSelection_InOrder()
    {
        using var choice = new ChoiceState<string>(["a", "b", "c", "d"], enabled: value => value != "d");
        var first = new List<string>();
        var second = new List<string>();
        var currentInside = new List<string>();
        using var following = choice.CurrentChanged.Subscribe(value =>
        {
            first.Add(value);
            if (value != "c") return;
            choice.Select("a");
            // The state changes at once; only the delivery waits.
            currentInside.Add(choice.Current);
        });
        using var recording = choice.CurrentChanged.Subscribe(second.Add);

        first.Should().BeEmpty();
        second.Should().BeEmpty();
        s_parameters.Select(choice.CanSelect).Should().Equal(true, true, true, false, false);

        foreach (var value in new[] { "b", "b", "z", "d" }) choice.Select(value);
        choice.Current.Should().Be("b");
        first.Should().Equal("b");
        second.Should().Equal("b");

        choice.Select("c");
        first.Should().Equal("b", "c", "a");
        second.Should().Equal("b", "c", "a");
        currentInside.Should().Equal("a");
        choice.Current.Should().Be("a");
    }

    /// <summary>CHOICE-003: the rows describe the values around the current one.</summary>
    [Fact, Trait("Conformance", "CHOICE-003")]
    public void CHOICE_003_RowsDescribeTheValuesAroundTheCurrentOne()
    {
        var disabled = new HashSet<string> { "c" };
        using var choice = new ChoiceState<string>(
            s_values, "b", label: value => value.ToUpperInvariant(), enabled: value => !disabled.Contains(value));

        choice.Options.Select(row => (row.Value, row.Label)).Should().Equal(("a", "A"), ("b", "B"), ("c", "C"));
        RowsWith(choice, row => row.IsCurrent).Should().Equal("b");
        RowsWith(choice, row => row.IsEnabled).Should().Equal("a", "b");
        RowsWith(choice, row => row.IsBeforeCurrent).Should().Equal("a");
        RowsWith(choice, row => row.IsAfterCurrent).Should().Equal("c");

        choice.Select("a");
        RowsWith(choice, row => row.IsCurrent).Should().Equal("a");
        RowsWith(choice, row => row.IsBeforeCurrent).Should().BeEmpty();
        RowsWith(choice, row => row.IsAfterCurrent).Should().Equal("b");

        disabled.Clear();
        choice.Select("c");
        RowsWith(choice, row => row.IsCurrent).Should().Equal("c");
        RowsWith(choice, row => row.IsBeforeCurrent).Should().Equal("b");
        RowsWith(choice, row => row.IsAfterCurrent).Should().BeEmpty();

        disabled.Add("c");
        choice.Current.Should().Be("c");
        // A row has value equality.
        (choice.Options[2] == new ChoiceOption<string>("c", "C", IsCurrent: true, IsEnabled: false, IsBeforeCurrent: false, IsAfterCurrent: false))
            .Should().BeTrue();
    }

    /// <summary>CHOICE-003: the default label of a string value is that string.</summary>
    [Fact, Trait("Conformance", "CHOICE-003")]
    public void CHOICE_003_TheDefaultLabelOfAStringIsThatString()
    {
        using var choice = new ChoiceState<string>(s_values);
        choice.Options.Select(row => row.Label).Should().Equal("a", "b", "c");
    }

    /// <summary>CHOICE-004: the command selects its parameter and raises once per effective change.</summary>
    [Fact, Trait("Conformance", "CHOICE-004")]
    public void CHOICE_004_TheSelectCommandSelectsItsParameter()
    {
        using var choice = new ChoiceState<string>(s_values, enabled: value => value != "c");
        var failures = 0;
        using var failing = choice.CurrentChanged.Subscribe(_ =>
        {
            failures++;
            throw new InvalidOperationException("consumer fails");
        });
        var command = choice.SelectCommand;
        var raised = 0;
        command.CanExecuteChanged += (_, _) => raised++;

        foreach (var value in s_parameters)
            command.CanExecute(value).Should().Be(choice.CanSelect(value), "the parameter is {0}", value);
        s_parameters.Select(command.CanExecute).Should().Equal(true, true, false, false, false);

        foreach (var value in new[] { "c", "z", "a" }) command.Execute(value);
        choice.Current.Should().Be("a");
        raised.Should().Be(0);

        command.Execute("b");
        choice.Current.Should().Be("b");
        raised.Should().Be(1);

        choice.Invoking(c => c.Select("a")).Should().NotThrow();
        choice.Current.Should().Be("a");
        raised.Should().Be(2);
        failures.Should().Be(2);
        choice.SelectCommand.Should().BeSameAs(command);
    }

    /// <summary>CHOICE-005: disposal completes the stream once and makes the helper inert.</summary>
    [Fact, Trait("Conformance", "CHOICE-005")]
    public void CHOICE_005_DisposalCompletesTheStreamOnce_AndMakesTheHelperInert()
    {
        var choice = new ChoiceState<string>(s_values, "b");
        var command = choice.SelectCommand;
        var log = new List<string>();
        using var subscription = choice.CurrentChanged.Subscribe(log.Add, () => log.Add("completed"));

        choice.Dispose();
        choice.Dispose();
        choice.Select("c");
        command.Execute("c");

        log.Should().Equal("completed");
        choice.Current.Should().Be("b");
        choice.Values.Should().Equal("a", "b", "c");
        choice.CanSelect("c").Should().BeFalse();
        command.CanExecute("c").Should().BeFalse();
        RowsWith(choice, row => row.IsEnabled).Should().BeEmpty();

        var late = new List<string>();
        using var lateSubscription = choice.CurrentChanged.Subscribe(late.Add, () => late.Add("completed"));
        late.Should().Equal("completed");
    }

    /// <summary>CHOICE-005: a command first read after disposal is inert.</summary>
    [Fact, Trait("Conformance", "CHOICE-005")]
    public void CHOICE_005_ACommandFirstReadAfterDisposalIsInert()
    {
        var choice = new ChoiceState<string>(s_values);
        choice.Dispose();

        var command = choice.SelectCommand;
        command.Execute("b");

        command.CanExecute("b").Should().BeFalse();
        choice.Current.Should().Be("a");
        choice.SelectCommand.Should().BeSameAs(command);
    }
}
