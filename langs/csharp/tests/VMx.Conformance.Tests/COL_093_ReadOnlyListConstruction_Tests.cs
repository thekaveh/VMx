using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// COL-093: a consumer constructs a <see cref="ReadOnlyObservableList{T}"/>
/// over a list it owns, through the public source-taking constructor. The
/// facade reads through to the list and stays attached to it
/// (spec/21-collections.md §3.7, ADR-0313, #1861).
/// </summary>
public class COL_093_ReadOnlyListConstruction_Tests
{
    [Fact, Trait("Conformance", "COL-093")]
    public void COL_093_ConsumerWrapsItsOwnList()
    {
        var list = new ObservableList<string>();
        list.Add("a");
        var view = new ReadOnlyObservableList<string>(list);
        var added = new List<(string Item, int Index)>();
        view.ItemAdded += (_, e) => added.Add((e.Item, e.Index));

        list.Add("b");

        added.Should().Equal(("b", 1));
        view.Count.Should().Be(2);
        view.Should().Equal("a", "b");
    }
}
