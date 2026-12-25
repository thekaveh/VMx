using FluentAssertions;
using VMx.Aggregates;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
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
/// Library operations and deliveries run untracked (R5.7, R5.8), and a
/// library operation inside an evaluation frame throws
/// <see cref="ReactiveWriteException"/> before it changes anything (R5.7,
/// R16.7), with native tracking on. Ported from the prototype: fix-r1 "a
/// library mutation of an untouched object inside a computed throws", with
/// <c>CompositeVM.Add</c>, and fix-r1 "an observer that reads state during a
/// delivery an effect caused adds nothing to the effect", with the graph's
/// frame primitive in place of effect().
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveLibraryOperationTests : NativeTrackingTests
{
    /// <summary>
    /// Runs <paramref name="operation"/> inside the evaluation of a registered
    /// computed and returns what reading the computed throws. The hub stays
    /// silent: the operation changed nothing.
    /// </summary>
    private static Exception? RefusedInComputed(IMessageHub hub, Action operation)
    {
        var log = hub.Log();
        var reader = new Watch<bool>(hub, () =>
        {
            operation();
            return true;
        }, "reader");
        var error = ThrownBy(() => _ = reader.Value);
        log.Should().BeEmpty();
        return error;
    }

    private static void AllRefused(IMessageHub hub, params Action[] operations)
    {
        foreach (var operation in operations)
            RefusedInComputed(hub, operation).Should().BeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void Fix_R1_A_Container_Mutation_Inside_A_Computed_Throws_And_The_Container_Is_Unchanged()
    {
        // R5.7, R16.7 (fix-r1 "a library mutation of an untouched object inside a computed throws").
        var hub = new MessageHub();
        var list = List(hub);
        var row = Row(hub, "row");

        RefusedInComputed(hub, () => list.Add(row)).Should().BeOfType<ReactiveWriteException>();
        list.Count.Should().Be(0);
        row.GetParent().Should().BeNull();
    }

    [Fact]
    public void The_Lifecycle_Calls_And_Activate_Are_Refused()
    {
        // R5.7: Construct, ConstructAsync, Destruct, DestructAsync, Reconstruct,
        // ReconstructAsync, Dispose, Select, Deselect and the activation entry (trigger e).
        var hub = new MessageHub();
        var list = List(hub);
        var child = Row(hub, "child");
        list.Add(child);
        list.Construct();
        var leaf = Row(hub, "leaf");
        var constructed = Row(hub, "constructed");
        constructed.Construct();
        var aggregate = AggregateVM1<ComponentVM>.Builder().Name("agg").Services(hub, new TestDispatcher())
            .Component1(() => Row(hub, "slot")).Build();
        var group = Group(hub);

        AllRefused(hub,
            leaf.Construct,
            () => _ = leaf.ConstructAsync(),
            constructed.Destruct,
            () => _ = constructed.DestructAsync(),
            constructed.Reconstruct,
            () => _ = constructed.ReconstructAsync(),
            leaf.Dispose,
            list.Dispose,
            group.Dispose,
            aggregate.Dispose,
            child.Select,
            () => ReactiveGraph.Activate(leaf));
        list.SelectComponent(child);
        AllRefused(hub, child.Deselect);
        leaf.Status.Should().Be(ConstructionStatus.Destructed);
        constructed.Status.Should().Be(ConstructionStatus.Constructed);
        list.Status.Should().Be(ConstructionStatus.Constructed);
        group.Status.Should().Be(ConstructionStatus.Destructed);
        aggregate.Status.Should().Be(ConstructionStatus.Destructed);
        list.Current.Should().BeSameAs(child);
        leaf.IsActivated().Should().BeFalse();
    }

    [Fact]
    public void Each_Structural_Call_BatchUpdate_And_Selection_Call_Of_A_Composite_And_A_Group_Is_Refused()
    {
        // R5.7.
        var hub = new MessageHub();
        var list = List(hub);
        var group = Group(hub);
        var (a, b, c, d) = (Row(hub, "a"), Row(hub, "b"), Row(hub, "c"), Row(hub, "d"));
        list.Add(a);
        list.Add(b);
        group.Add(c);
        group.Add(d);
        list.Construct();
        var spare = Row(hub, "spare");

        AllRefused(hub,
            () => list.Add(spare), () => list.Insert(0, spare), () => list[0] = spare, () => list.Remove(a),
            () => list.RemoveAt(0), list.Clear, () => list.Move(0, 1), () => list.BatchUpdate(),
            () => group.Add(spare), () => group.Insert(0, spare), () => group[0] = spare, () => group.Remove(c),
            () => group.RemoveAt(0), group.Clear, () => group.Move(0, 1), () => group.BatchUpdate(),
            () => list.SelectComponent(a), () => list.Current = a, () => list.DeselectComponent(a),
            () => list.Reconcile(["b"], key => key, row => row.Name, _ => spare),
            () => group.Reconcile(["d"], key => key, row => row.Name, _ => spare));
        list.Snapshot().Should().Equal(a, b);
        group.Snapshot().Should().Equal(c, d);
        list.Current.Should().BeNull();
        spare.GetParent().Should().BeNull();
    }

    [Fact]
    public void Open_And_Close_Of_A_Keyed_Composite_Are_Refused_Before_Create_Runs()
    {
        // R5.7.
        var hub = new MessageHub();
        var pages = new KeyedCompositeVM<string, ComponentVM>("pages", hub, new TestDispatcher());
        var a = pages.Open("a", key => Row(hub, key));

        AllRefused(hub,
            () => pages.Open("a", key => Row(hub, key)),
            () => pages.Open("b", _ => throw new NotSupportedException("create ran")),
            () => pages.Close("a"));
        pages.Should().Equal(a);
        pages.Current.Should().BeSameAs(a);
    }

    [Fact]
    public void Each_Structural_Call_Of_A_Tree_Is_Refused()
    {
        // R5.7.
        var hub = new MessageHub();
        var root = new Node(hub, "root");
        var other = new Node(hub, "other");
        var child = new Node(hub, "child");
        root.AddChild(child);
        var loose = new Node(hub, "loose");

        AllRefused(hub,
            () => root.AddChild(loose),
            () => root.RemoveChild(child),
            () => other.ReparentChild(child),
            () => root.AttachMany([loose], node => node.Model, _ => BatchParentKey<string>.Root),
            root.InvalidateChildren,
            root.InvalidateSubtree);
        root.Children.Should().Equal(child);
        child.HierarchicalParent.Should().BeSameAs(root);
        loose.HierarchicalParent.Should().BeNull();
    }

    [Fact]
    public void A_Model_Assignment_And_The_Explicit_Republish_Of_Both_Modeled_Classes_Are_Refused()
    {
        // R5.7.
        var hub = new MessageHub();
        var doc = ComponentVM<string>.Builder().Name("doc").Services(hub, new TestDispatcher()).Model("a").Build();
        var fixedDoc = ReadonlyComponentVM<string>.Builder().Name("fixed").Services(hub, new TestDispatcher())
            .Model("x").Build();

        AllRefused(hub, () => doc.Model = "b", doc.RepublishModel, fixedDoc.RepublishModel);
        doc.Model.Should().Be("a");
    }

    [Fact]
    public void Each_Resource_Intent_Throws_At_The_Call_And_The_Loader_Is_Not_Called()
    {
        // R5.7: LoadAsync, ReloadAsync, RefreshAsync, EnsureLoadedAsync, Cancel and Reset.
        var hub = new MessageHub();
        var loads = 0;
        var query = new AsyncResourceVM<string>("query", _ =>
        {
            loads++;
            return Task.FromResult("data");
        }, hub, new TestDispatcher());

        AllRefused(hub,
            () => _ = query.LoadAsync(), () => _ = query.ReloadAsync(), () => _ = query.RefreshAsync(),
            () => _ = query.EnsureLoadedAsync(), query.Cancel, query.Reset);
        loads.Should().Be(0);
        query.LoadAsync().IsCompletedSuccessfully.Should().BeTrue();
        loads.Should().Be(1);
        AllRefused(hub, query.Reset);
        query.State.Status.Should().Be(AsyncResourceStatus.Ready);
    }

    [Fact]
    public void Each_Projection_And_Cursor_Change_Of_A_Filtered_View_Is_Refused()
    {
        // R5.7: SetPredicate, SetComparer, Refresh, SetCurrent, the cursor moves,
        // RefreshScores and Dispose.
        var hub = new MessageHub();
        var list = List(hub);
        list.Add(Row(hub, "a"));
        list.Add(Row(hub, "b"));
        var view = new FilteredCompositeVM<ComponentVM>(list);
        var scored = new ScoredFilteredCompositeVM<ComponentVM>(list, _ => 1);
        var changes = new List<string>();
        view.Changed += (_, _) => changes.Add("view");
        scored.Changed += (_, _) => changes.Add("scored");

        AllRefused(hub,
            () => view.SetPredicate(_ => false), () => view.SetComparer(Comparer<ComponentVM>.Default), view.Refresh,
            () => view.SetCurrent(null), () => view.Current = null, view.MoveToNextVisible,
            view.MoveToPreviousVisible, scored.RefreshScores, view.Dispose);
        changes.Should().BeEmpty();
        view.Current.Should().BeSameAs(list[0]);
    }

    [Fact]
    public void A_Getter_Or_Query_Inside_A_Computed_Is_Tracked()
    {
        // R5.3, R5.7: Count, the indexer, Snapshot() and CanSelectComponent stay transparent.
        var hub = new MessageHub();
        var list = List(hub);
        var a = Row(hub, "a");
        list.Add(a);
        var first = new Watch<string>(hub, () => list[0].Name, "first");
        var size = new Watch<int>(hub, () => list.Snapshot().Count, "size");
        var selectable = new Watch<bool>(hub, () => list.CanSelectComponent(a), "selectable");

        a.Construct();
        list.Insert(0, Row(hub, "b"));
        list.Remove(a);
        first.Announced.Should().Equal("b");
        size.Announced.Should().Equal(2, 1);
        selectable.Announced.Should().Equal(true, false);
    }

    [Fact]
    public void A_Helper_Call_Inside_A_Computed_Delivers_Commits_Nothing_Is_Reported_And_Its_Observers_Run_Untracked()
    {
        // R16.7: the publication delivers, commits no native node and goes to
        // the stream-fed route. R5.8: a hub observer of the message reads
        // another view-model's IsCurrent; a later change of it does not
        // evaluate the computed again.
        var hub = new MessageHub();
        var legacy = new MixedVM(hub, "legacy");
        var other = Row(hub, "other");
        var flag = new Watch<bool>(hub, () => legacy.IsCurrent, "flag");
        hub.OnHub(legacy, nameof(legacy.IsCurrent), () => _ = other.IsCurrent);
        var log = hub.Log();
        var flagEvaluations = flag.Evaluations;
        using var reports = new StreamFedReports();

        var notifier = new Watch<bool>(hub, () =>
        {
            legacy.Notify(nameof(legacy.IsCurrent));
            return true;
        }, "notifier");
        log.Take().Should().Equal("legacy.IsCurrent");
        flag.Evaluations.Should().Be(flagEvaluations);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();

        var notifierEvaluations = notifier.Evaluations;
        other.IsCurrent = true;
        notifier.Evaluations.Should().Be(notifierEvaluations);

        // Control: outside a frame the same call commits the node.
        legacy.Notify(nameof(legacy.IsCurrent));
        flag.Evaluations.Should().Be(flagEvaluations + 1);
    }

    [Fact]
    public void A_Graph_Announcement_That_A_Flush_Delivers_Inside_An_Evaluation_Frame_Is_Not_Reported()
    {
        // R16.7, R9.8.
        var hub = new MessageHub();
        var legacy = new MixedVM(hub, "legacy");
        var gate = new MixedVM(hub, "gate");
        _ = new Watch<int>(hub, () =>
        {
            // The settle of gate.N evaluates this while legacy.N waits in the queue: the helper call flushes it.
            if (gate.N > 1) legacy.Notify("Ping");
            return gate.N;
        }, "reader");
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            legacy.N = 5;
            gate.N = 2;
        });
        var log = hub.Log();
        using var reports = new StreamFedReports();

        trigger.N = 2;
        log.Take(3).Should().Equal("trigger.N", "legacy.N", "legacy.Ping");
        reports.Errors.Should().ContainSingle().Which.Message.Should().Contain("MixedVM(legacy).Ping");
    }

    [Fact]
    public void A_Hub_Send_That_User_Code_Makes_Inside_A_Computed_Delivers_Untracked()
    {
        // R5.8: the hub's delivery runs untracked.
        var hub = new MessageHub();
        var other = new MixedVM(hub, "other");
        var sender = Row(hub, "sender");
        hub.OnHub(sender, "Direct", () => _ = other.N);
        var reader = new Watch<int>(hub, () =>
        {
            hub.Send(PropertyChangedMessage<IComponentVM>.Create(sender, "sender", "Direct"));
            return 1;
        });
        var evaluations = reader.Evaluations;

        other.N = 2;
        reader.Evaluations.Should().Be(evaluations);
    }

    [Fact]
    public void Fix_R1_An_Observer_That_Reads_State_During_A_Delivery_That_A_Frame_Caused_Adds_Nothing_To_The_Frame()
    {
        // R5.8 (fix-r1 "an observer that reads state during a delivery an effect caused").
        var hub = new MessageHub();
        var other = new MixedVM(hub, "other");
        var legacy = new MixedVM(hub, "legacy");
        hub.OnHub(legacy, "Ping", () => _ = other.N);
        var host = new RegisteringVM("host", hub);
        var go = host.Signal(0);
        var runs = 0;
        var effect = new StubEffect(host, () =>
        {
            runs++;
            _ = go.Value;
            legacy.Ping();
        });

        effect.Start();
        other.N = 2;
        runs.Should().Be(1);
        go.Value = 1;
        runs.Should().Be(2);
    }

    /// <summary>A component whose disposal hook reads <c>read</c>.</summary>
    private sealed class DisposeReaderVM(IMessageHub hub, Action read) : RegisteringVM("disposing", hub)
    {
        protected override void OnDispose()
        {
            read();
            base.OnDispose();
        }
    }

    [Fact]
    public void A_Lifecycle_Call_A_Model_Assignment_And_A_Disposal_That_A_Frame_Makes_Record_Nothing_Of_The_User_Code_They_Run()
    {
        // R5.7: a library operation runs untracked.
        var hub = new MessageHub();
        var other = new MixedVM(hub, "other");
        var vm = ComponentVM.Builder().Name("vm").Services(hub, new TestDispatcher())
            .OnConstruct(() => _ = other.N).Build();
        var doc = ComponentVM<int>.Builder().Name("doc").Services(hub, new TestDispatcher()).Model(0)
            .OnModelChanged(_ => _ = other.N).Build();
        var disposing = new DisposeReaderVM(hub, () => _ = other.N);
        var host = new RegisteringVM("host", hub);
        var go = host.Signal(0);
        var runs = 0;
        var effect = new StubEffect(host, () =>
        {
            runs++;
            var value = go.Value;
            if (value == 0) vm.Construct();
            else if (value == 1) doc.Model = value;
            else disposing.Dispose();
        });

        // After each run, a change of what the user code read runs nothing again.
        effect.Start();
        other.N = 1;
        runs.Should().Be(1);
        go.Value = 1;
        other.N = 2;
        runs.Should().Be(2);
        go.Value = 2;
        other.N = 3;
        runs.Should().Be(3);
    }

    [Fact]
    public void A_Lazy_Children_Factory_That_A_Computed_Runs_Is_Not_Refused_And_Its_Reads_Are_No_Dependency()
    {
        // R5.7: the factory runs untracked as a library mutation, not refused.
        var hub = new MessageHub();
        var other = new MixedVM(hub, "other");
        var root = new Node(hub, "root", parent =>
        {
            _ = other.N;
            return [];
        });
        var size = new Watch<int>(hub, () => root.Children.Count);
        var evaluations = size.Evaluations;

        size.Value.Should().Be(0);
        other.N = 2;
        size.Evaluations.Should().Be(evaluations);
    }

    [Fact]
    public void A_Model_Assignment_Whose_Callback_Throws_Settles_What_It_Committed_And_The_Error_Propagates()
    {
        // R15.2, R7.3.
        var hub = new MessageHub();
        var doc = ComponentVM<string>.Builder().Name("doc").Services(hub, new TestDispatcher()).Model("a")
            .OnModelChanged(_ => throw new InvalidOperationException("callback failed")).Build();
        var model = new Watch<string>(hub, () => doc.Model);

        ThrownBy(() => doc.Model = "b").Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("callback failed");
        model.Announced.Should().Equal("b");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }
}
