using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// DPROP-015: a failing transform stops one recompute, and the property recovers.
/// DPROP-016: a failing or completing source keeps the last value.
/// DPROP-017: equality follows the flavor's comparison (spec/15 §4.2, §6, ADR-0358).
/// </summary>
public class DPROP_015_to_017_DerivedPropertyFailures_Tests
{
    private sealed class TransformFailure() : Exception("transform failed");

    [Fact, Trait("Conformance", "DPROP-015")]
    public void DPROP_015_Failing_Transform_Stops_One_Recompute_And_Recovers()
    {
        using var source = new Subject<int>();
        using var property = DerivedProperty.From(source, x =>
        {
            if (x == 2) throw new TransformFailure();
            return x * 10;
        });
        var changes = new List<int>();
        property.ValueChanged.Subscribe(changes.Add);

        source.OnNext(1);
        source.Invoking(s => s.OnNext(2)).Should().NotThrow();
        property.Value.Should().Be(10);
        changes.Should().BeEmpty();

        source.OnNext(3);
        property.Value.Should().Be(30);
        changes.Should().Equal(30);
    }

    [Fact, Trait("Conformance", "DPROP-015")]
    public void DPROP_015_Failing_First_Computation_Leaves_No_Value_Until_A_Later_One_Succeeds()
    {
        using var first = new BehaviorSubject<int>(2);
        using var second = new BehaviorSubject<int>(0);
        using var property = DerivedProperty.From(first, second, (head, tail) =>
        {
            if (head == 2) throw new TransformFailure();
            return head * 10 + tail;
        });
        var changes = new List<int>();
        property.ValueChanged.Subscribe(changes.Add);

        property.Invoking(p => _ = p.Value).Should().Throw<InvalidOperationException>();

        first.OnNext(1);
        property.Value.Should().Be(10);
        changes.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "DPROP-016")]
    public void DPROP_016_Failing_Source_Keeps_The_Last_Value_And_Does_Not_Complete_ValueChanged()
    {
        using var source = new Subject<int>();
        using var property = DerivedProperty.From(source, x => x * 10);
        var completed = false;
        property.ValueChanged.Subscribe(_ => { }, () => completed = true);
        source.OnNext(1);

        source.Invoking(s => s.OnError(new TransformFailure())).Should().NotThrow();
        property.Value.Should().Be(10);
        completed.Should().BeFalse();

        property.Dispose();
        completed.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "DPROP-016")]
    public void DPROP_016_Completing_Source_Keeps_The_Last_Value_Until_Dispose()
    {
        using var source = new Subject<int>();
        using var property = DerivedProperty.From(source, x => x * 10);
        var completed = false;
        property.ValueChanged.Subscribe(_ => { }, () => completed = true);
        source.OnNext(1);

        source.OnCompleted();
        property.Value.Should().Be(10);
        completed.Should().BeFalse();

        property.Dispose();
        completed.Should().BeTrue();
    }

    [Fact, Trait("Conformance", "DPROP-017")]
    public void DPROP_017_Equality_Uses_The_Default_Comparer_NaN_Equals_NaN_And_Zero_Equals_NegativeZero()
    {
        using var source = new Subject<double>();
        using var property = DerivedProperty.From(source, x => x);
        var changes = new List<double>();
        property.ValueChanged.Subscribe(changes.Add);

        foreach (var value in new[] { 1.0, double.NaN, double.NaN, 0.0, -0.0 })
            source.OnNext(value);

        changes.Should().Equal(double.NaN, 0.0);
    }

    [Fact, Trait("Conformance", "DPROP-017")]
    public void DPROP_017_Value_Equal_New_Instance_Is_Not_Republished()
    {
        using var source = new Subject<Point>();
        using var property = DerivedProperty.From(source, x => x);
        var changes = new List<Point>();
        property.ValueChanged.Subscribe(changes.Add);

        source.OnNext(new Point(1));
        source.OnNext(new Point(1));

        changes.Should().BeEmpty();
    }

    private sealed record Point(int X);
}
