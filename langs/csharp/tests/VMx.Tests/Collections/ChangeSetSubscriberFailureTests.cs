using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Tests.Collections;

/// <summary>
/// Disposing a <see cref="ChangeSet{TKey}"/> completes every <c>Pending</c> subscriber and then
/// raises the first completion failure (spec/21 §10.3 and §10.4, ADR-0398).
/// </summary>
public class ChangeSetSubscriberFailureTests
{
    [Fact]
    public void Dispose_Completes_Every_Subscriber_Then_Throws_The_First_Failure()
    {
        var changes = new ChangeSet<int>();
        var completed = 0;
        using var a = changes.Pending.Subscribe(_ => { }, () => throw new InvalidOperationException("A"));
        using var b = changes.Pending.Subscribe(_ => { }, () => completed++);

        var act = () => changes.Dispose();

        act.Should().Throw<InvalidOperationException>().WithMessage("A");
        completed.Should().Be(1);
        act.Should().NotThrow("a second Dispose does nothing");
    }
}
