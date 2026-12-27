using System.Reactive.Subjects;
using FluentAssertions;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Dialogs;
using VMx.Forms;
using VMx.Hierarchical;
using VMx.Properties;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// The mutations of the library classes that are no view-model are library
/// operations (R5.7, R5.8, R16.7): inside an evaluation frame each one throws
/// <see cref="ReactiveWriteException"/> before it changes anything, and
/// elsewhere it runs untracked, with the user code that it calls.
/// </summary>
[Collection("Reactive")]
public sealed class NativeNodeLibraryOperationTests : NativeTrackingTests
{
    /// <summary>One object, its whole state as text, and its mutations by name.</summary>
    private sealed record Subject(Func<string> State, (string Name, Action Run)[] Mutations);

    /// <summary>Counts the completions of a stream: a refused disposal completes nothing.</summary>
    private sealed class Completions<T> : IObserver<T>
    {
        internal int Count { get; private set; }

        internal Completions(IObservable<T> stream) => stream.Subscribe(this);

        public void OnCompleted() => Count++;

        public void OnError(Exception error)
        {
        }

        public void OnNext(T value)
        {
        }
    }

    private static readonly Dictionary<string, Func<Subject>> s_subjects = new()
    {
        [nameof(ExpandableState)] = () =>
        {
            var state = new ExpandableState(initiallyExpanded: true);
            var completions = new Completions<bool>(state.IsExpandedChanged);
            return new(() => $"{state.IsExpanded} {completions.Count}",
            [
                ("Expand", state.Expand), ("Collapse", state.Collapse), ("ToggleExpansion", state.ToggleExpansion),
                ("SetExpanded", () => state.SetExpanded(false)), ("Dispose", state.Dispose),
            ]);
        },
        ["TreeSelection"] = () =>
        {
            var hub = new MessageHub();
            var root = new Node(hub, "root");
            var child = new Node(hub, "child");
            root.AddChild(child);
            var selection = new TreeSelection<string, Node>(root);
            selection.Select(child);
            var completions = new Completions<Node?>(selection.CurrentChanged);
            return new(() => $"{selection.Current?.Name} {completions.Count}",
            [
                ("Select", () => selection.Select(root)), ("Clear", selection.Clear), ("Dispose", selection.Dispose),
            ]);
        },
        ["ModalVM"] = () =>
        {
            var modal = new ModalVM<string>("cancelled");
            return new(() => $"{modal.IsDismissed} {modal.Result}",
                [("Dismiss", () => modal.Dismiss("ok")), ("Dispose", modal.Dispose)]);
        },
        ["DiscriminatorVM"] = () =>
        {
            var tabs = new DiscriminatorVM<string>("a");
            tabs.ModalOpen("m");
            var completions = new Completions<string>(tabs.ActiveChanged);
            return new(() => $"{tabs.ActiveKey} {tabs.ModalDepth} {completions.Count}",
            [
                ("SetActiveKey", () => tabs.SetActiveKey("b")), ("ModalOpen", () => tabs.ModalOpen("n")),
                ("ModalClose", tabs.ModalClose), ("ClearModals", tabs.ClearModals), ("Dispose", tabs.Dispose),
            ]);
        },
        ["DerivedProperty"] = () =>
        {
            var written = new List<int>();
            var property = DerivedProperty.From(new Subject<int>(), n => n, _ => true, written.Add);
            var completions = new Completions<int>(property.ValueChanged);
            return new(() => $"{written.Count} {completions.Count}",
                [("SetValue", () => property.SetValue(1)), ("Dispose", property.Dispose)]);
        },
        ["SearchableState"] = () =>
        {
            var searches = 0;
            var search = new SearchableState<string>(() => ["a"], (_, _) => true, TimeSpan.Zero);
            search.Filtered.Subscribe(_ => searches++);
            var completions = new Completions<IReadOnlyList<string>>(search.Filtered);
            return new(() => $"{search.SearchTerm} {searches} {completions.Count}",
                [("SearchTerm", () => search.SearchTerm = "x"), ("Search", search.Search), ("Dispose", search.Dispose)]);
        },
        ["PagedComposition"] = () =>
        {
            var pages = new PagedComposition<string>(["a", "b", "c", "d", "e"], 2);
            pages.MoveToNextPage();
            var notified = 0;
            pages.PropertyChanged += (_, _) => notified++;
            // The command of a disposed pager is inert.
            return new(() => $"{pages.PageSize} {pages.CurrentPageIndex} {notified} {pages.MoveToNextPageCommand.CanExecute(null)}",
            [
                ("PageSize", () => pages.PageSize = 3), ("CurrentPageIndex", () => pages.CurrentPageIndex = 0),
                ("MoveToFirstPage", pages.MoveToFirstPage), ("MoveToPreviousPage", pages.MoveToPreviousPage),
                ("MoveToNextPage", pages.MoveToNextPage), ("MoveToLastPage", pages.MoveToLastPage),
                ("Refresh", pages.Refresh), ("Dispose", pages.Dispose),
            ]);
        },
        ["TokenPagedComposition"] = () =>
        {
            var pages = new TokenPagedComposition<string, string>(_ => Task.FromResult(new TokenPage<string, string>([], null)));
            return new(() => $"{pages.LoadMoreCommand.CanExecute(null)} {pages.Items.Count} {pages.CurrentToken} {pages.HasMore}",
            [
                ("Restore", () => pages.Restore(["z"], "9")), ("Reset", pages.Reset), ("Dispose", pages.Dispose),
            ]);
        },
        ["ServicedObservableCollection"] = () =>
        {
            var items = new ServicedObservableCollection<string> { "a", "b" };
            return new(() => string.Join(",", items),
            [
                ("Add", () => items.Add("c")), ("Insert", () => items.Insert(0, "c")), ("Remove", () => items.Remove("a")),
                ("RemoveAt", () => items.RemoveAt(0)), ("indexer", () => items[0] = "x"), ("Replace", () => items.Replace(0, "x")),
                ("ReplaceAll", () => items.ReplaceAll(["x"])), ("Move", () => items.Move(0, 1)), ("Clear", items.Clear),
            ]);
        },
        ["ServicedObservableCollection (empty)"] = () =>
        {
            var items = new ServicedObservableCollection<string>();
            return new(() => string.Join(",", items), [("Clear", items.Clear), ("ReplaceAll", () => items.ReplaceAll([]))]);
        },
        ["KeyedServicedObservableCollection"] = () =>
        {
            var projected = 0;
            var items = new KeyedServicedObservableCollection<char, string>(item =>
            {
                projected++;
                return item[0];
            }) { "a1", "b1" };
            return new(() => $"{string.Join(",", items)} {items.ContainsKey('a')} {items.ContainsKey('b')} {projected}",
            [
                ("Add", () => items.Add("c1")), ("Remove", () => items.Remove("a1")), ("RemoveAt", () => items.RemoveAt(0)),
                ("RemoveKey", () => items.RemoveKey('a')), ("RemoveKey without a match", () => items.RemoveKey('z')),
                ("indexer", () => items[0] = "x1"), ("ReplaceAll", () => items.ReplaceAll(["x1"])),
                ("Move", () => items.Move(0, 1)), ("Clear", items.Clear), ("Upsert", () => items.Upsert("a2")),
            ]);
        },
        ["ObservableList"] = () =>
        {
            var list = new ObservableList<string>();
            list.Add("a");
            list.Add("b");
            return new(() => string.Join(",", list),
            [
                ("Add", () => list.Add("c")), ("Insert", () => list.Insert(0, "c")), ("Remove", () => list.Remove("a")),
                ("Remove without a match", () => list.Remove("z")), ("RemoveAt", () => list.RemoveAt(0)),
                ("Replace", () => list.Replace(0, "x")), ("ReplaceAll", () => list.ReplaceAll(["x"])), ("Clear", list.Clear),
                ("BatchUpdate", () => list.BatchUpdate()),
            ]);
        },
        ["ObservableDictionary"] = () =>
        {
            var map = new ObservableDictionary<string, int, string>();
            map.Add("a", 1, "a1");
            return new(() => $"{string.Join(",", map)} {string.Join(",", map.Keys1)} {string.Join(",", map.Keys2)}",
            [
                ("Add", () => map.Add("b", 2, "b2")), ("indexer", () => map["a", 1] = "x"),
                ("Remove", () => map.Remove("a", 1)), ("Remove without a match", () => map.Remove("z", 1)), ("Clear", map.Clear),
            ]);
        },
        ["SelectionSet"] = () =>
        {
            var set = new SelectionSet<string>();
            set.AddRange(["a", "b"]);
            var completions = new Completions<IReadOnlyList<string>>(set.Changed);
            return new(() => $"{string.Join(",", set.Items)} {completions.Count}",
            [
                ("Add", () => set.Add("c")), ("Remove", () => set.Remove("a")), ("Toggle", () => set.Toggle("a")),
                ("AddRange", () => set.AddRange(["c"])), ("Replace", () => set.Replace(["c"])),
                ("Retain", () => set.Retain(_ => false)), ("Clear", set.Clear), ("Dispose", set.Dispose),
            ]);
        },
        ["ChoiceState"] = () =>
        {
            var choice = new ChoiceState<string>(["a", "b"]);
            var completions = new Completions<string>(choice.CurrentChanged);
            return new(() => $"{choice.Current} {completions.Count}", [("Select", () => choice.Select("b")), ("Dispose", choice.Dispose)]);
        },
        ["ChangeSet"] = () =>
        {
            var changes = new ChangeSet<string>();
            changes.MarkAdded("a");
            var completions = new Completions<System.Reactive.Unit>(changes.Pending);
            return new(() => $"{changes.Count} {completions.Count}",
            [
                ("MarkAdded", () => changes.MarkAdded("b")), ("MarkChanged", () => changes.MarkChanged("b")),
                ("MarkRemoved", () => changes.MarkRemoved("a")), ("Take", () => changes.Take()), ("Dispose", changes.Dispose),
            ]);
        },
        ["FormVM"] = () =>
        {
            var persisted = 0;
            var form = new FormVM<string>("a", _ =>
            {
                persisted++;
                return Task.CompletedTask;
            }, snapshotter: model => model);
            var completions = new Completions<string>(form.OnApproved);
            return new(() => $"{form.Model} {form.IsApproving} {persisted} {completions.Count}",
            [
                ("SetModel", () => form.SetModel("b")), ("Reset", () => form.Reset("b")),
                ("ApproveAsync", () => form.ApproveAsync()), ("TryApproveAsync", () => form.TryApproveAsync()),
                ("DenyCommand", () => form.DenyCommand.Execute(null)), ("ApproveCommand", () => form.ApproveCommand.Execute(null)),
                ("Dispose", form.Dispose),
            ]);
        },
    };

