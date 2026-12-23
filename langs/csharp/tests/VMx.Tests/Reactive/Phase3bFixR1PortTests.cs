using FluentAssertions;
using VMx.Capabilities;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>Two tests of the prototype's <c>fix-r1.test.ts</c>, with a library object and with <c>Read</c>.</summary>
[Collection("Reactive")]
public sealed class Phase3bFixR1PortTests : NativeTrackingTests
{
    [Fact]
    public void A_Library_Mutation_Of_An_Untouched_Object_Inside_A_Computed_Throws_Before_It_Changes_Anything()
    {
        // R5.7, R16.7 (fix-r1 L72).
        var expansion = new ExpandableState();
        var meddler = new Watch<bool>(new MessageHub(), () =>
        {
            expansion.Expand();
            return true;
        });

        ThrownBy(() => _ = meddler.Value).Should().BeOfType<ReactiveWriteException>();
        expansion.IsExpanded.Should().BeFalse();
    }

    [Fact]
    public void Read_Of_A_Containers_Count_Follows_Its_Collection_Changes()
    {
        // R15.1, R15.3 (fix-r1 L183).
        var hub = new MessageHub();
        var list = List(hub);
        var summary = new Watch<string>(hub, () => $"{ReactiveGraph.Read(list, nameof(list.Count), () => list.Count)} rows");

        list.Add(Row(hub, "row"));
        summary.Announced.Should().Equal("1 rows");
    }
}
