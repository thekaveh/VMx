using System.Collections.Specialized;
using System.ComponentModel;
using FluentAssertions;
using VMx.Collections;
using VMx.Reactive;
using VMx.Services;
using Xunit;
using static VMx.Tests.Reactive.ObjectNodes;

namespace VMx.Tests.Reactive;

/// <summary>
/// The native nodes of <see cref="ObservableList{T}"/>,
/// <see cref="ObservableDictionary{TKey1, TKey2, TValue}"/>,
/// <see cref="ServicedObservableCollection{T}"/> and
/// <see cref="KeyedServicedObservableCollection{TKey, TItem}"/> (R15.1, R15.2).
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeCollectionTests : NativeTrackingTests
{
    /// <summary>A subclass that adds a range as .NET code usually does: it changes <c>Items</c> itself, then raises once.</summary>
    private sealed class RangeCollection(IMessageHub? hub = null) : ServicedObservableCollection<string>(hub)
    {
        internal void AddRange(params string[] items)
        {
            foreach (var item in items) Items.Add(item);
            OnPropertyChanged(new PropertyChangedEventArgs(nameof(Count)));
            OnPropertyChanged(new PropertyChangedEventArgs("Item[]"));
            Reload();
        }

        /// <summary>Changes <c>Items</c>, and raises only the reset.</summary>
        internal void Reload(params string[] items)
        {
            foreach (var item in items) Items.Add(item);
            OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
        }
    }

    /// <summary>A subclass that keeps the last <c>max</c> items: it trims <c>Items</c> itself after an add, then raises a reset.</summary>
    private sealed class HistoryCollection(int max, IMessageHub hub) : ServicedObservableCollection<string>(hub)
    {
        protected override void OnCollectionChanged(NotifyCollectionChangedEventArgs e)
        {
            base.OnCollectionChanged(e);
            if (e.Action != NotifyCollectionChangedAction.Add || Count <= max) return;
            while (Count > max) Items.RemoveAt(0);
            OnPropertyChanged(new PropertyChangedEventArgs(nameof(Count)));
            OnPropertyChanged(new PropertyChangedEventArgs("Item[]"));
            base.OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
        }
    }

    /// <summary>A subclass that runs its own code before the base raises CollectionChanged. It reaches <c>Items</c>.</summary>
    private sealed class HookedCollection(Action<IList<string>> before) : ServicedObservableCollection<string>
    {
        protected override void OnCollectionChanged(NotifyCollectionChangedEventArgs e)
        {
            before(Items);
            base.OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
        }
    }

    /// <summary>A subclass that keeps the raises of several mutations back and then raises once.</summary>
    private sealed class QuietCollection(IMessageHub hub) : ServicedObservableCollection<string>(hub)
    {
        private bool _quiet;

        internal void AddQuietly(params string[] items)
        {
            _quiet = true;
            foreach (var item in items) Add(item);
            _quiet = false;
            OnPropertyChanged(new PropertyChangedEventArgs(nameof(Count)));
            OnPropertyChanged(new PropertyChangedEventArgs("Item[]"));
            OnCollectionChanged(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
        }

        protected override void OnPropertyChanged(PropertyChangedEventArgs e)
        {
            if (!_quiet) base.OnPropertyChanged(e);
        }

        protected override void OnCollectionChanged(NotifyCollectionChangedEventArgs e)
        {
            if (!_quiet) base.OnCollectionChanged(e);
        }
    }

    private static ObservableList<string> List(params string[] items)
    {
        var list = new ObservableList<string>();
        foreach (var item in items) list.Add(item);
        return list;
    }

    private static T Filled<T>(T collection, params string[] items) where T : ServicedObservableCollection<string>
    {
        foreach (var item in items) collection.Add(item);
        return collection;
    }

    private static KeyedServicedObservableCollection<char, string> Keyed(params string[] items)
        => Filled(new KeyedServicedObservableCollection<char, string>(item => item[0]), items);

    private static Action<Action> Observe(INotifyCollectionChanged collection)
        => callback => collection.CollectionChanged += (_, _) => callback();

    private static string Text(IEnumerable<string> items) => string.Join(",", items);

    // ── ObservableList ───────────────────────────────────────────────────────

    [Fact]
    public void Each_Mutation_Of_A_List_Is_Announced_Once()
    {
        // R15.1, R15.2.
        var list = List("a", "b");
        AssertFollowed(() => Text(list), Observe(list),
            (() => list.Add("c"), "a,b,c"),
            (() => list.Insert(0, "d"), "d,a,b,c"),
            (() => list.Remove("a"), "d,b,c"),
            (() => list.RemoveAt(0), "b,c"),
            (() => list.Replace(0, "x"), "x,c"),
            (() => list.ReplaceAll(["y", "z"]), "y,z"),
            (list.Clear, ""));
        AssertFollowed(() => list.Count, callback => list.ItemAdded += (_, _) => callback(), (() => list.Add("e"), 1));
        AssertFollowed(() => list[0], callback => list.ItemReplaced += (_, _) => callback(), (() => list.Replace(0, "f"), "f"));
        var view = new ReadOnlyObservableList<string>(list);
        AssertFollowed(() => $"{view.Count}{view[0]}{Text(view)}", callback => view.ItemReplaced += (_, _) => callback(),
            (() => list.Replace(0, "g"), "1gg"));
    }

    [Fact]
    public void Each_Mutation_Of_A_List_Holds_The_Drain_And_One_Without_A_Change_Commits_Nothing()
    {
        // R15.2.
        var list = List("a", "b");
        AssertHoldsTheDrain(Observe(list), () => list.Add("c"), () => list.RemoveAt(0), () => list.Replace(0, "x"),
            () => list.ReplaceAll(["y"]), list.Clear, () => InBatch(list, () => list.Add("d")));

        list.Clear();
        var count = new Watch<int>(new MessageHub(), () => list.Count);
        list.Clear();
        list.Remove("absent");
        list.ReplaceAll([]);
        InBatch(list, () => { });
        count.Evaluations.Should().Be(1);
    }

    [Fact]
    public void A_Batch_Keeps_Reads_Fresh_And_Settles_Once_After_Its_Reset()
    {
        // R15.2.
        var list = List("a", "b");
        var items = new Watch<string>(new MessageHub(), () => Text(list));
        var log = new List<string>();
        list.Reset += (_, _) => log.Add($"reset {items.Value}");
        items.PropertyChanged += (_, _) => log.Add("announced");

        InBatch(list, () =>
        {
            list.Add("c");
            items.Value.Should().Be("a,b,c");
            InBatch(list, () => list.RemoveAt(0));
            items.Value.Should().Be("b,c");
            log.Should().BeEmpty();
        });
        log.Should().Equal("reset b,c", "announced");
        items.Announced.Should().Equal("b,c");
    }

    [Fact]
    public void A_Write_Inside_A_Batch_Delivers_As_It_Happens_With_The_Commits_Before_It()
    {
        // R15.2: a write of user code is its own write.
        var hub = new MessageHub();
        var list = List("a");
        var other = new SourceVM(hub, "other");
        var count = new Watch<int>(hub, () => list.Count, "count");
        var log = hub.Log();

        InBatch(list, () =>
        {
            list.Add("b");
            other.N = 5;
            log.Should().Equal("other.N", "count.Value");
        });
        count.Announced.Should().Equal(2);
    }

    [Theory]
    [InlineData(false, "1 rows 2")]
    [InlineData(true, "2 rows 2")]
    public void A_View_That_A_Hub_Batch_Reaches_Inside_A_List_Batch_Keeps_What_It_Read(bool hubBatchOutside, string expected)
    {
        // R7.2, R9.4: the view reads the title only when the hub delivers its
        // announcement. A value that is back at its settled value when the
        // outermost batch closes is not announced again. With the hub batch
        // outside, the view reads after it.
        var hub = new MessageHub();
        var rows = List("a", "b");
        var filter = new SourceVM(hub, "filter");
        var title = new Watch<string>(hub, () => $"{rows.Count} rows {filter.N}", "title");
        var shown = "";
        hub.OnHub(title, nameof(title.Value), () => shown = title.Value);

        void First()
        {
            filter.N = 2;
            rows.RemoveAt(1);
        }

        if (hubBatchOutside)
        {
            hub.Batch(() => InBatch(rows, () =>
            {
                First();
                rows.Add("c");
            }));
        }
        else
        {
            InBatch(rows, () =>
            {
                hub.Batch(First);
                rows.Add("c");
            });
        }
        shown.Should().Be(expected);
        title.Value.Should().Be("2 rows 2");
    }

    [Fact]
    public void A_View_That_Reads_Inside_A_List_Batch_Must_Read_Again_When_The_Batch_Undoes_The_Change()
    {
        // R7.2.
        var list = List();
        var items = new Watch<string>(new MessageHub(), () => Text(list));
        var shown = "";

        InBatch(list, () =>
        {
            list.Add("a");
            shown = items.Value;
            list.Clear();
        });
        shown.Should().Be("a");
        items.Value.Should().Be("");
        items.Announced.Should().BeEmpty();
    }

    // ── ObservableDictionary ─────────────────────────────────────────────────

    private static ObservableDictionary<string, int, string> Dictionary()
    {
        var map = new ObservableDictionary<string, int, string>();
        map.Add("a", 1, "a1");
        return map;
    }

    private static Action<Action> ObserveEntries(ObservableDictionary<string, int, string> map)
        => callback => map.CollectionChanged += (_, _) => callback();

    [Fact]
    public void Each_Mutation_Of_A_Dictionary_Is_Announced_Once_By_Every_Reader()
    {
        // R15.1, R15.2.
        var map = Dictionary();
        AssertFollowed(() => map.Count, ObserveEntries(map), (() => map.Add("b", 2, "b2"), 2), (() => map["c", 3] = "c3", 3));
        AssertFollowed(() => Text(map.Select(entry => entry.Value)), ObserveEntries(map),
            (() => map["a", 1] = "x", "x,b2,c3"), (() => map.Remove("b", 2), "x,c3"));
        AssertFollowed(() => map.ContainsKey("a", 1), ObserveEntries(map), (() => map.Remove("a", 1), false));
        AssertFollowed(() => map.TryGetValue("c", 3, out _), ObserveEntries(map), (map.Clear, false));
        var other = Dictionary();
        AssertFollowed(() => other["a", 1], ObserveEntries(other), (() => other["a", 1] = "y", "y"));
    }

    [Fact]
    public void A_Computed_Over_A_Key_View_Evaluates_Again_After_A_New_Key()
    {
        // R15.1: a key view reads the node of its own list.
        var map = Dictionary();
        AssertFollowed(() => map.Keys1.Count, Observe(map.Keys1), (() => map.Add("b", 1, "b1"), 2));
        AssertFollowed(() => string.Join(",", map.Keys2), Observe(map.Keys2),
            (() => map.Add("a", 2, "a2"), "1,2"), (map.Clear, ""));
    }

    [Fact]
    public void A_Dictionary_Mutation_Is_One_Write_With_Its_Key_Views_After_Its_Own_Messages()
    {
        // R15.2: the entries commit before a key view notifies.
        var hub = new MessageHub();
        var map = new ObservableDictionary<string, int, string>(hub);
        Watch<string>? all = null;
        var log = new List<string>();
        map.Keys2.CollectionChanged += (_, _) => log.Add($"keys2 {map.Count}={all!.Value.Split('/')[0]}");
        map.Keys1.CollectionChanged += (_, _) => log.Add($"keys1 {all!.Value}");
        map.CollectionChanged += (_, _) => log.Add($"local {all!.Value}");
        all = new Watch<string>(hub, () => $"{map.Count}/{map.Keys1.Count}/{map.Keys2.Count}", "all");
        hub.Messages.Subscribe(message => log.Add(ReferenceEquals(message.SenderObject, map) ? $"hub {all.Value}" : "all"));

        map.Add("a", 1, "a1");
        log.Take().Should().Equal("keys2 1=1", "keys1 1/1/1", "local 1/1/1", "hub 1/1/1", "all");
        map.Remove("a", 1);
        log.Take().Should().Equal("keys2 0=0", "keys1 0/0/0", "local 0/0/0", "hub 0/0/0", "all");
        all.Announced.Should().Equal("1/1/1", "0/0/0");
        AssertHoldsTheDrain(ObserveEntries(map), () => map.Add("a", 1, "a1"), () => map["a", 1] = "x", () => map.Remove("a", 1));
        map.Add("a", 1, "a1");
        AssertHoldsTheDrain(ObserveEntries(map), map.Clear);
    }

    // ── ServicedObservableCollection ─────────────────────────────────────────

    [Fact]
    public void Each_Mutation_Of_A_Serviced_Collection_Is_Announced_Once()
    {
        // R15.1, R15.2.
        var items = Filled(new ServicedObservableCollection<string>(new MessageHub()), "a", "b");
        AssertFollowed(() => Text(items.Snapshot()), Observe(items),
            (() => items.Add("c"), "a,b,c"),
            (() => items.Insert(0, "d"), "d,a,b,c"),
            (() => items.Move(0, 3), "a,b,c,d"),
            (() => items.RemoveAt(0), "b,c,d"),
            (() => items.Remove("d"), "b,c"),
            (() => items[0] = "x", "x,c"),
            (() => items.Replace(1, "y"), "x,y"),
            (() => items.ReplaceAll(["z"]), "z"),
            (items.Clear, ""));
        AssertHoldsTheDrain(Observe(items), () => items.Add("a"), () => items.ReplaceAll(["b"]), items.Clear);
    }

    [Fact]
    public void Every_Collection_Interface_Of_A_Serviced_Collection_Is_Tracked()
    {
        // R15.1: a read through the concrete type is not (Count and the indexer are not virtual, #2168).
        var items = Filled(new ServicedObservableCollection<string>(), "a");
        var reads = new Dictionary<string, Func<object>>
        {
            ["IReadOnlyCollection.Count"] = () => ((IReadOnlyCollection<string>)items).Count,
            ["ICollection.Count"] = () => ((ICollection<string>)items).Count,
            ["ICollection.Contains"] = () => ((ICollection<string>)items).Contains("b"),
            ["ICollection.CopyTo"] = () =>
            {
                var copy = new string[items.Count];
                ((ICollection<string>)items).CopyTo(copy, 0);
                return copy.Length;
            },
            ["IReadOnlyList indexer"] = () => ((IReadOnlyList<string>)items)[0],
            ["IList indexer"] = () => ((IList<string>)items)[0],
            ["IList.IndexOf"] = () => ((IList<string>)items).IndexOf("b"),
            ["IEnumerable"] = () => ((IEnumerable<string>)items).First(),
            ["IEnumerable (not generic)"] = () =>
            {
                foreach (var item in (System.Collections.IEnumerable)items) return item!;
                return "";
            },
            ["LINQ"] = () => items.Any(item => item == "b"),
        };
        var hub = new MessageHub();
        var watches = reads.Select(read => (read.Key, Watch: new Watch<object>(hub, read.Value, read.Key))).ToArray();
        var concrete = new Watch<int>(hub, () => items.Count, "concrete");

        items.Insert(0, "b");
        foreach (var (name, watch) in watches)
        {
            watch.Announced.Should().HaveCount(1, name);
            watch.Evaluations.Should().Be(2, name);
        }
        concrete.Evaluations.Should().Be(1);
        ((IList<string>)items)[0] = "c";
        items[0].Should().Be("c");
    }

    [Fact]
    public void Every_Raise_Of_A_Mutation_Reads_A_Dependent_Fresh_And_The_Mutation_Commits_Once()
    {
        // R15.2: the computed returns a new list at each evaluation, so another commit would show.
        // With an observer that writes, the mutation is still announced once.
        var hub = new MessageHub();
        var items = Filled(new ServicedObservableCollection<string>(hub), "a");
        var snapshot = new Watch<IReadOnlyList<string>>(hub, items.Snapshot);
        var seen = new List<string>();
        ((INotifyPropertyChanged)items).PropertyChanged += (_, args) => seen.Add($"{args.PropertyName} {Text(snapshot.Value)}");
        items.CollectionChanged += (_, args) => seen.Add($"{args.Action} {Text(snapshot.Value)}");

        items.Add("b");
        seen.Take().Should().Equal("Count a,b", "Item[] a,b", "Add a,b");
        items[0] = "x";
        seen.Take().Should().Equal("Item[] x,b", "Replace x,b");
        items.ReplaceAll(["y"]);
        seen.Take().Should().Equal("Count y", "Item[] y", "Reset y");
        snapshot.Evaluations.Should().Be(4);
        snapshot.Announced.Should().HaveCount(3);

        var other = new SourceVM(hub, "other");
        ((INotifyPropertyChanged)items).PropertyChanged += (_, _) => other.N++;
        items.Add("z");
        snapshot.Announced.Should().HaveCount(4);
        snapshot.Evaluations.Should().Be(5);

        // A mutation that a handler makes commits its own change.
        var once = true;
        ((INotifyPropertyChanged)items).PropertyChanged += (_, _) =>
        {
            if (!once) return;
            once = false;
            items.Add("nested");
        };
        items.Add("outer");
        Text(snapshot.Value).Should().Be("y,z,outer,nested");
        Text(snapshot.Announced[^1]).Should().Be("y,z,outer,nested");
    }

    [Fact]
    public void Every_Raise_Of_A_Mutation_Of_A_Subclass_Reads_A_Dependent_Fresh()
    {
        // R15.2: a subclass that changes nothing itself, whose contents commit at their raises.
        var items = Filled(new RangeCollection(), "a");
        var text = new Watch<string>(new MessageHub(), () => Text(items.Snapshot()));
        var seen = new List<string>();
        ((INotifyPropertyChanged)items).PropertyChanged += (_, args) => seen.Add($"{args.PropertyName} {text.Value}");
        items.CollectionChanged += (_, args) => seen.Add($"{args.Action} {text.Value}");

        items.Add("b");
        seen.Take().Should().Equal("Count a,b", "Item[] a,b", "Add a,b");
        items[0] = "x";
        seen.Take().Should().Equal("Item[] x,b", "Replace x,b");
        text.Announced.Should().Equal("a,b", "x,b");
    }

    [Fact]
    public void A_Change_That_A_Subclass_Makes_Before_The_Base_Raise_Is_Committed_After_An_Observer_Read_The_Mutation()
    {
        // R15.2: the observer of Count reads the computed, and then the subclass sorts or trims the items.
        var sorted = Filled(new HookedCollection(items =>
        {
            var ordered = items.OrderBy(item => item, StringComparer.Ordinal).ToArray();
            for (var i = 0; i < ordered.Length; i++) items[i] = ordered[i];
        }), "b", "c");
        var trimmed = Filled(new HookedCollection(items =>
        {
            while (items.Count > 2) items.RemoveAt(0);
        }), "b", "c");
        foreach (var (items, expected) in new[] { (sorted, "a,b,c"), (trimmed, "c,a") })
        {
            var text = new Watch<string>(new MessageHub(), () => Text(items.Snapshot()));
            var seen = new List<string>();
            ((INotifyPropertyChanged)items).PropertyChanged += (_, args) => _ = text.Value;
            items.CollectionChanged += (_, _) => seen.Add(text.Value);

            items.Add("a");
            seen.Should().Equal(expected);
            text.Announced.Should().Equal(expected);
        }
    }

    [Fact]
    public void A_Reset_That_A_Subclass_Raises_In_A_Handler_Of_Count_Reads_A_Dependent_Fresh()
    {
        // R15.2: before the running mutation raises its own CollectionChanged.
        var items = new RangeCollection();
        var count = new Watch<int>(new MessageHub(), () => items.Snapshot().Count);
        var seen = new List<string>();
        var once = true;
        ((INotifyPropertyChanged)items).PropertyChanged += (_, _) =>
        {
            _ = count.Value;
            if (!once) return;
            once = false;
            items.Reload("b", "c");
        };
        items.CollectionChanged += (_, args) => seen.Add($"{args.Action} {count.Value}");

        items.Add("a");
        seen.Should().Equal("Reset 3", "Add 3");
        count.Announced.Should().Equal(3);
    }

    [Fact]
    public void The_Raises_Of_A_Subclass_Run_Untracked()
    {
        // R5.8.
        var hub = new MessageHub();
        var other = new SourceVM(hub);
        var items = new RangeCollection(hub);
        ((INotifyPropertyChanged)items).PropertyChanged += (_, _) => _ = other.N;
        items.CollectionChanged += (_, _) => _ = other.N;
        var effect = new StubEffect(new TestOwner("effects"), () => items.AddRange("a"));

        effect.Start();
        effect.Sources.Should().BeEmpty();
    }

    [Fact]
    public void A_Subclass_That_Changes_The_Items_Itself_Commits_At_Its_CollectionChanged()
    {
        // R15.1, R15.2: the local change emission publishes the contents. The Count and Item[] raises
        // that a subclass makes before it commit nothing, so that its change is one write.
        var hub = new MessageHub();
        var items = new RangeCollection(hub);
        Watch<int>? count = null;
        var seen = new List<string>();
        ((INotifyPropertyChanged)items).PropertyChanged += (_, args) => seen.Add($"{args.PropertyName} {count!.Value}");
        items.CollectionChanged += (_, args) => seen.Add($"{args.Action} {count!.Value}");
        count = new Watch<int>(hub, () => items.Snapshot().Count, "count");

        items.AddRange("a", "b");
        seen.Take().Should().Equal("Count 0", "Item[] 0", "Reset 2");
        items.Reload("c");
        seen.Should().Equal("Reset 3");
        count.Announced.Should().Equal(2, 3);
        AssertHoldsTheDrain(Observe(items), () => items.Reload("d"));
    }

    [Fact]
    public void A_Subclass_That_Keeps_Raises_Back_Publishes_Its_Mutations_Once()
    {
        // R15.2: a mutation whose raises are all kept back publishes nothing.
        var hub = new MessageHub();
        var items = new QuietCollection(hub);
        var log = new List<string>();
        items.CollectionChanged += (_, args) => log.Add($"local {args.Action}");
        hub.Messages.Subscribe(_ => log.Add("hub"));
        var count = new Watch<int>(new MessageHub(), () => items.Snapshot().Count);
        count.PropertyChanged += (_, _) => log.Add($"announced {count.Value}");

        items.AddQuietly("a", "b", "c");
        log.Should().Equal("local Reset", "hub", "announced 3");
        count.Evaluations.Should().Be(2);
    }

    [Fact]
    public void A_Raise_Of_A_Subclass_Inside_An_Evaluation_Commits_Nothing_And_Is_Reported()
    {
        // R16.7: as the helper of a view-model. The cap ends the test when the getter would run without end.
        using var reports = new StreamFedReports();
        var items = new RangeCollection();
        var runs = 0;
        var delivered = 0;
        items.CollectionChanged += (_, _) => delivered++;
        var reader = new Watch<int>(new MessageHub(), () =>
        {
            if (runs++ < 20) items.Reload();
            return ((IReadOnlyList<string>)items).Count;
        });
        (runs, delivered).Should().Be((1, 1));

        items.Add("a");
        reader.Announced.Should().Equal(1);
        (runs, delivered).Should().Be((2, 3));
        reports.Errors.Should().HaveCount(2).And.AllBeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void The_Raises_Of_A_Subclass_Inside_An_Evaluation_During_A_Mutation_Commit_Nothing()
    {
        // R16.7: a handler of the mutation writes, and that write evaluates the getter that raises.
        // The cap ends the test when the getter would run without end.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var items = new RangeCollection();
        var other = new SourceVM(hub, "other");
        var runs = 0;
        var reader = new Watch<int>(hub, () =>
        {
            var count = ((IReadOnlyList<string>)items).Count;
            if (runs++ < 50) items.AddRange();
            return count;
        });
        ((INotifyPropertyChanged)items).PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(items.Count) && !ReactiveGraph.InEvaluation) other.N++;
        };

        items.Add("a");
        reader.Value.Should().Be(1);
        runs.Should().BeLessThan(6);
        reports.Errors.Should().AllBeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void A_Change_That_A_Subclass_Makes_Itself_Settles_Once_After_Its_Own_Messages()
    {
        // R15.2: one write, although the subclass raises three times. The computed returns a new
        // list at each evaluation, so each settle would announce it, and its failing observer
        // keeps none of the messages of the collection back.
        var hub = new MessageHub();
        var items = new RangeCollection(hub);
        var log = new List<string>();
        items.CollectionChanged += (_, args) => log.Add($"local {args.Action}");
        hub.Messages.Subscribe(_ => log.Add("hub"));
        var snapshot = new Watch<IReadOnlyList<string>>(new MessageHub(), items.Snapshot);
        snapshot.PropertyChanged += (_, _) =>
        {
            log.Add("announced");
            throw new InvalidOperationException("observer failed");
        };

        NativeSupport.ThrownBy(() => items.AddRange("a", "b")).Should().BeOfType<InvalidOperationException>();
        log.Should().Equal("local Reset", "hub", "announced");
        snapshot.Evaluations.Should().Be(2);
    }

    [Fact]
    public void A_Change_That_A_Subclass_Makes_Itself_During_Another_Mutation_Is_Committed()
    {
        // R15.2: an observer read the computed after the first change, before the subclass trims the items.
        var hub = new MessageHub();
        var history = Filled(new HistoryCollection(2, hub), "a", "b");
        var text = new Watch<string>(new MessageHub(), () => Text(history.Snapshot()));
        var seen = new List<string>();
        history.CollectionChanged += (_, _) => seen.Add(text.Value);

        history.Add("c");
        seen.Should().Equal("a,b,c", "b,c");
        text.Announced.Should().Equal("b,c");

        // Also from a handler of the first mutation, and when the subclass raises only the reset.
        var items = new RangeCollection(hub);
        var count = new Watch<int>(new MessageHub(), () => items.Snapshot().Count);
        var once = true;
        items.CollectionChanged += (_, _) =>
        {
            _ = count.Value;
            if (!once) return;
            once = false;
            items.Reload("b", "c");
        };
        items.Add("a");
        count.Value.Should().Be(3);
        count.Announced.Should().Equal(3);
    }

    // ── KeyedServicedObservableCollection ────────────────────────────────────

    [Fact]
    public void Each_Mutation_Of_A_Keyed_Collection_Is_Announced_Once()
    {
        // R15.1, R15.2.
        var items = Keyed("a1", "b1");
        AssertFollowed(() => Text(items.Snapshot()), Observe(items),
            (() => items.Upsert("c1"), "a1,b1,c1"),
            (() => items.Upsert("a2"), "a2,b1,c1"),
            (() => items.RemoveKey('b'), "a2,c1"),
            (() => items.Move(0, 1), "c1,a2"),
            (() => items[0] = "c2", "c2,a2"),
            (() => items.RemoveAt(0), "a2"),
            (() => items.ReplaceAll(["x1"]), "x1"),
            (items.Clear, ""));
        AssertFollowed(() => items.ContainsKey('y'), Observe(items), (() => items.Add("y1"), true));

        // One commit, also when an observer reads the computed at an earlier raise.
        var snapshot = new Watch<IReadOnlyList<string>>(new MessageHub(), items.Snapshot);
        ((INotifyPropertyChanged)items).PropertyChanged += (_, _) => _ = snapshot.Value;
        items.Upsert("z1");
        items.RemoveKey('z');
        snapshot.Evaluations.Should().Be(3);
        snapshot.Announced.Should().HaveCount(2);
        AssertFollowed(() => items.TryGetValue('y', out var item) ? item : null, Observe(items), (() => items.Upsert("y2"), "y2"));
    }

    private static void InBatch(ObservableList<string> list, Action body)
    {
        using (list.BatchUpdate()) body();
    }
}