    public static TheoryData<string> Subjects() => new(s_subjects.Keys);

    [Theory]
    [MemberData(nameof(Subjects))]
    public void Each_Mutation_Inside_A_Computed_Throws_And_Changes_Nothing(string name)
    {
        // R5.7, R16.7.
        var count = s_subjects[name]().Mutations.Length;
        for (var index = 0; index < count; index++)
        {
            var subject = s_subjects[name]();
            var before = subject.State();
            var (mutation, run) = subject.Mutations[index];
            var reader = new Watch<bool>(new MessageHub(), () =>
            {
                run();
                return true;
            });

            ThrownBy(() => _ = reader.Value).Should().BeOfType<ReactiveWriteException>($"{name}: {mutation}");
            subject.State().Should().Be(before, $"{name}: {mutation}");
        }
    }

    [Theory]
    [MemberData(nameof(Subjects))]
    public void With_The_Switch_Off_No_Mutation_Inside_A_Computed_Is_Refused(string name)
    {
        // Proposal §7.3.
        ReactiveGraph.NativeTracking = false;
        var count = s_subjects[name]().Mutations.Length;
        for (var index = 0; index < count; index++)
        {
            var (mutation, run) = s_subjects[name]().Mutations[index];
            var reader = new Watch<bool>(new MessageHub(), () =>
            {
                run();
                return true;
            });
            ThrownBy(() => _ = reader.Value).Should().BeNull($"{name}: {mutation}");
        }
    }

