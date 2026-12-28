using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// DPROP-021: ValueChanged delivers a change that a subscriber causes after the
/// value that caused it, to every subscriber (spec/15 §4.3, ADR-0474 §2).
/// </summary>
public class DPROP_021_ValueChanged_Nested_Order_Tests
{
    [Fact, Trait("Conformance", "DPROP-021")]
    public void DPROP_021_ValueChanged_Delivers_The_Values_In_Order_To_Every_Subscriber()
    {
        using var source = new BehaviorSubject<int>(1);
        using var property = DerivedProperty.From(source, x => x);
        var first = new List<int>();
        var second = new List<int>();
        property.ValueChanged.Subscribe(value =>
        {
            first.Add(value);
            if (value == 2) source.OnNext(3);
        });
        property.ValueChanged.Subscribe(second.Add);

        source.OnNext(2);

        first.Should().Equal(2, 3);
        second.Should().Equal(2, 3);
        property.Value.Should().Be(3);
    }

    [Fact, Trait("Conformance", "DPROP-021")]
    public void DPROP_021_Disposal_Inside_A_Delivery_Drops_The_Waiting_Change()
    {
        using var source = new BehaviorSubject<int>(1);
        using var property = DerivedProperty.From(source, x => x);
        var second = new List<int>();
        var completions = 0;
        property.ValueChanged.Subscribe(value =>
        {
            if (value == 2)
            {
                source.OnNext(3);
                property.Dispose();
            }
        });
        property.ValueChanged.Subscribe(second.Add, () => completions++);

        source.OnNext(2);

        // Disposal completes the stream at once, so the current value does not reach
        // the later subscriber, and the waiting change 3 is dropped (ADR-0474 §2).
        second.Should().NotContain(3);
        completions.Should().Be(1);
    }
}
