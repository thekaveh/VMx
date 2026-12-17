using System.Reactive.Linq;
using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Properties;
using Xunit;

namespace VMx.Tests;

/// <summary>Recipe test for many typed sources (ADR-0357). No conformance ID.</summary>
public class DerivedPropertyRecipeTests
{
    [Fact]
    public void Six_Typed_Sources_Recompute_On_Every_Source()
    {
        // docs-snippet:start derived-six-sources
        var name = new BehaviorSubject<string>("ada");
        var count = new BehaviorSubject<int>(1);
        var tags = new BehaviorSubject<IReadOnlyList<string>>(new List<string> { "x" });
        var pinned = new BehaviorSubject<bool>(false);
        var updated = new BehaviorSubject<DateTime>(new DateTime(2026, 1, 1));
        var id = new BehaviorSubject<long>(7);
        using var summary = DerivedProperty.From(
            Observable.CombineLatest(name, count, tags, pinned, updated, id,
                (n, c, t, p, u, i) => (Name: n, Count: c, Tags: t, Pinned: p, Updated: u, Id: i)),
            s => $"{s.Name.ToUpperInvariant()}:{s.Count + 1}:{string.Join(",", s.Tags)}:{s.Pinned}:{s.Updated.Year}:{s.Id}");
        // docs-snippet:end derived-six-sources

        summary.Value.Should().Be("ADA:2:x:False:2026:7");
        count.OnNext(2);
        summary.Value.Should().Be("ADA:3:x:False:2026:7");
        id.OnNext(8);
        summary.Value.Should().Be("ADA:3:x:False:2026:8");
    }
}
