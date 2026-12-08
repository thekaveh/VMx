using System.Collections.Specialized;
using FluentAssertions;
using VMx.Collections;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// COL-082 and COL-083: <c>ObservableList&lt;T&gt;</c> has one any-change stream,
/// the platform <see cref="ObservableList{T}.CollectionChanged"/> event, which
/// fires once per effective change between the granular event and
/// <c>Count</c> (spec/21-collections.md §3, ADR-0304). C# needs no new member.
/// </summary>
public class COL_082_to_083_ObservableListCollectionChanged_Tests
{
    private sealed class HandlerFailure() : Exception("handler failed");

    // Each case names one effective change and the notifications it must
    // produce, in order. A "|" separates the entries.
    public static TheoryData<string, string> EffectiveChangeCases() => new()
    {
        { "add", "ItemAdded|CollectionChanged:Add|Count" },
        { "insert", "ItemAdded|CollectionChanged:Add|Count" },
        { "remove", "ItemRemoved|CollectionChanged:Remove|Count" },
        { "removeAt", "ItemRemoved|CollectionChanged:Remove|Count" },
        { "replace", "ItemReplaced|CollectionChanged:Replace" },
        { "clear", "Reset|CollectionChanged:Reset|Count" },
        { "replaceAllGrows", "Reset|CollectionChanged:Reset|Count" },
        { "replaceAllShrinks", "Reset|CollectionChanged:Reset|Count" },
        { "replaceAllSameCount", "Reset|CollectionChanged:Reset" },
    };

    [Theory, Trait("Conformance", "COL-082")]
    [MemberData(nameof(EffectiveChangeCases))]
    public void COL_082_Each_Effective_Change_Emits_CollectionChanged_Once_Between_Granular_And_Count(
        string operation, string expected)
    {
        var list = Seed(operation);
        var log = Record(list);

        Action act = operation switch
        {
            "add" => () => list.Add(3),
            "insert" => () => list.Insert(0, 3),
            "remove" => () => list.Remove(1),
            "removeAt" => () => list.RemoveAt(0),
            "replace" => () => list.Replace(0, 9),
            "clear" => list.Clear,
            "replaceAllGrows" => () => list.ReplaceAll([3, 4, 5]),
            "replaceAllShrinks" => () => list.ReplaceAll([3]),
            _ => () => list.ReplaceAll([3, 4]),
        };

        act();

        log.Should().Equal(expected.Split('|'));
    }

    [Fact, Trait("Conformance", "COL-082")]
    public void COL_082_No_Op_Clear_And_Empty_ReplaceAll_Emit_Nothing()
    {
        var list = new ObservableList<int>();
        var log = Record(list);

        list.Clear();
        list.ReplaceAll([]);

        log.Should().BeEmpty();
        list.Count.Should().Be(0);
    }

    [Fact, Trait("Conformance", "COL-082")]
    public void COL_082_ReadOnly_Facade_Forwards_Each_CollectionChanged_Once_With_The_Source_Payload()
    {
        var source = new ObservableList<int>();
        var facade = new ReadOnlyObservableList<int>(source);
        var sourceEvents = new List<(object? Sender, NotifyCollectionChangedEventArgs Args)>();
        var facadeEvents = new List<(object? Sender, NotifyCollectionChangedEventArgs Args)>();
        source.CollectionChanged += (sender, args) => sourceEvents.Add((sender, args));
        facade.CollectionChanged += (sender, args) => facadeEvents.Add((sender, args));

        source.Add(1);
        source.Insert(0, 0);
        source.Replace(0, 9);
        source.RemoveAt(0);
        source.ReplaceAll([4, 5]);
        source.Clear();
        source.Clear();

        // Six effective changes; the second Clear is a no-op.
        sourceEvents.Should().HaveCount(6);
        facadeEvents.Should().HaveCount(6);
        for (var i = 0; i < sourceEvents.Count; i++)
        {
            sourceEvents[i].Sender.Should().BeSameAs(source);
            facadeEvents[i].Sender.Should().BeSameAs(facade);
            facadeEvents[i].Args.Should().BeSameAs(sourceEvents[i].Args);
        }
    }

    // ── COL-083 ──────────────────────────────────────────────────────────────

    [Fact, Trait("Conformance", "COL-083")]
    public void COL_083_Batch_Of_Three_Count_Changing_Mutations_Emits_CollectionChanged_Once_At_Exit()
    {
        var list = new ObservableList<int> { 1, 2 };
        var log = Record(list);

        using (list.BatchUpdate())
        {
            list.Add(3);
            list.Replace(0, 9);
            list.Add(4);
            log.Should().BeEmpty("a batch suppresses every notification until its outermost exit");
        }

        log.Should().Equal("Reset", "CollectionChanged:Reset", "Count");
    }

