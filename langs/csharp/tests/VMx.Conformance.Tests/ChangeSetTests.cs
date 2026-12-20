using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-088 to COL-092 — ChangeSet&lt;TKey&gt; keyed change marks
/// (spec/21-collections.md §10; ADR-0309).
/// COL-088: marks of one key coalesce by the §10.1 table; a key that leaves the set re-enters at the end.
/// COL-089: Take returns the set's order in three lists and empties the set.
/// COL-090: Pending emits once per empty-to-non-empty mark and has no replay.
/// COL-091: a mark made during a flush belongs to the next take.
/// COL-092: Dispose clears the set, completes Pending once and makes later calls inert.
/// </summary>
public class ChangeSetTests
{
    // ── COL-088 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-088: marks of one key combine by the spec/21 §10.1 table, and a key that leaves the set
    /// re-enters at the end of the order.
    ///
    /// Given an empty set, when a (added, changed), b (added, removed), c (removed, added),
    /// d (changed, removed), e (removed, changed), f (changed, added), then b (added),
    /// Then Count is 6, Added is [a, b], Changed is [c, f] and Removed is [d, e].
    /// </summary>
    [Fact, Trait("Conformance", "COL-088")]
    public void COL_088_MarksCoalescePerKey_AndLeavingKeyReentersAtEnd()
    {
        using var sut = new ChangeSet<string>();

        sut.MarkAdded("a");
        sut.MarkChanged("a");
        sut.MarkAdded("b");
        sut.MarkRemoved("b");
        sut.MarkRemoved("c");
        sut.MarkAdded("c");
        sut.MarkChanged("d");
        sut.MarkRemoved("d");
        sut.MarkRemoved("e");
        sut.MarkChanged("e");
        sut.MarkChanged("f");
        sut.MarkAdded("f");
        sut.MarkAdded("b");

        sut.Count.Should().Be(6);
        var diff = sut.Take();
        diff.Added.Should().Equal("a", "b");
        diff.Changed.Should().Equal("c", "f");
        diff.Removed.Should().Equal("d", "e");
    }

    /// <summary>
    /// COL-088: every cell of the spec/21 §10.1 table. The expected value is the pending kind after
    /// one mark on a key that holds <paramref name="pending"/>; "none" means the key left the set.
    /// </summary>
    [Theory, Trait("Conformance", "COL-088")]
    [InlineData("none", "added", "added")]
    [InlineData("none", "changed", "changed")]
    [InlineData("none", "removed", "removed")]
    [InlineData("added", "added", "added")]
    [InlineData("added", "changed", "added")]
    [InlineData("added", "removed", "none")]
    [InlineData("changed", "added", "changed")]
    [InlineData("changed", "changed", "changed")]
    [InlineData("changed", "removed", "removed")]
    [InlineData("removed", "added", "changed")]
    [InlineData("removed", "changed", "removed")]
    [InlineData("removed", "removed", "removed")]
    public void COL_088_CoalescingTable_MatchesSpec(string pending, string mark, string expected)
    {
        using var sut = new ChangeSet<string>();
        if (pending != "none") Mark(sut, pending, "k");

        Mark(sut, mark, "k");

        if (expected == "none")
        {
            sut.IsEmpty.Should().BeTrue();
            return;
        }

        var diff = sut.Take();
        Kind(diff, expected).Should().Equal("k");
        diff.Added.Concat(diff.Changed).Concat(diff.Removed).Should().HaveCount(1);
    }

    // ── COL-089 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-089: Take returns each list in the set's order and then the set is empty.
    ///
    /// Given keys x, y and z marked changed in that order, then x marked removed,
    /// When Take runs twice,
    /// Then the first take has Changed [y, z] and Removed [x], IsEmpty is true, and the second take
    /// has three empty lists.
    /// </summary>
    [Fact, Trait("Conformance", "COL-089")]
    public void COL_089_Take_ReturnsSetOrder_AndEmptiesTheSet()
    {
        using var sut = new ChangeSet<string>();
        sut.MarkChanged("x");
        sut.MarkChanged("y");
        sut.MarkChanged("z");
        sut.MarkRemoved("x");

        var first = sut.Take();
        first.Added.Should().BeEmpty();
        first.Changed.Should().Equal("y", "z");
        first.Removed.Should().Equal("x");
        sut.IsEmpty.Should().BeTrue();

        var second = sut.Take();
        second.Added.Should().BeEmpty();
        second.Changed.Should().BeEmpty();
        second.Removed.Should().BeEmpty();
    }

