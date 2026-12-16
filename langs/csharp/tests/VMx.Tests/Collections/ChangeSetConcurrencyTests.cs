using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Tests.Collections;

/// <summary>
/// Unit tests for <see cref="ChangeSet{TKey}"/> under concurrent marks (spec/21 §10.4, ADR-0309).
/// Conformance-level tests live in VMx.Conformance.Tests.
/// </summary>
public class ChangeSetConcurrencyTests
{
    [Fact]
    public async Task FourThreadsMarkingDistinctKeys_OneTakeHoldsAll()
    {
        const int threads = 4;
        const int keysPerThread = 1000;
        using var sut = new ChangeSet<int>();
        var emissions = 0;
        using var subscription = sut.Pending.Subscribe(_ => Interlocked.Increment(ref emissions));

        var workers = Enumerable.Range(0, threads)
            .Select(thread => Task.Run(() =>
            {
                for (var i = 0; i < keysPerThread; i++)
                    sut.MarkAdded((thread * keysPerThread) + i);
            }))
            .ToArray();
        await Task.WhenAll(workers);

        sut.Count.Should().Be(threads * keysPerThread);
        emissions.Should().Be(1, "only the first mark finds the set empty");

        var diff = sut.Take();
        diff.Added.Should().HaveCount(threads * keysPerThread).And.OnlyHaveUniqueItems();
        diff.Changed.Should().BeEmpty();
        diff.Removed.Should().BeEmpty();
        sut.IsEmpty.Should().BeTrue();
    }
}