    [Fact, Trait("Conformance", "COL-083")]
    public void COL_083_Batch_Of_Three_Count_Preserving_Mutations_Emits_CollectionChanged_Once_Without_Count()
    {
        var list = new ObservableList<int> { 1, 2 };
        var log = Record(list);

        using (list.BatchUpdate())
        {
            list.Add(3);
            list.Replace(0, 9);
            list.RemoveAt(2);
        }

        list.Should().Equal(9, 2);
        log.Should().Equal("Reset", "CollectionChanged:Reset");
    }

    [Fact, Trait("Conformance", "COL-083")]
    public void COL_083_Nested_Batch_Emits_CollectionChanged_Only_At_The_Outermost_Exit()
    {
        var list = new ObservableList<int> { 1 };
        var log = Record(list);

        using (list.BatchUpdate())
        {
            using (list.BatchUpdate())
            {
                list.Add(2);
            }

            log.Should().BeEmpty("the inner exit does not end the batch");
            list.Add(3);
        }

        log.Should().Equal("Reset", "CollectionChanged:Reset", "Count");
    }

    [Fact, Trait("Conformance", "COL-083")]
    public void COL_083_Empty_Batch_Emits_No_CollectionChanged()
    {
        var list = new ObservableList<int> { 1 };
        var log = Record(list);

        using (list.BatchUpdate())
        {
        }

        log.Should().BeEmpty();
    }

    public static TheoryData<string, string> FailingSubscriberCases() => new()
    {
        { "add", "ItemAdded" },
        { "insert", "ItemAdded" },
        { "remove", "ItemRemoved" },
        { "replace", "ItemReplaced" },
        { "clear", "Reset" },
        { "replaceAll", "Reset" },
        { "batch", "Reset" },
    };

    [Theory, Trait("Conformance", "COL-083")]
    [MemberData(nameof(FailingSubscriberCases))]
    public void COL_083_Failing_CollectionChanged_Subscriber_Skips_No_Later_Step(string operation, string granularEvent)
    {
        var list = new ObservableList<int> { 1, 2 };
        var granular = 0;
        var collectionChangedLater = 0;
        var counts = 0;
        switch (granularEvent)
        {
            case "ItemAdded": list.ItemAdded += (_, _) => granular++; break;
            case "ItemRemoved": list.ItemRemoved += (_, _) => granular++; break;
            case "ItemReplaced": list.ItemReplaced += (_, _) => granular++; break;
            default: list.Reset += (_, _) => granular++; break;
        }
        list.PropertyChanged += (_, e) => { if (e.PropertyName == "Count") counts++; };
        NotifyCollectionChangedEventHandler failing = (_, _) => throw new HandlerFailure();
        list.CollectionChanged += failing;
        list.CollectionChanged += (_, _) => collectionChangedLater++;

        void AddInBatch()
        {
            using (list.BatchUpdate()) list.Add(3);
        }

        Action act = operation switch
        {
            "add" => () => list.Add(3),
            "insert" => () => list.Insert(0, 3),
            "remove" => () => list.Remove(1),
            "replace" => () => list.Replace(0, 9),
            "clear" => list.Clear,
            "replaceAll" => () => list.ReplaceAll([3]),
            _ => AddInBatch,
        };

        act.Should().Throw<HandlerFailure>();
        granular.Should().Be(1, "the granular event already ran before the failing stream");
        collectionChangedLater.Should().Be(1, "every CollectionChanged handler runs before the failure is rethrown");
        counts.Should().Be(operation == "replace" ? 0 : 1, "the Count notification still follows");

        // The failure belongs to that change only.
        list.CollectionChanged -= failing;
        list.Invoking(l => l.Add(7)).Should().NotThrow();
    }

    // Records each notification of the list in the order it fires. Count is
    // recorded only when its PropertyChanged fires.
    private static List<string> Record(ObservableList<int> list)
    {
        var log = new List<string>();
        list.ItemAdded += (_, _) => log.Add("ItemAdded");
        list.ItemRemoved += (_, _) => log.Add("ItemRemoved");
        list.ItemReplaced += (_, _) => log.Add("ItemReplaced");
        list.Reset += (_, _) => log.Add("Reset");
        list.CollectionChanged += (_, e) => log.Add($"CollectionChanged:{e.Action}");
        list.PropertyChanged += (_, e) => { if (e.PropertyName == "Count") log.Add("Count"); };
        return log;
    }

    // Builds the start state for each COL-082 case, before any subscriber.
    private static ObservableList<int> Seed(string operation) => operation switch
    {
        "add" or "insert" => new ObservableList<int> { 1 },
        _ => new ObservableList<int> { 1, 2 },
    };
}
