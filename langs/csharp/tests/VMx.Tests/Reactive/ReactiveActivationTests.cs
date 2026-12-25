using FluentAssertions;
using VMx.Aggregates;
using VMx.Collections;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Activation (R4): the prototype's <c>activation.test.ts</c> (RSTATE-006 to
/// RSTATE-008, without the member parts of #2143), the R4.4 to R4.6 rules and
/// the container paths of trigger (c) and the cascade (d).
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveActivationTests
{
    // ── RSTATE-006: triggers and the cascade ────────────────────────────────

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public void Trigger_A_Activates_After_Constructing_Is_Published_And_Before_OnConstruct(bool background)
    {
        // R4.2 (a), R13.1 step 2 (prototype: RSTATE-006 a), inline and in the background
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        var source = new SourceVM(hub);
        var reader = new ReaderVM(hub, source, dispatcher: dispatcher, background: background);
        hub.Messages.Subscribe(message =>
        {
            if (message is ConstructionStatusChangedMessage status && ReferenceEquals(status.Sender, reader))
                reader.Log.Add($"status:{status.Status}");
        });
        var names = hub.HubNames();
        source.N = 2;
        names.Take().Should().Equal("source.N");
        reader.Log.Should().BeEmpty();

        reader.Construct();
        if (background)
        {
            reader.Log.Should().Equal("status:Constructing", "eval:2");
            dispatcher.BackgroundScheduler.Start();
            dispatcher.ForegroundScheduler.Start();
        }
        reader.Log.Should().Equal("status:Constructing", "eval:2", "onConstruct", "status:Constructed");
        names.Should().BeEmpty("activation announces nothing");

        source.N = 3;
        names.Should().Equal("source.N", "reader.Twice");
    }

    [Fact]
    public void Trigger_B_The_First_PropertyChanged_Handler_Activates()
    {
        // R4.2 (b) (prototype: RSTATE-006 b)
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var reader = new ReaderVM(hub, source);
        var names = hub.HubNames();
        source.N = 5;
        names.Take().Should().Equal("source.N");

        var local = new List<string>();
        void Record(object? sender, System.ComponentModel.PropertyChangedEventArgs args) => local.Add(args.PropertyName!);
        reader.PropertyChanged += Record;
        source.N = 6;
        names.Take().Should().Equal("source.N", "reader.Twice");
        local.Take().Should().Equal("Twice");

        reader.PropertyChanged -= Record;
        source.N = 7;
        names.Should().Equal("source.N", "reader.Twice");
        local.Should().BeEmpty("a removed handler is not called");
    }

    [Theory]
    [InlineData("a")]
    [InlineData("b")]
    [InlineData("e")]
    public void Each_Trigger_Activates_Once_Announces_Nothing_And_Evaluates_Each_Computed_Once(string trigger)
    {
        // R4.1, R4.2 (a), (b), (e), R4.3
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var reader = new ReaderVM(hub, source);
        var names = hub.HubNames();
        List<string>? local = null;

        switch (trigger)
        {
            case "a":
                reader.Construct();
                reader.Construct();
                break;
            case "b":
                local = reader.LocalComputedNames();
                reader.PropertyChanged += (_, _) => { };
                break;
            default:
                ReactiveGraph.Activate(reader);
                ReactiveGraph.Activate(reader);
                break;
        }
        reader.Log.Count(entry => entry.StartsWith("eval:", StringComparison.Ordinal)).Should().Be(1);
        names.Should().BeEmpty();
        local?.Should().BeEmpty();

        // Each change is announced once per settle, on the hub first, then locally.
        local ??= reader.LocalComputedNames();
        var order = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> { PropertyName: "Twice" }) order.Add("hub");
        });
        reader.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Twice") order.Add("local");
        };
        source.N = 2;
        names.Should().Equal("source.N", "reader.Twice");
        local.Should().Equal("Twice");
        order.Should().Equal("hub", "local");
    }

    [Theory]
    [InlineData("composite")]
    [InlineData("group")]
    public void The_Children_Of_An_Activated_Container_Activate_Also_When_Added_Later(string kind)
    {
        // R4.1 step 2, R4.2 (c), (d) (prototype: RSTATE-006 c, d without the members of #2143)
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        var source = new SourceVM(hub);
        IVmCollection<IComponentVM> container = kind == "composite"
            ? CompositeVM<IComponentVM>.Builder().Name("container").Services(hub, dispatcher).Children(() => []).Build()
            : GroupVM<IComponentVM>.Builder().Name("container").Services(hub, dispatcher).Children(() => []).Build();
        var child = new ReaderVM(hub, source, "child");
        container.Add(child);
        ReactiveGraph.Activate(container);
        var added = new ReaderVM(hub, source, "added");
        container.Add(added);
        var names = hub.HubNames();

        source.N = 10;
        names.Should().Equal("source.N", "child.Twice", "added.Twice");
        added.Twice.Should().Be(20);
        child.Status.Should().Be(ConstructionStatus.Destructed, "the cascade activates; it does not construct");
    }

    [Fact]
    public void Activate_Is_Idempotent_And_Does_Nothing_Once_Disposal_Started()
    {
        // R4.2 (e), R4.3 (prototype: RSTATE-006 e)
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var reader = new ReaderVM(hub, source);
        ReactiveGraph.Activate(reader);
        ReactiveGraph.Activate(reader);
        reader.Log.Should().Equal("eval:1");
        var other = new ReaderVM(hub, source, "other");
        other.Dispose();
        ReactiveGraph.Activate(other);
        other.IsActivated().Should().BeFalse();
        // A cascade skips a disposed child too.
        var root = new TreeNodeVM(1, source, hub, _ => [new TreeNodeVM(2, source, hub)]);
        var disposed = root.Children[0];
        disposed.Dispose();
        ReactiveGraph.Activate(root);
        root.IsActivated().Should().BeTrue();
        disposed.IsActivated().Should().BeFalse();
        var names = hub.HubNames();

        source.N = 2;
        names.Should().Equal("source.N", "reader.Twice", "node1.Scaled");
        other.Log.Should().BeEmpty();
    }

    [Fact]
    public void Activate_Inside_An_Evaluation_Frame_Throws_ReactiveWriteException()
    {
        // R5.7, R16.7: activate() is a library operation.
        var hub = new MessageHub();
        var target = new ReaderVM(hub, new SourceVM(hub));
        var vm = new RegisteringVM("outer", hub);
        var bad = vm.Computed("Bad", () =>
        {
            ReactiveGraph.Activate(target);
            return 1;
        });
        ReactiveGraph.Activate(vm);

        var read = () => bad.Value;
        read.Should().Throw<ReactiveWriteException>();
        target.IsActivated().Should().BeFalse();
    }

    // ── RSTATE-007: silent baselines ────────────────────────────────────────

    [Fact]
    public void Activation_Announces_Nothing()
    {
        // R4.1 (prototype: RSTATE-007)
        var hub = new MessageHub();
        var reader = new ReaderVM(hub, new SourceVM(hub));
        var names = hub.HubNames();

        ReactiveGraph.Activate(reader);
        reader.Construct();
        names.Should().BeEmpty();
        reader.Log.Should().Equal("eval:1", "onConstruct");
    }

    [Theory]
    [InlineData("b")]
    [InlineData("e")]
    public void A_Throwing_Baseline_Leaves_An_Error_Node_That_Is_Not_Reported_Or_Announced(string trigger)
    {
        // R4.1 step 3, R16.3 (prototype: RSTATE-007); C# discards the stream-fed route.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var source = new SourceVM(hub, initial: -1);
        var vm = new RegisteringVM("fragile", hub);
        var value = vm.Computed("Value", () => source.N < 0 ? throw new InvalidOperationException("negative") : source.N);
        var names = hub.HubNames();

        List<string> local;
        if (trigger == "b")
        {
            var subscribe = () => vm.LocalComputedNames();
            local = subscribe.Should().NotThrow().Subject;
        }
        else
        {
            var activate = () => ReactiveGraph.Activate(vm);
            activate.Should().NotThrow();
            local = vm.LocalComputedNames();
        }
        reports.Errors.Should().BeEmpty();
        names.Should().BeEmpty();
        local.Should().BeEmpty();
        var read = () => value.Value;
        read.Should().Throw<InvalidOperationException>().WithMessage("negative");
        reports.Errors.Should().BeEmpty("a direct read outside a settle throws to its reader");

        source.N = 4;
        names.Should().Equal("source.N", "fragile.Value");
        local.Should().Equal("Value");
        value.Value.Should().Be(4);
    }

    // ── RSTATE-008: memoization ─────────────────────────────────────────────

    [Fact]
    public void An_Activated_Computed_Evaluates_Once_For_Many_Reads_And_Again_Only_After_A_Dependency_Change()
    {
        // R3.9 (prototype: RSTATE-008)
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var unrelated = new SourceVM(hub, "unrelated");
        var reader = new ReaderVM(hub, source);
        ReactiveGraph.Activate(reader);
        reader.Log.Clear();

        for (var i = 0; i < 5; i++) reader.Twice.Should().Be(2);
        reader.Log.Should().BeEmpty();
        unrelated.N = 7;
        reader.Log.Should().BeEmpty();
        source.N = 3;
        reader.Log.Should().Equal("eval:3");
        reader.Twice.Should().Be(6);
        reader.Log.Should().Equal("eval:3");
    }

    [Fact]
    public void Activation_Evaluates_Each_Computed_Once_Also_When_An_Earlier_Baseline_Pulled_It()
    {
        // R4.1 step 3 (prototype: RSTATE-008)
        var calls = new List<string>();
        var vm = new RegisteringVM("chain", new MessageHub());
        var n = vm.ObservableState("N", 1);
        Computed<int>? low = null;
        vm.Computed("Top", () =>
        {
            calls.Add("top");
            return low!.Value + 1;
        });
        low = vm.Computed("Low", () =>
        {
            calls.Add("low");
            return n.Value;
        });

        ReactiveGraph.Activate(vm);
        calls.Should().Equal("top", "low");
    }

    [Fact]
    public void Activation_Takes_The_Baselines_Of_The_Children_Then_Of_The_Decorators_Then_Its_Own()
    {
        // R4.1 steps 2 and 3, R3.8: the cascade, children before decorators, then the view-model's baselines.
        var hub = new MessageHub();
        var log = new List<string>();
        var container = new PopulatedComposite("container", hub);
        container.Computed("Total", () =>
        {
            log.Add("container");
            return 1;
        });
        var child = new RegisteringVM("child", hub);
        child.Computed("Value", () =>
        {
            log.Add("child");
            return 1;
        });
        container.Add(child);
        _ = new LoggingDecorator(container, log);

        ReactiveGraph.Activate(container);
        log.Should().Equal("child", "decorator", "container");
    }

    [Fact]
    public void A_Computed_Registered_On_An_Activated_View_Model_Takes_Its_Baseline_At_Once()
    {
        // R4.3
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var vm = new RegisteringVM("late", hub);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();
        var calls = 0;

        var late = vm.Computed("Late", () =>
        {
            calls++;
            return source.N;
        });
        calls.Should().Be(1);
        names.Should().BeEmpty();
        late.Value.Should().Be(1);
        calls.Should().Be(1, "the baseline memoized the value");
        source.N = 2;
        names.Should().Equal("source.N", "late.Late");
    }

    // ── R4.4, R4.5, R4.6 ────────────────────────────────────────────────────

    [Fact]
    public void A_Write_Inside_A_Baseline_Throws_ReactiveWriteException_And_Leaves_An_Error_Node()
    {
        // R4.4 (prototype: rules R4.4)
        var vm = new RegisteringVM("bad", new MessageHub());
        var n = vm.ObservableState("N", 0);
        var sneaky = vm.Computed("Sneaky", () =>
        {
            n.Value = 1;
            return n.Value;
        });

        ReactiveGraph.Activate(vm);
        n.Value.Should().Be(0);
        var read = () => sneaky.Value;
        read.Should().Throw<ReactiveWriteException>();
    }

    [Fact]
    public void No_Baseline_Runs_In_A_Constructor_So_A_Subclass_Override_May_Read_A_Subclass_Field()
    {
        // R4.5 (prototype: rules R4.5)
        var vm = new SearchRouteVM(new MessageHub());
        vm.Construct();
        vm.Href.Should().Be("?path=/docs&q=open");
    }

    [Fact]
    public void A_Destructed_Activated_View_Model_Keeps_Announcing()
    {
        // R4.6: publication works from activation until Disposed.
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var reader = new ReaderVM(hub, source);
        var local = reader.LocalComputedNames();
        reader.Construct();
        reader.Destruct();
        reader.Status.Should().Be(ConstructionStatus.Destructed);
        var names = hub.HubNames();

        source.N = 5;
        names.Should().Equal("source.N", "reader.Twice");
        local.Should().Equal("Twice");

        reader.Dispose();
        source.N = 6;
        names.Should().Equal("source.N", "reader.Twice", "source.N");
    }

    // ── Trigger (c): every container path ───────────────────────────────────

    [Theory]
    [InlineData("composite", "add")]
    [InlineData("composite", "insert")]
    [InlineData("composite", "indexer")]
    [InlineData("composite", "population")]
    [InlineData("composite", "transfer")]
    [InlineData("group", "add")]
    [InlineData("group", "insert")]
    [InlineData("group", "indexer")]
    [InlineData("group", "population")]
    [InlineData("group", "transfer")]
    public void A_Child_Attached_To_An_Activated_Container_Is_Activated_Without_Being_Constructed(
        string kind, string path)
    {
        // R4.2 (c): add, insert, replacement, population and transfer.
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var container = Container(kind, "container", hub, out var populate);
        if (path == "indexer") container.Add(new RegisteringVM("anchor", hub));
        ReactiveGraph.Activate(container);
        var child = new ReaderVM(hub, source, "child");
        var previous = Container(kind, "previous", hub, out _);
        if (path == "transfer") previous.Add(child);

        switch (path)
        {
            case "add":
            case "transfer":
                container.Add(child);
                break;
            case "insert":
                container.Insert(0, child);
                break;
            case "indexer":
                container[0] = child;
                break;
            default:
                populate(child);
                break;
        }

        child.Status.Should().Be(ConstructionStatus.Destructed, "no construct trigger activated the child");
        child.IsActivated().Should().BeTrue();
        child.Log.Should().Equal("eval:1");
        var names = hub.HubNames();
        source.N = 2;
        names.Should().Equal("source.N", "child.Twice");
    }

    [Theory]
    [InlineData("composite", "add")]
    [InlineData("composite", "population")]
    [InlineData("group", "add")]
    [InlineData("group", "population")]
    public void A_Child_Committed_By_An_Attach_Whose_Publication_Throws_Is_Activated(string kind, string path)
    {
        // R4.2 (c): the child is attached once the attach commits, also when its publication fails.
        var hub = new MessageHub();
        var container = Container(kind, "container", hub, out var populate);
        ReactiveGraph.Activate(container);
        container.CollectionChanged += (_, _) => throw new InvalidOperationException("observer");
        var child = new ReaderVM(hub, new SourceVM(hub), "child");

        var attach = () =>
        {
            if (path == "add") container.Add(child);
            else populate(child);
        };
        attach.Should().Throw<InvalidOperationException>().WithMessage("observer");
        container.Contains(child).Should().BeTrue();
        child.IsActivated().Should().BeTrue();
        child.Log.Should().Equal("eval:1");
    }

    [Fact]
    public void A_Child_Attached_To_A_Container_That_Is_Not_Activated_Stays_Unactivated()
    {
        // R4.2 (c) applies to an activated container only.
        var hub = new MessageHub();
        var container = Container("composite", "container", hub, out var populate);
        var child = new ReaderVM(hub, new SourceVM(hub), "child");
        var populated = new ReaderVM(hub, child.Source, "populated");
        container.Add(child);
        populate(populated);
        child.IsActivated().Should().BeFalse();
        populated.IsActivated().Should().BeFalse();
        child.Log.Should().BeEmpty();
    }

    // ── Trigger (c) for aggregates and hierarchical nodes ──────────────────

    [Theory]
    [InlineData(1)]
    [InlineData(2)]
    [InlineData(3)]
    [InlineData(4)]
    [InlineData(5)]
    [InlineData(6)]
    public void The_Populated_Slots_Of_An_Activated_Aggregate_Are_Activated_Before_Their_Own_Construct(int arity)
    {
        // R4.2 (c): an aggregate slot replace counts as an addition.
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        var source = new SourceVM(hub);
        var log = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is ConstructionStatusChangedMessage { Status: ConstructionStatus.Constructing } status)
                log.Add($"constructing:{status.SenderName}");
        });
        SlotVM Slot(int index) => new(hub, source, $"s{index}", log);
        IComponentVM aggregate = arity switch
        {
            1 => AggregateVM1<SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Build(),
            2 => AggregateVM2<SlotVM, SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Component2(() => Slot(2)).Build(),
            3 => AggregateVM3<SlotVM, SlotVM, SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Component2(() => Slot(2)).Component3(() => Slot(3)).Build(),
            4 => AggregateVM4<SlotVM, SlotVM, SlotVM, SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Component2(() => Slot(2)).Component3(() => Slot(3))
                .Component4(() => Slot(4)).Build(),
            5 => AggregateVM5<SlotVM, SlotVM, SlotVM, SlotVM, SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Component2(() => Slot(2)).Component3(() => Slot(3))
                .Component4(() => Slot(4)).Component5(() => Slot(5)).Build(),
            _ => AggregateVM6<SlotVM, SlotVM, SlotVM, SlotVM, SlotVM, SlotVM>.Builder().Name("agg").Services(hub, dispatcher)
                .Component1(() => Slot(1)).Component2(() => Slot(2)).Component3(() => Slot(3))
                .Component4(() => Slot(4)).Component5(() => Slot(5)).Component6(() => Slot(6)).Build(),
        };

        aggregate.Construct();
        aggregate.Status.Should().Be(ConstructionStatus.Constructed);
        for (var index = 1; index <= arity; index++)
        {
            log.IndexOf($"baseline:s{index}").Should().BeGreaterThanOrEqualTo(0)
                .And.BeLessThan(log.IndexOf($"constructing:s{index}"), "the population activated slot {0}", index);
        }
        var names = hub.HubNames();
        source.N = 2;
        names.Should().HaveCount(arity + 1).And.StartWith("source.N");
    }

    [Fact]
    public void A_Child_That_Materializes_Under_An_Activated_Tree_Is_Activated_At_Once()
    {
        // R4.2 (c), R4.1 step 2: the cascade visits only materialized children.
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var root = new TreeNodeVM(1, source, hub, _ =>
            [new TreeNodeVM(2, source, hub, _ => [new TreeNodeVM(3, source, hub)])]);
        ReactiveGraph.Activate(root);
        root.IsChildrenMaterialized.Should().BeFalse("activation does not materialize a subtree");

        var child = root.Children[0];
        child.IsActivated().Should().BeTrue();
        child.IsChildrenMaterialized.Should().BeFalse();
        var names = hub.HubNames();
        source.N = 2;
        names.Should().Equal("source.N", "node1.Scaled", "node2.Scaled");
    }

    [Fact]
    public void A_Child_Added_Or_Reparented_Under_An_Activated_Node_Is_Activated()
    {
        // R4.2 (c): AddChild, and a transfer by ReparentChild.
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var root = new TreeNodeVM(1, source, hub);
        ReactiveGraph.Activate(root);
        var other = new TreeNodeVM(10, source, hub, _ => [new TreeNodeVM(11, source, hub)]);
        var moved = other.Children[0];
        moved.IsActivated().Should().BeFalse();

        var added = new TreeNodeVM(2, source, hub);
        root.AddChild(added);
        root.ReparentChild(moved);
        added.IsActivated().Should().BeTrue();
        moved.IsActivated().Should().BeTrue();
        other.IsActivated().Should().BeFalse();
    }

    [Fact]
    public void A_Baseline_That_Reads_The_Parents_Children_During_Materialization_Does_Not_Materialize_Again()
    {
        // R4.2 (c): the children cache is set before the new children are activated.
        var hub = new MessageHub();
        var factoryCalls = 0;
        List<SiblingCountVM> children = [];
        var root = new SiblingCountVM(hub, _ =>
        {
            factoryCalls++;
            return children;
        });
        children.Add(new SiblingCountVM(hub, _ => []));
        ReactiveGraph.Activate(root);

        root.Children.Should().HaveCount(1);
        factoryCalls.Should().Be(1);
        children[0].Siblings.Should().Be(1);
    }

    [Fact]
    public void The_Cascade_Over_A_Deep_Materialized_Subtree_Does_Not_Recurse_Per_Level()
    {
        // R4.1 step 2, ADR-0247 D3: an explicit stack.
        const int depth = 20_000;
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var nodes = new List<TreeNodeVM>();
        Func<TreeNodeVM, IEnumerable<TreeNodeVM>> chain = null!;
        chain = node => node.Model < depth ? [new TreeNodeVM(node.Model + 1, source, hub, chain)] : [];
        var root = new TreeNodeVM(1, source, hub, chain);
        for (var node = root; ; node = node.Children[0])
        {
            nodes.Add(node);
            if (node.Model == depth) break;
        }

        ReactiveGraph.Activate(root);
        nodes.Should().OnlyContain(node => node.IsActivated());
        nodes[^1].Children.Should().BeEmpty();
    }

    // ── The disposal starts at Dispose() ────────────────────────────────────

    [Theory]
    [InlineData("composite")]
    [InlineData("group")]
    public void A_Deferred_Container_Disposal_Releases_Later_Registrations_And_Refuses_Activation(string kind)
    {
        // R3.4, R4.3, R13.3 step 1: a Dispose() inside a membership transaction defers the rest.
        var hub = new MessageHub();
        var container = Container(kind, "container", hub, out _);
        var vm = (ComponentVMBase)container;
        int? lateValue = null;
        int? signalValue = null;
        var memoCalls = 0;
        bool? activated = null;
        ConstructionStatus? statusInside = null;
        container.CollectionChanged += (_, _) =>
        {
            container.Dispose();
            statusInside = container.Status;
            var late = vm.ObservableState("Late", 1);
            late.Value = 2;
            lateValue = late.Value;
            var signal = vm.Signal(1);
            signal.Value = 2;
            signalValue = signal.Peek();
            var memo = vm.Memo<int>(_ => ++memoCalls);
            _ = memo.Value;
            _ = memo.Value;
            ReactiveGraph.Activate(container);
            activated = vm.IsActivated();
        };

        container.Add(new RegisteringVM("child", hub));
        statusInside.Should().NotBe(ConstructionStatus.Disposed, "the transaction deferred the disposal");
        lateValue.Should().Be(1, "a registration after the disposal started is released");
        signalValue.Should().Be(1, "a signal made after the disposal started ignores writes");
        memoCalls.Should().Be(2, "a memo made after the disposal started memoizes nothing");
        activated.Should().BeFalse();
        container.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Theory]
    [InlineData("composite")]
    [InlineData("group")]
    public void An_Activated_Container_Keeps_Announcing_Until_It_Publishes_Disposed(string kind)
    {
        // R4.6, R6.2: a write is accepted and announced until Disposed, also
        // once a deferred Dispose() started the disposal.
        var hub = new MessageHub();
        var container = Container(kind, "container", hub, out _);
        var vm = (ComponentVMBase)container;
        var level = vm.ObservableState("Level", 1);
        vm.Computed("Twice", () => level.Value * 2);
        ReactiveGraph.Activate(container);
        var names = hub.HubNames();
        string[]? inside = null;
        container.CollectionChanged += (_, _) =>
        {
            container.Dispose();
            level.Value = 2;
            inside = names.Take();
        };

        container.Add(new RegisteringVM("child", hub));
        inside.Should().Equal("container.Level", "container.Twice");
        container.Status.Should().Be(ConstructionStatus.Disposed);
        level.Value = 3;
        level.Peek().Should().Be(2, "after Disposed a write is ignored");
        names.Should().BeEmpty();
    }

    [Fact]
    public void A_Registration_During_The_Dispose_Cascade_Before_Disposed_Is_Released()
    {
        // R3.4, R13.3 step 1: the slots are disposed before the aggregate publishes Disposed.
        var hub = new MessageHub();
        var dispatcher = new TestDispatcher();
        AggregateVM1<CallbackVM>? aggregate = null;
        int? lateValue = null;
        ConstructionStatus? statusInside = null;
        aggregate = AggregateVM1<CallbackVM>.Builder().Name("agg").Services(hub, dispatcher)
            .Component1(() => new CallbackVM(hub, () =>
            {
                statusInside = aggregate!.Status;
                var late = aggregate.ObservableState("Late", 1);
                late.Value = 2;
                lateValue = late.Value;
            }))
            .Build();
        aggregate.Construct();

        aggregate.Dispose();
        statusInside.Should().Be(ConstructionStatus.Constructed);
        lateValue.Should().Be(1);
    }

    // ── Test view-models ────────────────────────────────────────────────────

    private static IVmCollection<IComponentVM> Container(
        string kind, string name, IMessageHub hub, out Action<IComponentVM> populate)
    {
        if (kind == "composite")
        {
            var composite = new PopulatedComposite(name, hub);
            populate = child => composite.Populate(child);
            return composite;
        }
        var group = new PopulatedGroup(name, hub);
        populate = child => group.Populate(child);
        return group;
    }

    private class RouteVM : RegisteringVM
    {
        private readonly State<string> _path;
        private readonly Computed<string> _href;

        protected RouteVM(string name, IMessageHub hub) : base(name, hub)
        {
            _path = ObservableState("Path", "/docs");
            _href = Computed(nameof(Href), BuildHref);
        }

        public string Href => _href.Value;

        protected virtual string BuildHref() => $"?path={_path.Value}";
    }

    private sealed class SearchRouteVM : RouteVM
    {
        private readonly Filter _filter;

        internal SearchRouteVM(IMessageHub hub) : base("search", hub) => _filter = new Filter("open");

        protected override string BuildHref() => $"{base.BuildHref()}&q={_filter.Term}";

        private sealed record Filter(string Term);
    }

    private sealed class SlotVM : RegisteringVM
    {
        internal SlotVM(IMessageHub hub, SourceVM source, string name, List<string> log) : base(name, hub)
            => Computed("Value", () =>
            {
                log.Add($"baseline:{name}");
                return source.N;
            });
    }

    private sealed class LoggingDecorator : ForwardingCompositeVM<IComponentVM>
    {
        internal LoggingDecorator(ICompositeVM<IComponentVM> wrapped, List<string> log) : base(wrapped)
            => Computed("Decorated", () =>
            {
                log.Add("decorator");
                return 1;
            });
    }

    private sealed class SiblingCountVM : HierarchicalVM<int, SiblingCountVM>
    {
        private readonly Computed<int> _siblings;

        internal SiblingCountVM(IMessageHub hub, Func<SiblingCountVM, IEnumerable<SiblingCountVM>> children)
            : base(0, children, hub, new TestDispatcher())
            => _siblings = Computed(nameof(Siblings), () => HierarchicalParent?.Children.Count ?? 0);

        public override ViewModelType Type => ViewModelType.Component;

        public int Siblings => _siblings.Value;
    }

    private sealed class CallbackVM(IMessageHub hub, Action onDispose) : RegisteringVM("slot", hub)
    {
        protected override void OnDispose()
        {
            onDispose();
            base.OnDispose();
        }
    }
}
