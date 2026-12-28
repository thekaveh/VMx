using FluentAssertions;
using VMx.State;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// DISC-011: ActiveChanged delivers a key change that a subscriber causes after the
/// key that caused it, to every subscriber (spec/22, ADR-0474 §2).
/// </summary>
public class DISC_011_ActiveChanged_Nested_Order_Tests
{
    [Fact, Trait("Conformance", "DISC-011")]
    public void DISC_011_ActiveChanged_Delivers_The_Keys_In_Order_To_Every_Subscriber()
    {
        using var sut = new DiscriminatorVM<string>("a");
        var first = new List<string>();
        var second = new List<string>();
        sut.ActiveChanged.Subscribe(key =>
        {
            first.Add(key);
            if (key == "b") sut.SetActiveKey("c");
        });
        sut.ActiveChanged.Subscribe(second.Add);

        sut.SetActiveKey("b");

        first.Should().Equal("b", "c");
        second.Should().Equal("b", "c");
        sut.ActiveKey.Should().Be("c");
    }

    [Fact, Trait("Conformance", "DISC-011")]
    public void DISC_011_Disposal_Inside_A_Delivery_Drops_The_Waiting_Key()
    {
        using var sut = new DiscriminatorVM<string>("a");
        var second = new List<string>();
        var completions = 0;
        sut.ActiveChanged.Subscribe(key =>
        {
            if (key == "b")
            {
                sut.SetActiveKey("c");
                sut.Dispose();
            }
        });
        sut.ActiveChanged.Subscribe(second.Add, () => completions++);

        sut.SetActiveKey("b");

        // Disposal completes the stream at once, so the current key does not reach the
        // later subscriber, and the waiting key "c" is dropped (ADR-0474 §2).
        second.Should().NotContain("c");
        completions.Should().Be(1);
    }
}