    [Fact]
    public void The_Reads_Of_A_Mutation_And_Of_The_User_Code_That_It_Calls_Are_No_Dependency_Of_An_Effect()
    {
        // R5.7, R5.8.
        var hub = new MessageHub();
        var other = new SourceVM(hub, "other");
        var source = new ObservableList<string>();
        source.Add("a");
        var selection = new SelectionSet<string>();
        var choice = new ChoiceState<string>(["a", "b"], enabled: _ => other.N >= 0);
        var list = new ObservableList<string>();
        var serviced = new ServicedObservableCollection<string>(hub);
        var keyed = new KeyedServicedObservableCollection<int, string>(item => other.N * item.Length);
        var pages = new PagedComposition<string>(source, 1);
        var tabs = new DiscriminatorVM<string>("a");
        var property = DerivedProperty.From(new Subject<int>(), n => n, _ => other.N > 0, _ => _ = other.N);
        var form = new FormVM<int>(0, _ => Task.FromResult(other.N), hub, snapshotter: model => model + 0 * other.N,
            validators: new Dictionary<string, Func<int, string?>> { ["n"] = _ => other.N < 0 ? "negative" : null });
        serviced.CollectionChanged += (_, _) => _ = other.N;
        hub.Messages.Subscribe(message => _ = other.N);
        var mutations = new Dictionary<string, Action>
        {
            ["selection.AddRange"] = () => selection.AddRange(source),
            ["selection.Toggle"] = () => selection.Toggle("a"),
            ["selection.Replace"] = () => selection.Replace(source),
            ["selection.Retain"] = () => selection.Retain(_ => other.N < 0),
            ["choice.Select"] = () => choice.Select("b"),
            ["list.ReplaceAll"] = () => list.ReplaceAll(source),
            ["serviced.ReplaceAll"] = () => serviced.ReplaceAll(source),
            ["serviced.Add"] = () => serviced.Add("b"),
            ["keyed.Add"] = () => keyed.Add("a"),
            ["keyed.Upsert"] = () => keyed.Upsert("bb"),
            ["keyed indexer"] = () => keyed[0] = "ccc",
            ["keyed.ReplaceAll"] = () => keyed.ReplaceAll(source),
            ["pages.PageSize"] = () => pages.PageSize = 2,
            ["pages.CurrentPageIndex"] = () => pages.CurrentPageIndex = 3,
            ["pages.MoveToNextPage"] = pages.MoveToNextPage,
            ["pages.MoveToLastPage"] = pages.MoveToLastPage,
            ["pages.Refresh"] = pages.Refresh,
            ["tabs.SetActiveKey"] = () => tabs.SetActiveKey("b"),
            ["property.SetValue"] = () => property.SetValue(1),
            ["form.SetModel"] = () => form.SetModel(1),
            ["form.DenyCommand"] = () => form.DenyCommand.Execute(null),
            ["form.Reset"] = () => form.Reset(2),
            ["form.ApproveAsync"] = () => form.ApproveAsync(),
            ["form.ApproveCommand"] = () => form.ApproveCommand.Execute(null),
        };

        foreach (var (name, mutate) in mutations)
        {
            var effect = new StubEffect(new TestOwner("effects"), mutate);
            effect.Start();
            effect.Sources.Should().BeEmpty(name);
        }
    }
}
