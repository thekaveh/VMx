using FluentAssertions;
using VMx.Aggregates;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// The native nodes of the view-model classes (R15.1) and state first
/// (R15.2), with native tracking on: one test per row of the native-node
/// table, the prototype cases OR1 to OR4 (attack-r2-ordering) and fix-r1
/// "R15.1 container membership", and the commits that the reviews of the
/// other flavors checked (deferred commits inside evaluation frames, open
/// batches and the explicit republish).
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveNativeNodeTests : NativeTrackingTests
{
    /// <summary>A mutable model, so that an explicit republish announces an in-place change.</summary>
    private sealed class Box(string title)
    {
        public string Title { get; set; } = title;
    }

    /// <summary>Loads that wait until the test resolves the latest one, inline on the test thread.</summary>
    private sealed class Loads
    {
        private readonly Stack<TaskCompletionSource<string>> _pending = new();

        internal int Calls { get; private set; }

        internal Task<string> Load(CancellationToken cancellationToken)
        {
            Calls++;
            var load = new TaskCompletionSource<string>();
            _pending.Push(load);
            return load.Task;
        }

        /// <summary>
        /// Resolves the latest load. Without a synchronization context the
        /// load's continuation runs inline, so its publication happens here.
        /// </summary>
        internal void Resolve(string value) => Complete(load => load.SetResult(value));

        /// <summary>Fails the latest load, inline as <see cref="Resolve"/> does.</summary>
        internal void Fail(Exception error) => Complete(load => load.SetException(error));

        private void Complete(Action<TaskCompletionSource<string>> complete)
        {
            var context = SynchronizationContext.Current;
            SynchronizationContext.SetSynchronizationContext(null);
            try
            {
                complete(_pending.Pop());
            }
            finally
            {
                SynchronizationContext.SetSynchronizationContext(context);
            }
        }
    }

    private static AsyncResourceVM<string> Resource(IMessageHub hub, Loads loads)
        => new("query", loads.Load, hub, new TestDispatcher());

    // ── One test per row of the table (R15.1) ───────────────────────────────

    [Fact]
    public void Row_Status_And_IsConstructed_Are_Announced_Once_Per_Transition()
    {
        // R15.1, R15.2: a status transition is one write.
        var hub = new MessageHub();
        var vm = Row(hub, "vm");
        var status = new Watch<ConstructionStatus>(hub, () => vm.Status, "status");
        var constructed = new Watch<bool>(hub, () => vm.IsConstructed, "constructed");

        vm.Construct();
        status.Announced.Should().Equal(ConstructionStatus.Constructing, ConstructionStatus.Constructed);
        constructed.Announced.Should().Equal(true);
        vm.Destruct();
        vm.Dispose();
        status.Announced.Should().Equal(
            ConstructionStatus.Constructing, ConstructionStatus.Constructed,
            ConstructionStatus.Destructing, ConstructionStatus.Destructed, ConstructionStatus.Disposed);
        constructed.Announced.Should().Equal(true, false);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Transition_Commits_IsConstructed_Only_When_It_Changes()
    {
        // R15.2: Constructing leaves IsConstructed false; only Constructed changes it.
        var hub = new MessageHub();
        var vm = Row(hub, "vm");
        var constructed = new Watch<bool>(hub, () => vm.IsConstructed);
        var evaluations = constructed.Evaluations;

        vm.Construct();
        constructed.Evaluations.Should().Be(evaluations + 1);
    }

    [Fact]
    public void Row_IsCurrent_Is_Announced_Once_When_The_Selection_Moves()
    {
        // R15.1: IsCurrent; its publication point is the helper.
        var hub = new MessageHub();
        var list = ConstructedList(hub, "a", "b");
        var (a, b) = (list[0], list[1]);
        var flags = new Watch<string>(hub, () => $"{a.IsCurrent}/{b.IsCurrent}");
        var loose = Row(hub, "loose");
        var flag = new Watch<bool>(hub, () => loose.IsCurrent, "flag");

        list.SelectComponent(a);
        list.SelectComponent(b);
        b.Deselect();
        loose.IsCurrent = true;
        flags.Announced.Should().Equal("True/False", "False/True", "False/False");
        flag.Announced.Should().Equal(true);
    }

    [Fact]
    public void Row_Model_And_ModeledHint_Are_Announced_Once_Per_Assignment()
    {
        // R15.1: Model and ModeledHint of ComponentVM<M>.
        var hub = new MessageHub();
        var doc = ComponentVM<string>.Builder().Name("doc").Services(hub, new TestDispatcher())
            .Model("a").ModeledHinter(model => model.ToUpperInvariant()).Build();
        var model = new Watch<string>(hub, () => doc.Model, "model");
        var hint = new Watch<string>(hub, () => doc.ModeledHint, "hint");

        doc.Model = "b";
        doc.Model = "c";
        model.Announced.Should().Equal("b", "c");
        hint.Announced.Should().Equal("B", "C");
    }

    [Fact]
    public void An_Explicit_Republish_Commits_Model_And_ModeledHint_On_Both_Modeled_Classes()
    {
        // R15.1, R15.2: the explicit republish is a publication point of both nodes.
        var hub = new MessageHub();
        var doc = ComponentVM<Box>.Builder().Name("doc").Services(hub, new TestDispatcher())
            .Model(new Box("a")).Build();
        var fixedDoc = ReadonlyComponentVM<Box>.Builder().Name("fixed").Services(hub, new TestDispatcher())
            .Model(new Box("x")).Build();
        var title = new Watch<string>(hub, () => doc.Model.Title, "title");
        var fixedTitle = new Watch<string>(hub, () => fixedDoc.Model.Title, "fixedTitle");
        var hint = new Watch<string>(hub, () => doc.ModeledHint, "hint");
        var fixedHint = new Watch<string>(hub, () => fixedDoc.ModeledHint, "fixedHint");
        var (hintEvaluations, fixedHintEvaluations) = (hint.Evaluations, fixedHint.Evaluations);

        doc.Model.Title = "changed in place";
        doc.RepublishModel();
        fixedDoc.Model.Title = "y";
        fixedDoc.RepublishModel();
        title.Announced.Should().Equal("changed in place");
        fixedTitle.Announced.Should().Equal("y");
        // The hints are committed too: evaluated again, unchanged, not announced.
        hint.Evaluations.Should().Be(hintEvaluations + 1);
        fixedHint.Evaluations.Should().Be(fixedHintEvaluations + 1);
        hint.Announced.Should().BeEmpty();
    }

    [Fact]
    public void Row_Current_Is_Announced_Once_Per_Selection()
    {
        // R15.1: Current of a composite, read directly and through the parent interface.
        var hub = new MessageHub();
        var list = ConstructedList(hub, "a", "b");
        var current = new Watch<string?>(hub, () => list.Current?.Name, "current");
        var selectable = new Watch<bool>(hub, () => list[1].CanSelect(), "selectable");

        list.SelectComponent(list[0]);
        list.Current = list[1];
        list.DeselectComponent(list[1]);
        current.Announced.Should().Equal("a", "b", null);
        selectable.Announced.Should().Equal(false, true);
    }

    [Fact]
    public void Row_Membership_Count_Enumeration_The_Indexer_And_Snapshot_Are_One_Node()
    {
        // R15.1: the membership of a composite and a group.
        var hub = new MessageHub();
        var list = List(hub);
        var group = Group(hub);
        var count = new Watch<int>(hub, () => list.Count, "count");
        var names = new Watch<string>(hub, () => string.Join(",", list.Select(child => child.Name)), "names");
        var first = new Watch<string?>(hub, () => group.Count > 0 ? group[0].Name : null, "first");
        var snapshot = new Watch<int>(hub, () => group.Snapshot().Count, "snapshot");

        list.Add(Row(hub, "a"));
        list.Insert(0, Row(hub, "b"));
        list.Move(0, 1);
        group.Add(Row(hub, "c"));
        group.Clear();
        count.Announced.Should().Equal(1, 2);
        names.Announced.Should().Equal("a", "b,a", "a,b");
        first.Announced.Should().Equal("c", null);
        snapshot.Announced.Should().Equal(1, 0);
    }

    [Fact]
    public void Fix_R1_A_Computed_Over_The_Count_Of_A_Container_Follows_Its_Collection_Changes()
    {
        // R15.1 (fix-r1 "R15.1 container membership"): Count, read directly.
        var hub = new MessageHub();
        var list = List(hub);
        var rows = new Watch<string>(hub, () => $"{list.Count} rows", "summary");
        var names = hub.Log();

        list.Add(Row(hub, "row"));
        names.Should().Equal("list:Add", "summary.Value");
        rows.Value.Should().Be("1 rows");
    }

    [Fact]
    public void Row_The_Tree_Getters_Follow_Each_Structural_Change()
    {
        // R15.1: Children, enumeration, HierarchicalParent, Depth, IsRoot, IsLeaf, IsFirst, IsLast and Path.
        var hub = new MessageHub();
        var root = new Node(hub, "root");
        var other = new Node(hub, "other");
        var a = new Node(hub, "a");
        var b = new Node(hub, "b");
        root.AddChild(a);
        static string Names(IEnumerable<Node> nodes) => string.Join("/", nodes.Select(node => node.Model));
        var children = new Watch<string>(hub, () => Names(root.Children), "children");
        var iteration = new Watch<int>(hub, () => root.Count(), "iteration");
        var parent = new Watch<string>(hub, () => b.HierarchicalParent?.Model ?? "-", "parent");
        var depth = new Watch<int>(hub, () => b.Depth, "depth");
        var isRoot = new Watch<bool>(hub, () => b.IsRoot, "isRoot");
        var isLeaf = new Watch<bool>(hub, () => root.IsLeaf, "isLeaf");
        var isFirst = new Watch<bool>(hub, () => b.IsFirst, "isFirst");
        var isLast = new Watch<bool>(hub, () => b.IsLast, "isLast");
        var aIsLast = new Watch<bool>(hub, () => a.IsLast, "aIsLast");
        var path = new Watch<string>(hub, () => Names(b.Path), "path");

        root.AddChild(b);
        root.RemoveChild(a);
        other.ReparentChild(b);
        root.AddChild(other);
        // The factory returns no children, so other is a root again.
        root.InvalidateChildren();
        children.Announced.Should().Equal("a/b", "b", "", "other", "");
        iteration.Announced.Should().Equal(2, 1, 0, 1, 0);
        parent.Announced.Should().Equal("root", "other");
        depth.Announced.Should().Equal(1, 2, 1);
        isRoot.Announced.Should().Equal(false);
        isLeaf.Announced.Should().Equal(true, false, true);
        isFirst.Announced.Should().Equal(true);
        isLast.Announced.Should().Equal(true);
        aIsLast.Announced.Should().Equal(false);
        path.Announced.Should().Equal("root/b", "other/b", "root/other/b", "other/b");
    }

    [Fact]
    public void Row_Each_Aggregate_Slot_Of_Each_Arity_Is_Announced_Once_Per_Replacement()
    {
        // R15.1: Component1 to Component6, published by the helper of each slot.
        var hub = new MessageHub();
        var generation = 0;
        Func<ComponentVM> Slot(int arity, int slot) => () => Row(hub, $"{arity}.{slot}.{generation}");
        var dispatcher = new TestDispatcher();
        var agg1 = AggregateVM1<ComponentVM>.Builder().Name("agg1").Services(hub, dispatcher)
            .Component1(Slot(1, 1)).Build();
        var agg2 = AggregateVM2<ComponentVM, ComponentVM>.Builder().Name("agg2").Services(hub, dispatcher)
            .Component1(Slot(2, 1)).Component2(Slot(2, 2)).Build();
        var agg3 = AggregateVM3<ComponentVM, ComponentVM, ComponentVM>.Builder().Name("agg3").Services(hub, dispatcher)
            .Component1(Slot(3, 1)).Component2(Slot(3, 2)).Component3(Slot(3, 3)).Build();
        var agg4 = AggregateVM4<ComponentVM, ComponentVM, ComponentVM, ComponentVM>.Builder().Name("agg4")
            .Services(hub, dispatcher).Component1(Slot(4, 1)).Component2(Slot(4, 2)).Component3(Slot(4, 3))
            .Component4(Slot(4, 4)).Build();
        var agg5 = AggregateVM5<ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM>.Builder().Name("agg5")
            .Services(hub, dispatcher).Component1(Slot(5, 1)).Component2(Slot(5, 2)).Component3(Slot(5, 3))
            .Component4(Slot(5, 4)).Component5(Slot(5, 5)).Build();
        var agg6 = AggregateVM6<ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM>.Builder()
            .Name("agg6").Services(hub, dispatcher).Component1(Slot(6, 1)).Component2(Slot(6, 2))
            .Component3(Slot(6, 3)).Component4(Slot(6, 4)).Component5(Slot(6, 5)).Component6(Slot(6, 6)).Build();
        Func<ComponentVM?>[] slots =
        [
            () => agg1.Component1,
            () => agg2.Component1, () => agg2.Component2,
            () => agg3.Component1, () => agg3.Component2, () => agg3.Component3,
            () => agg4.Component1, () => agg4.Component2, () => agg4.Component3, () => agg4.Component4,
            () => agg5.Component1, () => agg5.Component2, () => agg5.Component3, () => agg5.Component4,
            () => agg5.Component5,
            () => agg6.Component1, () => agg6.Component2, () => agg6.Component3, () => agg6.Component4,
            () => agg6.Component5, () => agg6.Component6,
        ];
        var watches = slots.Select((slot, index) => new Watch<string>(hub, () => slot()?.Name ?? "-", $"slot{index}"))
            .ToArray();
        IComponentVM[] aggregates = [agg1, agg2, agg3, agg4, agg5, agg6];

        foreach (var aggregate in aggregates) aggregate.Construct();
        generation = 1;
        foreach (var aggregate in aggregates) aggregate.Reconstruct();
        watches.Select(watch => watch.Announced.Count).Should().AllBeEquivalentTo(2);
        watches[^1].Announced.Should().Equal("6.6.0", "6.6.1");
    }

    [Fact]
    public void Row_The_State_Of_A_Resource_Is_Announced_Once_Per_Intent_And_Per_Completion()
    {
        // R15.1: State of AsyncResourceVM<T>, published by NotifyStateChanged.
        var hub = new MessageHub();
        var loads = new Loads();
        var query = Resource(hub, loads);
        var status = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);

        var load = query.LoadAsync();
        loads.Resolve("data");
        load.IsCompletedSuccessfully.Should().BeTrue();
        query.Reset();
        status.Announced.Should().Equal(AsyncResourceStatus.Loading, AsyncResourceStatus.Ready, AsyncResourceStatus.Idle);

        status.Announced.Clear();
        _ = query.EnsureLoadedAsync();
        query.Cancel();
        var refresh = query.RefreshAsync();
        loads.Resolve("again");
        refresh.IsCompletedSuccessfully.Should().BeTrue();
        status.Announced.Should().Equal(
            AsyncResourceStatus.Loading, AsyncResourceStatus.Idle, AsyncResourceStatus.Loading, AsyncResourceStatus.Ready);
    }

    // ── State first (R15.2) ─────────────────────────────────────────────────

    /// <summary>A view-model whose registered computed derives from a resource's state.</summary>
    private sealed class Item : RegisteringVM
    {
        private readonly Computed<string> _statusText;

        internal Item(IMessageHub hub, AsyncResourceVM<string> query) : base("item", hub)
            => _statusText = Computed(nameof(StatusText), () => query.State.Status.ToString());

        public string StatusText => _statusText.Value;
    }

    [Fact]
    public void OR1_A_Hub_Observer_Of_The_Resource_State_Message_Reads_The_Computed_Over_It_Fresh()
    {
        // R15.2 (attack-r2-ordering OR1).
        var hub = new MessageHub();
        var loads = new Loads();
        var query = Resource(hub, loads);
        query.Construct();
        var item = new Item(hub, query);
        ReactiveGraph.Activate(item);
        var seen = new List<string>();
        hub.OnHub(query, nameof(query.State), () => seen.Add($"{query.State.Status}/{item.StatusText}"));

        _ = query.LoadAsync();
        loads.Resolve("data");
        seen.Should().Equal("Loading/Loading", "Ready/Ready");
    }

    [Fact]
    public void OR2_A_Hub_Observer_Of_A_Status_Message_Reads_A_Computed_Over_IsConstructed_Fresh()
    {
        // R15.2 (attack-r2-ordering OR2).
        var hub = new MessageHub();
        var lamp = Row(hub, "lamp");
        var label = new Watch<string>(hub, () => lamp.IsConstructed ? "on" : "off", "label");
        var seen = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage status && ReferenceEquals(status.SenderObject, lamp))
                seen.Add($"{status.Status}: {lamp.IsConstructed} {label.Value}");
        });

        lamp.Construct();
        lamp.Destruct();
        seen.Should().Equal(
            "Constructing: False off", "Constructed: True on", "Destructing: False off", "Destructed: False off");
    }

    [Fact]
    public void OR3_A_Local_Observer_That_Subscribed_Before_The_Owner_Activated_Reads_The_Owner_Computed_Fresh()
    {
        // R15.2 (attack-r2-ordering OR3).
        var hub = new MessageHub();
        var loads = new Loads();
        var query = Resource(hub, loads);
        query.Construct();
        var item = new Item(hub, query);
        var seen = new List<string>();
        query.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(query.State)) seen.Add($"{query.State.Status}/{item.StatusText}");
        };
        ReactiveGraph.Activate(item);

        _ = query.LoadAsync();
        loads.Resolve("data");
        seen.Should().Equal("Loading/Loading", "Ready/Ready");
    }

    [Fact]
    public void OR4_Moving_The_Selection_Is_One_Write()
    {
        // R15.2 (attack-r2-ordering OR4): a computed over the rows' IsCurrent whose value stays is not announced.
        var hub = new MessageHub();
        var list = ConstructedList(hub, "a", "b");
        var (a, b) = (list[0], list[1]);
        list.SelectComponent(a);
        var selected = new Watch<int>(hub, () => (a.IsCurrent ? 1 : 0) + (b.IsCurrent ? 1 : 0));
        selected.Value.Should().Be(1);

        list.SelectComponent(b);
        selected.Value.Should().Be(1);
        selected.Announced.Should().BeEmpty();
    }

    [Fact]
    public void A_Hub_Observer_Of_Current_Reads_A_Computed_Over_It_Fresh()
    {
        // R15.2: a selection commits Current and both flags before its first delivery.
        var hub = new MessageHub();
        var list = ConstructedList(hub, "a", "b");
        var (a, b) = (list[0], list[1]);
        list.SelectComponent(a);
        var current = new Watch<string?>(hub, () => list.Current?.Name, "current");
        var flag = new Watch<bool>(hub, () => b.IsCurrent, "flag");
        var seen = new List<string>();
        hub.OnHub(a, nameof(a.IsCurrent), () => seen.Add($"a.IsCurrent: {current.Value} {flag.Value}"));
        hub.OnHub(list, nameof(list.Current), () => seen.Add($"list.Current: {current.Value} {flag.Value}"));

        list.SelectComponent(b);
        seen.Should().Equal("a.IsCurrent: b True", "list.Current: b True");
        current.Announced.Should().Equal("b");
    }

    [Fact]
    public void A_Hub_Observer_Of_Model_Reads_A_Computed_Over_ModeledHint_Fresh()
    {
        // R15.2, ADR-0282: Model and ModeledHint commit together before the Model send.
        var hub = new MessageHub();
        var doc = ComponentVM<string>.Builder().Name("doc").Services(hub, new TestDispatcher())
            .Model("a").ModeledHinter(model => model.ToUpperInvariant()).Build();
        var hint = new Watch<string>(hub, () => doc.ModeledHint);
        var seen = new List<string>();
        hub.OnHub(doc, "Model", () => seen.Add(hint.Value));

        doc.Model = "b";
        seen.Should().Equal("B");
    }

    [Fact]
    public void A_Slot_Replacement_Commits_Every_Slot_Before_Its_First_Send()
    {
        // R15.2.
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        var pair = AggregateVM2<ComponentVM, ComponentVM>.Builder().Name("pair").Services(hub, dispatcher)
            .Component1(() => Row(hub, "c1")).Component2(() => Row(hub, "c2")).Build();
        var second = new Watch<string>(hub, () => pair.Component2?.Name ?? "-");
        var seen = new List<string>();
        hub.OnHub(pair, nameof(pair.Component1), () => seen.Add(second.Value));

        pair.Construct();
        seen.Should().Equal("c2");
    }

    [Fact]
    public void A_Container_Commits_Its_Membership_Before_The_Local_Emission()
    {
        // R15.2: the local collection-change emission is the publication point.
        var hub = new MessageHub();
        var list = List(hub);
        var count = new Watch<int>(hub, () => list.Count);
        var seen = new List<int>();
        list.CollectionChanged += (_, _) => seen.Add(count.Value);

        list.Add(Row(hub, "a"));
        seen.Should().Equal(1);
    }

    [Fact]
    public void A_Tree_Commits_Every_Changed_Node_Before_Its_First_Send()
    {
        // R15.2.
        var hub = new MessageHub();
        var root = new Node(hub, "root");
        var other = new Node(hub, "other");
        var child = new Node(hub, "child");
        root.AddChild(child);
        var shape = new Watch<string>(hub, () => $"{root.Children.Count}:{other.Children.Count}:{child.Depth}");
        var seen = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (!ReferenceEquals(message.SenderObject, shape)) seen.Add(shape.Value);
        });

        other.ReparentChild(child);
        seen.Should().Equal("0:1:1", "0:1:1");
    }

    [Fact]
    public void A_Reset_Commits_The_Resource_State_Before_The_Cleanup_Of_The_Released_Value_Runs()
    {
        // R15.2: committed where it is stored.
        var hub = new MessageHub();
        var seen = new List<AsyncResourceStatus>();
        Watch<AsyncResourceStatus>? status = null;
        var query = new AsyncResourceVM<string>(
            "query", _ => Task.FromResult("data"), hub, new TestDispatcher(), cleanupValue: _ => seen.Add(status!.Value));
        status = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);

        query.LoadAsync().IsCompletedSuccessfully.Should().BeTrue();
        query.Reset();
        seen.Should().Equal(AsyncResourceStatus.Idle);
    }

    /// <summary>A component that counts its disposal hook.</summary>
    private sealed class CountingVM(IMessageHub hub, string name) : RegisteringVM(name, hub)
    {
        internal int Disposals { get; private set; }

        protected override void OnDispose()
        {
            Disposals++;
            base.OnDispose();
        }
    }

    [Fact]
    public void A_Failing_Observer_Of_A_Dependent_Neither_Fails_Nor_Rolls_Back_A_Status_Transition()
    {
        // R15.2: the drain that settles a status publication sends its failures
        // to the stream-fed route, and the disposal cleanup after Disposed runs.
        var hub = new MessageHub();
        var vm = new CountingVM(hub, "vm");
        var status = new Watch<ConstructionStatus>(hub, () => vm.Status);
        status.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");
        using var reports = new StreamFedReports();

        ThrownBy(vm.Construct).Should().BeNull();
        vm.Status.Should().Be(ConstructionStatus.Constructed);
        ThrownBy(vm.Dispose).Should().BeNull();
        vm.Disposals.Should().Be(1);
        reports.Messages.Should().Equal("observer failed", "observer failed", "observer failed");
        status.Announced.Should().Equal(
            ConstructionStatus.Constructing, ConstructionStatus.Constructed, ConstructionStatus.Disposed);
    }

    [Fact]
    public void A_Removal_Of_The_Current_Child_And_An_Auto_Constructing_Add_Commit_The_Membership_Before_Their_First_Message()
    {
        // R15.2: the membership commits where the children list changes, so the
        // selection and status messages of the mutation read it fresh.
        var hub = new MessageHub();
        var list = ConstructedList(hub, "a", "b");
        var a = list[0];
        list.SelectComponent(a);
        var count = new Watch<int>(hub, () => list.Count, "count");
        var seen = new List<string>();
        hub.OnHub(a, nameof(a.IsCurrent), () => seen.Add($"a.IsCurrent {count.Value}"));
        hub.OnHub(list, nameof(list.Current), () => seen.Add($"list.Current {count.Value}"));

        list.Remove(a);
        seen.Take().Should().Equal("a.IsCurrent 1", "list.Current 1");

        var auto = List(hub, "auto", autoConstructOnAdd: true);
        auto.Construct();
        var autoCount = new Watch<int>(hub, () => auto.Count, "autoCount");
        var row = Row(hub, "row");
        hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage status && ReferenceEquals(message.SenderObject, row))
                seen.Add($"row:{status.Status} {autoCount.Value}");
        });
        auto.Add(row);
        seen.Should().Equal("row:Constructing 1", "row:Constructed 1");
        autoCount.Announced.Should().Equal(1);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void A_Slot_Observer_Runs_After_The_Ownership_Reservation_Is_Released(bool nativeTracking)
    {
        // R15.2: the slot replacement publishes its slots as before, after the
        // ownership reservation, with the switch off and on.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var aggregate = AggregateVM1<ComponentVM>.Builder().Name("agg").Services(hub, new TestDispatcher())
            .Component1(() => Row(hub, "slot")).Build();
        var other = List(hub, "other");
        Exception? error = null;
        hub.OnHub(aggregate, nameof(aggregate.Component1), () => error = ThrownBy(() => other.Add(aggregate.Component1!)));

        aggregate.Construct();
        error.Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Contain("out of a fixed aggregate slot");
    }

    [Fact]
    public void A_Completed_Load_Commits_The_Resource_State_Before_The_Cleanup_Of_The_Previous_Value_Runs()
    {
        // R15.2: committed where it is stored.
        var hub = new MessageHub();
        var loads = new Loads();
        var seen = new List<AsyncResourceStatus>();
        Watch<AsyncResourceStatus>? status = null;
        var query = new AsyncResourceVM<string>("query", loads.Load, hub, new TestDispatcher(),
            retention: AsyncResourceRetention.RetainPrevious, cleanupValue: _ => seen.Add(status!.Value));
        status = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);
        _ = query.LoadAsync();
        loads.Resolve("a");

        _ = query.ReloadAsync();
        loads.Resolve("b");
        seen.Should().Equal(AsyncResourceStatus.Ready);
    }

    [Fact]
    public void A_Resource_Intent_Cancel_And_Reset_Send_A_Failing_Announcement_To_The_Stream_Fed_Route()
    {
        // R15.2, ADR-0276: an intent still returns its task, and Cancel and Reset do not throw.
        var hub = new MessageHub();
        var loads = new Loads();
        var query = Resource(hub, loads);
        var status = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);
        status.PropertyChanged += (_, _) => throw new InvalidOperationException("observer failed");
        using var reports = new StreamFedReports();

        Task? load = null;
        ThrownBy(() => load = query.LoadAsync()).Should().BeNull();
        ThrownBy(query.Cancel).Should().BeNull();
        ThrownBy(() => _ = query.LoadAsync()).Should().BeNull();
        ThrownBy(query.Reset).Should().BeNull();
        load.Should().NotBeNull();
        reports.Messages.Should().Equal("observer failed", "observer failed", "observer failed", "observer failed");
        status.Announced.Should().Equal(
            AsyncResourceStatus.Loading, AsyncResourceStatus.Idle, AsyncResourceStatus.Loading, AsyncResourceStatus.Idle);
    }

    [Fact]
    public void A_Reload_Commits_The_Resource_State_Before_The_Cleanup_Of_The_Discarded_Value_Runs()
    {
        // R15.2: committed where it is stored, before the cleanup callback.
        var hub = new MessageHub();
        var loads = new Loads();
        var seen = new List<AsyncResourceStatus>();
        Watch<AsyncResourceStatus>? status = null;
        var query = new AsyncResourceVM<string>(
            "query", loads.Load, hub, new TestDispatcher(), cleanupValue: _ => seen.Add(status!.Value));
        status = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);
        _ = query.LoadAsync();
        loads.Resolve("data");

        _ = query.ReloadAsync();
        seen.Should().Equal(AsyncResourceStatus.Loading);
    }

    [Fact]
    public void The_Seal_Of_A_Composite_Commits_IsConstructed_Before_Constructed_Is_Published()
    {
        // R15.2: the container commit step assigns Constructed before the
        // publication (spec/06 §5.1); a computed over IsConstructed read in
        // between is fresh. The announcement that the construct hook queued
        // inside an active drain is delivered before that step (R9.8, R13.1 step 6).
        var hub = new MessageHub();
        var trigger = new MixedVM(hub, "trigger");
        var seen = new List<string>();
        Watch<bool>? constructed = null;
        SealedListVM? list = null;
        list = new SealedListVM(hub, afterCommit: () => seen.Add($"hook {list!.Status} {constructed!.Value}"));
        var tag = list.ObservableState("Tag", "");
        list.BeforeWalk = () => tag.Value = "constructing";
        list.Add(Row(hub, "a"));
        constructed = new Watch<bool>(hub, () => list.IsConstructed, "constructed");
        list.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Tag") seen.Add($"tag {list.Status} {constructed.Value}");
        };
        hub.OnHub(trigger, nameof(trigger.N), () => list.Construct());

        trigger.N = 1;
        seen.Should().Equal("tag Constructing False", "hook Constructed True");
        constructed.Announced.Should().Equal(true);
        list.HasInFlightLifecycleForTesting.Should().BeFalse();
    }

    /// <summary>An auto-construct composite with a step before the walk of its children and one after its commit step.</summary>
    private sealed class SealedListVM(IMessageHub hub, Action afterCommit)
        : CompositeVMBase<IComponentVM>("list", hub, new TestDispatcher(), autoConstructOnAdd: true)
    {
        internal Action? BeforeWalk { get; set; }

        protected override void OnConstruct()
        {
            BeforeWalk?.Invoke();
            base.OnConstruct();
            afterCommit();
        }
    }

    // ── One write per library mutation (R15.2) ──────────────────────────────

    [Fact]
    public void A_Selection_A_Model_Assignment_And_A_Slot_Replacement_Each_Settle_Once_After_Their_Own_Messages()
    {
        // R15.2.
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        var list = ConstructedList(hub, "a", "b");
        var (a, b) = (list[0], list[1]);
        list.SelectComponent(a);
        ComponentVM<string>? doc = null;
        doc = ComponentVM<string>.Builder().Name("doc").Services(hub, dispatcher).Model("x")
            .ModeledHinter(model => model.ToUpperInvariant())
            .OnModelChanged(_ => hub.Send(PropertyChangedMessage<IComponentVM>.Create(doc!, "doc", "Callback")))
            .Build();
        var pair = AggregateVM2<ComponentVM, ComponentVM>.Builder().Name("pair").Services(hub, dispatcher)
            .Component1(() => Row(hub, "c1")).Component2(() => Row(hub, "c2")).Build();
        _ = new Watch<string>(hub, () => $"{a.IsCurrent} {b.IsCurrent} {list.Current?.Name}", "selection");
        _ = new Watch<string>(hub, () => $"{doc.Model} {doc.ModeledHint}", "model");
        _ = new Watch<string>(hub, () => $"{pair.Component1?.Name} {pair.Component2?.Name}", "slots");
        var log = hub.Log();

        list.SelectComponent(b);
        doc.Model = "y";
        pair.Construct();
        log.Should().Equal(
            "a.IsCurrent", "b.IsCurrent", "list.Current", "selection.Value",
            "doc.Model", "doc.ModeledHint", "doc.Callback", "model.Value",
            "pair:Constructing", "pair.Component1", "pair.Component2", "slots.Value",
            "c1:Constructing", "c1:Constructed", "c2:Constructing", "c2:Constructed", "pair:Constructed");
    }

    [Fact]
    public void A_Mutation_Inside_An_Open_Batch_Keeps_Reads_Fresh_And_Settles_Once_After_The_Reset()
    {
        // R15.2: the batch's commits settle at its outermost exit.
        var hub = new MessageHub();
        var list = List(hub);
        var group = Group(hub);
        var count = new Watch<int>(hub, () => list.Count + group.Count, "count");
        var log = hub.Log();

        var outer = list.BatchUpdate();
        var inner = list.BatchUpdate();
        var groupBatch = group.BatchUpdate();
        list.Add(Row(hub, "a"));
        count.Value.Should().Be(1);
        group.Add(Row(hub, "b"));
        count.Value.Should().Be(2);
        list.Add(Row(hub, "c"));
        inner.Dispose();
        count.Value.Should().Be(3);
        log.Should().BeEmpty();
        groupBatch.Dispose();
        outer.Dispose();
        log.Should().Equal("group:Reset", "count.Value", "list:Reset");
        count.Announced.Should().Equal(3);
    }

    [Fact]
    public void A_Reconcile_Settles_Once_After_The_Reset()
    {
        // R15.2: its batch holds every change, and its reads are untracked (R5.7).
        var hub = new MessageHub();
        var list = List(hub);
        list.Add(Row(hub, "a"));
        var names = new Watch<string>(hub, () => string.Concat(list.Select(row => row.Name)), "names");
        var log = hub.Log();

        list.Reconcile(["x", "y", "z"], key => key, row => row.Name, key => Row(hub, key));

        log.Where(entry => entry is "names.Value" or "list:Reset").Should().Equal("list:Reset", "names.Value");
        names.Announced.Should().Equal("xyz");
    }

    [Fact]
    public void The_Keys_Of_A_Keyed_Composite_Follow_Its_Members_And_Its_Current()
    {
        // R15.1: ActiveKey and TryGet read Current and the membership, once per change.
        var hub = new MessageHub();
        var pages = new KeyedCompositeVM<string, ComponentVM>("pages", hub, new TestDispatcher(), KeyedRetention.RetainAll);
        pages.Construct();
        var active = new Watch<string?>(hub, () => pages.ActiveKey, "active");
        var found = new Watch<string?>(hub, () => pages.TryGet("a")?.Name, "found");

        var a = pages.Open("a", key => Row(hub, key));
        pages.Open("b", key => Row(hub, key));
        pages.Remove(a);
        pages.Open("a", key => Row(hub, key));
        pages.Dispose();

        active.Announced.Should().Equal("a", "b", "a", null);
        found.Announced.Should().Equal("a", null, "a", null);
    }

    private sealed class ReadingRow(string name, IMessageHub hub, Action read)
        : ComponentVMBase(name, hub, new TestDispatcher())
    {
        public override ViewModelType Type => ViewModelType.Component;

        protected override void OnConstruct() => read();
    }

    [Fact]
    public void A_Computed_Over_TryGet_Is_Fresh_After_A_Read_Before_The_Key_Changed()
    {
        // R15.2: the key changes after the children list, and a construct hook reads in between.
        var hub = new MessageHub();
        var pages = new KeyedCompositeVM<string, IComponentVM>("pages", hub, new TestDispatcher(), KeyedRetention.RetainAll);
        pages.Construct();
        var other = CompositeVM<IComponentVM>.Builder().Name("other").Services(hub, new TestDispatcher())
            .Children(() => []).AutoConstructOnAdd(true).Build();
        other.Construct();
        var found = new Watch<string>(hub,
            () => (pages.TryGet("a")?.Name ?? "-") + (pages.TryGet("b")?.Name ?? "-"), "found");
        var size = new Watch<int>(hub, () => pages.Count, "size");
        IComponentVM Reading(string name) => new ReadingRow(name, hub, () => _ = found.Value);

        pages.Open("a", Reading);
        found.Value.Should().Be("a-");
        pages[0] = Reading("n");
        found.Value.Should().Be("--");
        var moved = pages.Open("b", Reading);
        moved.Destruct();
        other.Add(moved); // Constructs it again, before the transfer commits.
        found.Value.Should().Be("--");
        found.Announced.Should().Equal("a-", "--", "-b", "--");
        size.Announced.Should().Equal(1, 2, 1); // The commit of the keys announces no Count.
    }

    [Fact]
    public void A_Write_That_User_Code_Makes_While_A_Batch_Is_Open_Settles_The_Batch_Commits_With_It()
    {
        // R15.2: a write of user code is its own write, together with the native commits made before it.
        var hub = new MessageHub();
        var list = List(hub);
        var other = new MixedVM(hub, "other");
        _ = new Watch<int>(hub, () => list.Count, "count");
        var log = hub.Log();

        var batch = list.BatchUpdate();
        list.Add(Row(hub, "a"));
        other.N = 2;
        batch.Dispose();
        log.Should().Equal("other.N", "count.Value", "list:Reset");
    }

    [Fact]
    public void InvalidateSubtree_And_AttachMany_Are_Each_One_Write()
    {
        // R15.2: settled after their last message.
        var hub = new MessageHub();
        var grandchild = new Node(hub, "grandchild");
        var child = new Node(hub, "child", _ => [grandchild]);
        var root = new Node(hub, "root", _ => [child]);
        _ = root.Children;
        _ = child.Children;
        _ = new Watch<string>(hub,
            () => $"{child.HierarchicalParent?.Model ?? "-"}/{grandchild.HierarchicalParent?.Model ?? "-"}", "links");
        var tree = new Node(hub, "tree");
        _ = new Watch<int>(hub, () => tree.Children.Count, "size");
        var log = hub.Log();

        root.InvalidateSubtree();
        log.Take().Should().Equal("child.Children", "root.Children", "links.Value");
        tree.AttachMany([new Node(hub, "x"), new Node(hub, "y")], node => node.Model, _ => BatchParentKey<string>.Root);
        log.Should().Equal("tree:Added", "x.HierarchicalParent", "tree:Added", "y.HierarchicalParent", "size.Value");
    }

    [Fact]
    public void After_ReparentChild_A_Computed_Over_The_Depth_Of_A_Materialized_Descendant_Is_Fresh_And_Announced_Once()
    {
        // R15.2: a reparent commits the Depth and Path of every materialized descendant of the moved child.
        var hub = new MessageHub();
        var leaf = new Node(hub, "leaf");
        var middle = new Node(hub, "middle", _ => [leaf]);
        var root = new Node(hub, "root");
        var other = new Node(hub, "other");
        root.AddChild(other);
        _ = middle.Children;
        var depth = new Watch<int>(hub, () => leaf.Depth, "depth");
        var seen = new List<int>();
        hub.Messages.Subscribe(message =>
        {
            if (message is TreeStructureChangedMessage) seen.Add(depth.Value);
        });

        other.ReparentChild(middle);
        seen.Should().Equal(3);
        depth.Announced.Should().Equal(3);
    }

    [Fact]
    public void After_InvalidateChildren_A_Computed_Over_A_Dropped_Child_Parent_Is_Fresh_And_Announced_Once()
    {
        // R15.2: the drop commits each dropped child's HierarchicalParent before the Children send.
        var hub = new MessageHub();
        var child = new Node(hub, "child");
        var root = new Node(hub, "root", _ => [child]);
        _ = root.Children;
        var parent = new Watch<string>(hub, () => child.HierarchicalParent?.Model ?? "-", "parent");
        var seen = new List<string>();
        hub.OnHub(root, nameof(root.Children), () => seen.Add(parent.Value));

        root.InvalidateChildren();
        seen.Should().Equal("-");
        parent.Announced.Should().Equal("-");
    }

    [Fact]
    public void A_Factory_Population_Of_A_Composite_And_Of_A_Group_Is_One_Write()
    {
        // R15.2: a population commits every child before its first message and settles after its last one.
        var hub = new MessageHub();
        var list = CompositeVM<ComponentVM>.Builder().Name("list").Services(hub, new TestDispatcher())
            .Children(() => [Row(hub, "a"), Row(hub, "b")]).Build();
        var group = GroupVM<ComponentVM>.Builder().Name("group").Services(hub, new TestDispatcher())
            .Children(() => [Row(hub, "c"), Row(hub, "d")]).Build();
        _ = new Watch<int>(hub, () => list.Count, "listCount");
        _ = new Watch<int>(hub, () => group.Count, "groupCount");
        var log = hub.Log();

        list.Construct();
        group.Construct();
        log.Where(entry => !entry.Contains(":Construct", StringComparison.Ordinal)).Should().Equal(
            "list:Add", "list:Add", "listCount.Value", "group:Add", "group:Add", "groupCount.Value");
    }

    [Fact]
    public void A_Resource_State_Publication_And_Its_Command_Raises_Are_One_Write()
    {
        // R15.2: also when a load completes.
        var hub = new MessageHub();
        var loads = new Loads();
        var query = Resource(hub, loads);
        _ = new Watch<AsyncResourceStatus>(hub, () => query.State.Status);
        var log = hub.Log();
        query.ReloadCommand.CanExecuteChanged += (_, _) => log.Add("reload raised");

        _ = query.LoadAsync();
        log.Take().Should().Equal("query.State", "reload raised", "watch.Value");
        loads.Resolve("data");
        log.Take().Should().Equal("query.State", "reload raised", "watch.Value");
        var reload = query.ReloadAsync();
        log.Take().Should().Equal("query.State", "reload raised", "watch.Value");
        loads.Fail(new InvalidOperationException("load failed"));
        log.Should().Equal("query.State", "reload raised", "watch.Value");
        reload.IsCompleted.Should().BeTrue();
    }

    // ── Commits inside evaluation frames (R15.2, R16.7) ─────────────────────

    [Fact]
    public void A_Lazy_Children_Factory_Run_By_A_Computed_Commits_When_The_Outermost_Evaluation_Returns()
    {
        // R15.2: the commit is deferred, not dropped.
        var hub = new MessageHub();
        var loose = new Node(hub, "loose");
        var root = new Node(hub, "root", _ => [loose]);
        var parent = new Watch<string>(hub, () => loose.HierarchicalParent?.Model ?? "-", "parent");

        // The baseline of this computed materializes root's children inside its evaluation.
        var size = new Watch<int>(hub, () => root.Children.Count, "size");
        size.Value.Should().Be(1);
        parent.Announced.Should().Equal("root");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Lazy_Children_Factory_Run_By_A_Computed_During_A_Settle_Joins_That_Settle()
    {
        // R15.2, R8.1: one settle announces both, by height and then creation order.
        var hub = new MessageHub();
        var gate = new MixedVM(hub, "gate");
        var loose = new Node(hub, "loose");
        var root = new Node(hub, "root", _ => [loose]);
        var parent = new Watch<string>(hub, () => loose.HierarchicalParent?.Model ?? "-", "parent");
        var size = new Watch<int>(hub, () => gate.N > 0 ? root.Children.Count : 0, "size");
        var log = hub.Log();

        gate.N = 1;
        log.Should().Equal("gate.N", "parent.Value", "size.Value");
        parent.Value.Should().Be("root");
        size.Value.Should().Be(1);
    }

    [Fact]
    public void A_Read_Outside_Every_Frame_Makes_No_Node_And_A_Read_After_Disposed_Records_Nothing()
    {
        // R15.1, R5.6.
        var hub = new MessageHub();
        var vm = Row(hub, "vm");
        _ = vm.Status;
        _ = vm.IsCurrent;
        NativeNodes.HasTable(vm).Should().BeFalse();

        var watched = Row(hub, "watched");
        var status = new Watch<ConstructionStatus>(hub, () => watched.Status);
        NativeNodes.HasTable(watched).Should().BeTrue();
        watched.Dispose();
        status.Value.Should().Be(ConstructionStatus.Disposed);
        NativeNodes.HasTable(watched).Should().BeFalse("the graph release drops the table");
        status.Announced.Should().Equal(ConstructionStatus.Disposed);
    }

    [Fact]
    public void With_The_Switch_Off_No_Node_Is_Made_Nothing_Is_Committed_And_No_Operation_Is_Refused()
    {
        // Proposal §7.1: the switch is off by default.
        ReactiveGraph.NativeTracking = false;
        var hub = new MessageHub();
        var vm = Row(hub, "vm");
        var list = List(hub);
        var status = new Watch<ConstructionStatus>(hub, () => vm.Status);
        var adding = new Watch<int>(hub, () =>
        {
            if (list.Count == 0) list.Add(Row(hub, "added"));
            return list.Count;
        });

        vm.Construct();
        status.Announced.Should().BeEmpty();
        NativeNodes.HasTable(vm).Should().BeFalse();
        adding.Value.Should().Be(1);
        list.Count.Should().Be(1);
    }
}
