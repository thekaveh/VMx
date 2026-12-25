using System.Reactive.Linq;
using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// DPROP-018: Values replays the current value, then delivers each later value.
/// DPROP-019: Values completes at disposal and adds no source subscription.
/// DPROP-020: Values keeps the stored order when a subscriber changes a source
/// (spec/15 §4.3, ADR-0450).
/// </summary>
public class DPROP_018_to_020_DerivedPropertyValues_Tests
{
    private const int Done = -1;

    // Records each value, and Done for the completion, in order.
    private static List<int> Record(IObservable<int> stream)
    {
        var seen = new List<int>();
        stream.Subscribe(seen.Add, () => seen.Add(Done));
        return seen;
    }

    [Fact, Trait("Conformance", "DPROP-018")]
    public void DPROP_018_Values_Replays_The_Current_Value_Then_Delivers_Each_Later_Value()
    {
        using var source = new Subject<int>();
        using var property = DerivedProperty.From(source, x => x);
        var a = new List<int>();
        var log = new List<(string, int, int)>();
        property.Values.Subscribe(value =>
        {
            a.Add(value);
            log.Add(("A", value, property.Value));
            throw new InvalidOperationException("subscriber A failed");
        });
        property.ValueChanged.Subscribe(value => log.Add(("C", value, property.Value)));

        source.Invoking(s => s.OnNext(1)).Should().NotThrow();
        source.OnNext(1);
        var b = Record(property.Values);
        b.Should().Equal(1);
        property.Values.Subscribe(value => log.Add(("B", value, property.Value)));
        source.Invoking(s => s.OnNext(2)).Should().NotThrow();

        a.Should().Equal(1, 2);
        b.Should().Equal(1, 2);
        log.Should().Equal(("A", 1, 1), ("B", 1, 1), ("C", 2, 2), ("A", 2, 2), ("B", 2, 2));
    }

    [Fact, Trait("Conformance", "DPROP-019")]
    public void DPROP_019_Values_Completes_At_Disposal_And_Adds_No_Source_Subscription()
    {
        using var source = new BehaviorSubject<int>(7);
        var subscriptions = 0;
        var counted = Observable.Defer(() =>
        {
            subscriptions++;
            return source;
        });
        var property = DerivedProperty.From(counted, x => x);
        var a = Record(property.Values);
        var b = Record(property.Values);

        source.OnCompleted();
        a.Should().Equal(7);
        b.Should().Equal(7);
        Record(property.Values).Should().Equal(7);

        property.Dispose();
        property.Dispose();
        a.Should().Equal(7, Done);
        b.Should().Equal(7, Done);
        Record(property.Values).Should().Equal(Done);
        subscriptions.Should().Be(1);
    }

    [Fact, Trait("Conformance", "DPROP-019")]
    public void DPROP_019_A_Subscriber_That_Disposes_Ends_Every_Subscriber_After_The_Same_Value()
    {
        using var source = new BehaviorSubject<int>(1);
        var property = DerivedProperty.From(source, x => x);
        var a = new List<int>();
        property.Values.Subscribe(value =>
        {
            a.Add(value);
            if (value == 2) property.Dispose();
        }, () => a.Add(Done));
        var b = Record(property.Values);

        source.OnNext(2);
        a.Should().Equal(1, 2, Done);
        b.Should().Equal(1, 2, Done);
    }

    [Fact, Trait("Conformance", "DPROP-020")]
    public void DPROP_020_Values_Keeps_The_Stored_Order_When_A_Subscriber_Changes_A_Source()
    {
        using var source = new BehaviorSubject<int>(1);
        using var property = DerivedProperty.From(source, x => x);
        var a = new List<int>();
        var c = new List<int>();
        List<int>? fromA = null;
        List<int>? fromC = null;
        // A records a value at the end of its callback, so a nested delivery would come first.
        property.Values.Subscribe(value =>
        {
            if (value == 2) source.OnNext(3);
            if (value == 6) fromA = Record(property.Values);
            a.Add(value);
        });
        var b = Record(property.Values);
        property.ValueChanged.Subscribe(value =>
        {
            c.Add(value);
            if (value == 4) source.OnNext(5);
            if (value == 6) fromC = Record(property.Values);
        });

        source.OnNext(2);
        a.Should().Equal(1, 2, 3);
        b.Should().Equal(1, 2, 3);
        c.Should().Equal(2, 3);

        source.OnNext(4);
        a.Skip(3).Should().Equal(4, 5);
        b.Skip(3).Should().Equal(4, 5);

        source.OnNext(6);
        fromA.Should().Equal(6);
        fromC.Should().Equal(6);

        var late = new List<int>();
        property.Values.Subscribe(value =>
        {
            late.Add(value);
            if (value == 6) source.OnNext(7);
        });
        late.Should().Equal(6, 7);
        a.Skip(5).Should().Equal(6, 7);
        b.Skip(5).Should().Equal(6, 7);
    }
}
