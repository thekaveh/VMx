using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests: COL-095 to COL-097 — SelectionSet&lt;TKey&gt; keyed multi-selection
/// (spec/21-collections.md §11; ADR-0324).
/// COL-095: each effective operation emits the new Items once, and an unchanged one emits nothing.
/// COL-096: a change made during delivery reaches every subscriber in order.
/// COL-097: Dispose empties the set, completes Changed without emitting, and makes later calls inert.
/// </summary>
public class SelectionSetTests
{
    // Renders one emitted value as "[a, b]", so each test compares one string per emission.
    private static string Show<TKey>(IEnumerable<TKey> keys) => "[" + string.Join(", ", keys) + "]";

    /// <summary>
    /// COL-095: the operations of spec/21 §11.1 and the once-per-change rule of §11.2.
    ///
    /// Given an empty SelectionSet with a Changed subscriber
    /// When these run in order: add a, add a, toggle b, toggle a, add range [c, b, d], add range [c],
    /// replace [d, c, d], replace [d, c], retain keys other than c, retain all keys, clear, clear
    /// Then the subscriber received exactly [a], [a, b], [b], [b, c, d], [d, c], [d] and []
    /// And the two adds returned true and false, the toggles true and false, and Items, Count and
    /// Contains show an empty set at the end
    /// </summary>
    [Fact, Trait("Conformance", "COL-095")]
    public void COL_095_EachOperationEmitsOnce_AndNothingWhenUnchanged()
    {
        using var sut = new SelectionSet<string>();
        var received = new List<string>();
        using var subscription = sut.Changed.Subscribe(keys => received.Add(Show(keys)));

        var firstAdd = sut.Add("a");
        var secondAdd = sut.Add("a");
        var firstToggle = sut.Toggle("b");
        var secondToggle = sut.Toggle("a");
        sut.AddRange(new List<string> { "c", "b", "d" });
        sut.AddRange(new List<string> { "c" });
        sut.Replace(new List<string> { "d", "c", "d" });
        sut.Replace(new List<string> { "d", "c" });
        sut.Retain(key => key != "c");
        sut.Retain(_ => true);
        sut.Clear();
        sut.Clear();

        received.Should().Equal("[a]", "[a, b]", "[b]", "[b, c, d]", "[d, c]", "[d]", "[]");
        firstAdd.Should().BeTrue();
        secondAdd.Should().BeFalse();
        firstToggle.Should().BeTrue();
        secondToggle.Should().BeFalse();
        sut.Items.Should().BeEmpty();
        sut.Count.Should().Be(0);
        sut.Contains("a").Should().BeFalse();
        sut.Contains("b").Should().BeFalse();
        sut.Contains("c").Should().BeFalse();
        sut.Contains("d").Should().BeFalse();
    }

    /// <summary>
    /// COL-096: a change made during delivery reaches every subscriber in the order it happened
    /// (spec/21 §11.2).
    ///
    /// Given two Changed subscribers, the first of which adds key 2 when it receives [1]
    /// When key 1 is added
    /// Then each subscriber received [1] and then [1, 2]
    /// </summary>
    [Fact, Trait("Conformance", "COL-096")]
    public void COL_096_ChangeDuringDelivery_ReachesEverySubscriberInOrder()
    {
        using var sut = new SelectionSet<int>();
        var first = new List<string>();
        var second = new List<string>();
        using var firstSubscription = sut.Changed.Subscribe(keys =>
        {
            first.Add(Show(keys));
            if (keys.Count == 1 && keys[0] == 1) sut.Add(2);
        });
        using var secondSubscription = sut.Changed.Subscribe(keys => second.Add(Show(keys)));

        sut.Add(1);

        first.Should().Equal("[1]", "[1, 2]");
        second.Should().Equal("[1]", "[1, 2]");
    }

    /// <summary>
    /// COL-097: Dispose empties the set, completes Changed without emitting, and makes later calls
    /// inert (spec/21 §11.4).
    ///
    /// Given a SelectionSet holding key 1 with a Changed subscriber
    /// When Dispose() runs twice and key 2 is then added
    /// Then Changed completed once and emitted nothing after [1], Add returned false, and Items is
    /// empty and Count is 0
    /// </summary>
    [Fact, Trait("Conformance", "COL-097")]
    public void COL_097_DisposeEmptiesTheSetAndCompletesChanged()
    {
        var sut = new SelectionSet<int>();
        var emitted = new List<string>();
        var completions = 0;
        using var subscription = sut.Changed.Subscribe(keys => emitted.Add(Show(keys)), () => completions++);
        sut.Add(1);

        sut.Dispose();
        sut.Dispose();
        var added = sut.Add(2);

        completions.Should().Be(1);
        emitted.Should().Equal("[1]");
        added.Should().BeFalse();
        sut.Items.Should().BeEmpty();
        sut.Count.Should().Be(0);
    }
}
