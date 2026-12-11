using FluentAssertions;
using VMx.Commands;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// CMDD-021 and CMDD-022: the command wrappers forward the blocked reason (spec/04-commands.md
/// §8.1 to §8.3, ADR-0331). A decorator and a confirmation decorator report their inner command's
/// reason. A composite reports a reason only while every child is blocked, and the first non-null
/// child reason in child order is the one it reports. A disposed wrapper reports none, and each
/// query passes the parameter on as <c>CanExecute</c> does.
/// </summary>
public class CMDD_021_to_022_WrapperBlockedReason_Tests
{
    // Blocked for any number above 2, so the parameter decides the reason.
    private static RelayCommand<int> OverTwo() => RelayCommand<int>.Builder()
        .Task(_ => { })
        .BlockedReason(n => n > 2 ? $"{n} is over the limit" : null)
        .Build();

    [Fact, Trait("Conformance", "CMDD-021")]
    public void CMDD_021_Decorator_Reports_The_Inner_Blocked_Reason()
    {
        var reads = 0;
        var inner = RelayCommand.Builder()
            .Task(() => { })
            .BlockedReason(() =>
            {
                reads++;
                return "locked";
            })
            .Build();
        using var decorator = new DecoratorCommand(inner);
        using var confirmation = new ConfirmationDecoratorCommand(inner, () => Task.FromResult(true));

        decorator.CanExecute(null).Should().BeFalse("the inner command is locked");
        decorator.BlockedReason(null).Should().Be("locked", "the decorator reports its inner command's reason");
        confirmation.CanExecute(null).Should().BeFalse("the inner command is locked");
        confirmation.BlockedReason(null).Should().Be("locked", "the confirmation decorator reports its inner command's reason");

        decorator.Dispose();
        confirmation.Dispose();
        var readsWhenDisposed = reads;
        decorator.BlockedReason(null).Should().BeNull("a disposed decorator reports no reason");
        confirmation.BlockedReason(null).Should().BeNull("a disposed confirmation decorator reports no reason");
        reads.Should().Be(readsWhenDisposed, "a disposed wrapper reads no inner command");

        using var sizedDecorator = new DecoratorCommand(OverTwo());
        sizedDecorator.BlockedReason(5).Should().Be("5 is over the limit", "the parameter reaches the inner reason");
        sizedDecorator.BlockedReason(1).Should().BeNull("the inner reason is null for 1");
    }

    [Fact, Trait("Conformance", "CMDD-022")]
    public void CMDD_022_Composite_Reports_A_Reason_Only_When_Every_Child_Is_Blocked()
    {
        string? reasonOfB = "b";
        var a = RelayCommand.Builder().Task(() => { }).BlockedReason(() => "a").Build();
        var b = RelayCommand.Builder().Task(() => { }).BlockedReason(() => reasonOfB).Build();
        using var composite = new CompositeCommand(a, b);

        composite.CanExecute(null).Should().BeFalse("both children are blocked");
        composite.BlockedReason(null).Should().Be("a", "the first non-null child reason, in child order, is reported");

        reasonOfB = null;
        b.RaiseCanExecuteChanged();
        composite.CanExecute(null).Should().BeTrue("child B can execute once its reason is null");
        composite.BlockedReason(null).Should().BeNull("a composite that can execute reports no reason");

        using var blocked = new CompositeCommand(a);
        blocked.Dispose();
        blocked.BlockedReason(null).Should().BeNull("a disposed composite reports no reason");

        using var sizedComposite = new CompositeCommand(OverTwo());
        sizedComposite.BlockedReason(5).Should().Be("5 is over the limit", "the parameter reaches the child reason");
        sizedComposite.BlockedReason(1).Should().BeNull("the composite can execute for 1");
    }
}