    // ── COL-090 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-090: Pending emits once per empty-to-non-empty mark, and a subscriber added after an emission
    /// receives no replay.
    ///
    /// Given a subscriber to Pending, when keys 1, 2 and 1 are marked changed, Take runs, and key 3 is
    /// marked changed, then the subscriber saw two emissions, one at the first mark and one at the last,
    /// and a subscriber added after the first emission received nothing until the live emission.
    /// </summary>
    [Fact, Trait("Conformance", "COL-090")]
    public void COL_090_Pending_EmitsOncePerEmptyToNonEmptyMark_WithoutReplay()
    {
        using var sut = new ChangeSet<int>();
        var emissions = 0;
        using var subscription = sut.Pending.Subscribe(_ => emissions++);

        sut.MarkChanged(1);
        emissions.Should().Be(1);

        var late = 0;
        using var lateSubscription = sut.Pending.Subscribe(_ => late++);
        late.Should().Be(0, "a subscriber added after an emission gets no replay");

        sut.MarkChanged(2);
        sut.MarkChanged(1);
        emissions.Should().Be(1, "marks on a non-empty set do not emit");

        sut.Take();
        sut.MarkChanged(3);

        emissions.Should().Be(2);
        late.Should().Be(1);
    }

    // ── COL-091 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-091: a mark made during a flush belongs to the next take, and the set is not lost.
    ///
    /// Given a Pending subscriber that calls Take and records the result, and on its first call also
    /// marks key b changed, when key a is marked changed, then the recorded takes are Changed [a],
    /// then Changed [b].
    /// </summary>
    [Fact, Trait("Conformance", "COL-091")]
    public void COL_091_MarkDuringFlush_BelongsToNextTake()
    {
        using var sut = new ChangeSet<string>();
        var takes = new List<ChangeSetDiff<string>>();
        var markedDuringFlush = false;
        using var subscription = sut.Pending.Subscribe(_ =>
        {
            takes.Add(sut.Take());
            if (markedDuringFlush) return;
            markedDuringFlush = true;
            sut.MarkChanged("b");
        });

        sut.MarkChanged("a");

        takes.Should().HaveCount(2);
        takes[0].Changed.Should().Equal("a");
        takes[0].Added.Should().BeEmpty();
        takes[0].Removed.Should().BeEmpty();
        takes[1].Changed.Should().Equal("b");
        takes[1].Added.Should().BeEmpty();
        takes[1].Removed.Should().BeEmpty();
        sut.IsEmpty.Should().BeTrue();
    }

    // ── COL-092 ──────────────────────────────────────────────────────────────

    /// <summary>
    /// COL-092: Dispose clears the pending changes, completes Pending once, and later calls change nothing.
    ///
    /// Given a set with one pending key and a Pending subscriber, when Dispose runs twice and a key is
    /// then marked, then Pending completed once and emitted nothing more, Count is 0, IsEmpty is true,
    /// and Take returns three empty lists.
    /// </summary>
    [Fact, Trait("Conformance", "COL-092")]
    public void COL_092_Dispose_ClearsSet_CompletesPendingOnce_AndIsInert()
    {
        var sut = new ChangeSet<string>();
        var emissions = 0;
        var completions = 0;
        using var subscription = sut.Pending.Subscribe(_ => emissions++, () => completions++);
        sut.MarkChanged("a");
        emissions.Should().Be(1);

        sut.Dispose();
        sut.Dispose();
        sut.MarkChanged("b");
        sut.MarkAdded("c");

        completions.Should().Be(1);
        emissions.Should().Be(1);
        sut.Count.Should().Be(0);
        sut.IsEmpty.Should().BeTrue();

        var diff = sut.Take();
        diff.Added.Should().BeEmpty();
        diff.Changed.Should().BeEmpty();
        diff.Removed.Should().BeEmpty();
    }

    private static void Mark(ChangeSet<string> sut, string kind, string key)
    {
        switch (kind)
        {
            case "added":
                sut.MarkAdded(key);
                break;
            case "changed":
                sut.MarkChanged(key);
                break;
            default:
                sut.MarkRemoved(key);
                break;
        }
    }

    private static IReadOnlyList<string> Kind(ChangeSetDiff<string> diff, string kind) => kind switch
    {
        "added" => diff.Added,
        "changed" => diff.Changed,
        _ => diff.Removed,
    };

    [Fact, Trait("Conformance", "COL-098")]
    public void COL_098_A_Failing_Subscriber_Does_Not_Stop_The_Others()
    {
        using var changes = new ChangeSet<int>();
        var a = 0;
        var b = 0;
        using var subscriptionA = changes.Pending.Subscribe(_ =>
        {
            a++;
            if (a == 1) throw new InvalidOperationException("A");
        });
        using var subscriptionB = changes.Pending.Subscribe(_ => b++);

        var firstMark = () => changes.MarkAdded(1);
        firstMark.Should().Throw<InvalidOperationException>().WithMessage("A");
        _ = changes.Take();
        changes.MarkAdded(2);

        a.Should().Be(2, "the failing subscriber stays attached");
        b.Should().Be(2, "a failing subscriber does not stop a later one");

        using var selection = new SelectionSet<int>();
        var c = 0;
        var d = 0;
        using var subscriptionC = selection.Changed.Subscribe(_ =>
        {
            c++;
            if (c == 1) throw new InvalidOperationException("C");
        });
        using var subscriptionD = selection.Changed.Subscribe(_ => d++);

        var firstAdd = () => selection.Add(1);
        firstAdd.Should().Throw<InvalidOperationException>().WithMessage("C");
        selection.Add(2);

        c.Should().Be(2, "the failing subscriber stays attached");
        d.Should().Be(2, "a failing subscriber does not stop a later one");
    }
}
