using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Tests;

public sealed class DerivedPropertyFromManyTests
{
    [Fact]
    public void FromMany_Is_An_Obsolete_Alias_Of_FromSources()
    {
        using var first = new BehaviorSubject<object?>(1);
        using var second = new BehaviorSubject<object?>(2);
        IObservable<object?>[] sources = [first, second];
        Func<IReadOnlyList<object?>, int> sum = values => (int)values[0]! + (int)values[1]!;

#pragma warning disable CS0618 // FromMany is obsolete; this test covers the alias.
        using var viaMany = DerivedProperty.FromMany(sources, sum);
#pragma warning restore CS0618
        using var viaSources = DerivedProperty.FromSources(sources, sum);

        viaMany.Value.Should().Be(3);
        viaSources.Value.Should().Be(3);
    }
}
