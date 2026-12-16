using FluentAssertions;
using VMx.Dialogs;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>Conformance tests for the modal dismissal signal (spec/19 §3, ADR-0319).</summary>
public class DIA_014_to_015_ModalDismissalSignal_Tests
{
    [Fact, Trait("Conformance", "DIA-014")]
    public void DIA_014_Subscriber_Receives_The_Result_Once_Before_Dismiss_Returns()
    {
        var modal = new ModalVM<string>("cancel");
        var stack = new List<ModalVM<string>> { modal };
        var received = new List<string>();
        var seenDuringDelivery = new List<(bool IsDismissed, string? Result)>();
        var completions = 0;
        using var subscription = modal.Dismissed.Subscribe(
            value =>
            {
                received.Add(value);
                seenDuringDelivery.Add((modal.IsDismissed, modal.Result));
                stack.Remove(modal);
            },
            () => completions++);

        modal.Dismiss("chosen");

        received.Should().Equal("chosen");
        seenDuringDelivery.Should().Equal((true, "chosen"));
        completions.Should().Be(1);
        stack.Should().BeEmpty("the presenter drops the modal before Dismiss returns");
    }

    [Fact, Trait("Conformance", "DIA-014")]
    public void DIA_014_Later_Dismiss_And_Dispose_Deliver_Nothing()
    {
        var modal = new ModalVM<string>("cancel");
        var stack = new List<ModalVM<string>> { modal };
        var received = new List<string>();
        var completions = 0;
        using var subscription = modal.Dismissed.Subscribe(
            value =>
            {
                received.Add(value);
                stack.Remove(modal);
            },
            () => completions++);

        modal.Dismiss("first");
        modal.Dismiss("second");
        modal.Dispose();

        received.Should().Equal("first");
        completions.Should().Be(1);
        stack.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "DIA-014")]
    public void DIA_014_Dispose_On_An_Undismissed_Modal_Delivers_The_Cancellation_Result()
    {
        var modal = new ModalVM<string>("cancel");
        var stack = new List<ModalVM<string>> { modal };
        var received = new List<string>();
        var completions = 0;
        using var subscription = modal.Dismissed.Subscribe(
            value =>
            {
                received.Add(value);
                stack.Remove(modal);
            },
            () => completions++);

        modal.Dispose();

        received.Should().Equal("cancel");
        completions.Should().Be(1);
        stack.Should().BeEmpty();
    }

    [Fact, Trait("Conformance", "DIA-015")]
    public void DIA_015_Late_Subscriber_Receives_The_Stored_Result_At_Once_Then_Completion()
    {
        var modal = new ModalVM<string>("cancel");
        modal.Dismiss("chosen");
        var received = new List<string>();
        var completions = 0;

        using var subscription = modal.Dismissed.Subscribe(value => received.Add(value), () => completions++);

        received.Should().Equal("chosen");
        completions.Should().Be(1);
    }

    [Fact, Trait("Conformance", "DIA-015")]
    public void DIA_015_Failing_Subscriber_Does_Not_Stop_The_Next_One_Or_Dismiss()
    {
        var modal = new ModalVM<string>("cancel");
        var received = new List<string>();
        using var failing = modal.Dismissed.Subscribe(_ => throw new InvalidOperationException("subscriber failure"));
        using var healthy = modal.Dismissed.Subscribe(value => received.Add(value));

        var dismiss = () => modal.Dismiss("chosen");

        dismiss.Should().NotThrow();
        received.Should().Equal("chosen");
        modal.Result.Should().Be("chosen");
    }

    [Fact, Trait("Conformance", "DIA-015")]
    public void DIA_015_Failing_Completion_Does_Not_Stop_The_Next_One_Or_Dismiss()
    {
        var modal = new ModalVM<string>("cancel");
        var completions = 0;
        using var failing = modal.Dismissed.Subscribe(_ => { }, () => throw new InvalidOperationException("completion failure"));
        using var healthy = modal.Dismissed.Subscribe(_ => { }, () => completions++);

        var dismiss = () => modal.Dismiss("chosen");

        dismiss.Should().NotThrow();
        completions.Should().Be(1);
        modal.Result.Should().Be("chosen");
    }
}
