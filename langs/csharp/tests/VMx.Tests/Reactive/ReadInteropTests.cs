using System.ComponentModel;
using System.Windows.Input;
using FluentAssertions;
using VMx.Aggregates;
using VMx.Capabilities;
using VMx.Collections;
using VMx.Commands;
using VMx.Components;
using VMx.Composites;
using VMx.Dialogs;
using VMx.Forms;
using VMx.Hierarchical;
using VMx.Lifecycle;
using VMx.Properties;
using VMx.Reactive;
using VMx.Services;
using VMx.State;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// <c>ReactiveGraph.Read</c> and the announcement nodes (R15.3, R15.4,
/// proposal §6 question 1) over a view-model or a library object. The
/// decorator cases are in <see cref="ReadDecoratorTests"/>.
/// </summary>
[Collection("Reactive")]
public sealed class ReadInteropTests : NativeTrackingTests
{
    /// <summary>A view-model that can register <c>Count</c> late.</summary>
    private sealed class LateVM(IMessageHub hub, string name = "late") : RegisteringVM(name, hub)
    {
        private State<int>? _count;

        public int Count => _count?.Value ?? 0;

        internal void Register(int initial) => _count = ObservableState(nameof(Count), initial);

        internal void Set(int value) => _count!.Value = value;

        internal void Ping() => NotifyPropertyChanged("Ping");
    }

    private static Watch<int> Follow(IMessageHub hub, LegacyVM legacy, string name = "reader")
        => new(hub, () => ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count), name);

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Each_Emission_Of_The_Name_Bumps_The_Node_Once_And_Another_Name_Does_Not(bool nativeTracking)
    {
        // R15.3: announcement nodes need no switch.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var reader = Follow(hub, legacy);
        reader.Sources().Should().Equal("Announcement Count");

        legacy.Bump();
        legacy.BumpLocally();
        reader.Announced.Should().Equal(1, 2);
        legacy.Notify("Other");
        reader.Evaluations.Should().Be(3);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Name_That_The_Source_Registers_Later_Is_Followed_From_The_Graphs_First_Announcement(bool nativeTracking)
    {
        // R15.3, R15.4, proposal §6 question 1.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var late = new LateVM(hub);
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(late, nameof(late.Count), () => late.Count), "reader");
        reader.Sources().Should().Equal("Announcement Count");
        var seen = new List<int>();
        hub.OnHub(late, nameof(late.Count), () => seen.Add(reader.Value));

        late.Register(1);
        reader.Evaluations.Should().Be(1, "the registration announces nothing");
        late.Set(2);
        reader.Announced.Should().Equal(2);
        seen.Should().Equal(2);
        reader.Sources().Should().Equal("State Count");
        late.Set(3);
        reader.Announced.Should().Equal(2, 3);
        reader.Evaluations.Should().Be(3);
    }

    [Fact]
    public void The_Graphs_Announcement_That_A_Flush_Delivers_Inside_An_Evaluation_Still_Reaches_The_Node()
    {
        // R15.3, R9.8: the graph changed the value, so the commit is deferred, not dropped.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var late = new LateVM(hub);
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(late, nameof(late.Count), () => late.Count), "reader");
        late.Register(0);
        var pinging = new Watch<int>(hub, () =>
        {
            late.Ping(); // a direct send: it flushes the queued announcement of `late`
            return 0;
        }, "pinging");
        var trigger = new SourceVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            late.Set(2); // queued: a drain is active
            pinging.Invalidate(nameof(pinging.Value));
            _ = pinging.Value;
        });

        trigger.N++;
        reader.Value.Should().Be(2);
        reader.Announced.Should().Equal(2);
        reports.Errors.Should().AllBeOfType<ReactiveWriteException>();
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void An_Emission_That_A_Frame_Follows_Holds_The_Drain(bool nativeTracking)
    {
        // R15.2: a hand-written send, a local raise and the graph's announcement of a name that the
        // source registered later. The reader is announced after both channels of the source.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var late = new LateVM(hub);
        _ = new Watch<int>(hub, () =>
            ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count) +
            ReactiveGraph.Read(late, nameof(late.Count), () => late.Count), "reader");
        var other = new SourceVM(hub, "other");
        var log = hub.Log();
        hub.OnHub(legacy, nameof(legacy.Count), () => other.N++);
        hub.OnHub(late, nameof(late.Count), () => other.N++);
        legacy.PropertyChanged += (_, _) => log.Add("local");
        late.PropertyChanged += (_, _) => log.Add("local");

        legacy.Bump();
        log.Take().Should().Equal("legacy.Count", "local", "other.N", "reader.Value");
        legacy.BumpLocally();
        log.Take().Should().Equal("local", "reader.Value");
        late.Register(0);
        late.Set(1);
        log.Take().Should().Equal("late.Count", "local", "other.N", "reader.Value");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Null_Or_An_Empty_Name_Is_Sent_As_Before_And_Follows_Nothing(bool nativeTracking)
    {
        // R15.3: every emission of the name, and only of the name.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var reader = Follow(hub, legacy);
        var names = new List<string?>();
        legacy.PropertyChanged += (_, args) => names.Add(args.PropertyName);

        legacy.Notify(null!);
        legacy.Notify("");
        names.Should().Equal(null, "");
        reader.Evaluations.Should().Be(1);
    }

    [Fact]
    public void The_Owner_Of_A_Node_Follows_Its_Source_And_The_Hub_Of_The_Source()
    {
        // R19.11: the first node that a write commits names the owner whose hub switches the drain
        // bound. R6.2: a commit of a disposed owner's node is skipped.
        ReactiveGraph.DevelopmentDiagnostics = null;
        foreach (var on in new[] { true, false })
        {
            var hub = new MessageHub(on);
            var legacy = new LegacyVM(hub);
            _ = Follow(hub, legacy);
            var owner = AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count))!.Owner!;
            owner.DevelopmentDiagnostics.Should().Be(on);
            owner.Label.Should().Be("LegacyVM(legacy)");
            owner.Target.Should().BeSameAs(legacy);
            owner.Disposing.Should().BeFalse();
            legacy.Dispose();
            owner.Disposing.Should().BeTrue();
        }
    }

    [Fact]
    public void Read_Activates_Nothing_And_Records_Nothing_Outside_A_Frame()
    {
        // R15.3.
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        legacy.Bump();

        ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count).Should().Be(1);
        AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count)).Should().BeNull();
        Follow(hub, legacy).Value.Should().Be(1);
        AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count)).Should().NotBeNull();
        legacy.IsActivated().Should().BeFalse();
    }

    [Fact]
    public void The_Name_Is_Followed_Also_When_Its_Getter_Throws()
    {
        // R16.1.
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(legacy, nameof(legacy.Count),
            () => legacy.Count == 0 ? throw new InvalidOperationException("no count yet") : legacy.Count));
        ThrownBy(() => _ = reader.Value).Should().BeOfType<InvalidOperationException>();

        legacy.Bump();
        reader.Announced.Should().Equal(1);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Helper_Call_Inside_An_Evaluation_Bumps_No_Node_And_Is_Reported(bool nativeTracking)
    {
        // R16.7: so a getter that notifies runs once. The cap ends the test when it would run without end.
        ReactiveGraph.NativeTracking = nativeTracking;
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var runs = 0;
        var reader = new Watch<int>(hub, () =>
        {
            var count = ReactiveGraph.Read(legacy, nameof(legacy.Count), () => legacy.Count);
            if (runs++ < 20) legacy.Notify(nameof(legacy.Count));
            return count;
        });

        reader.Evaluations.Should().Be(1);
        reader.Value.Should().Be(0);
        reader.Evaluations.Should().Be(1);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
    }

    [Fact]
    public void A_Registered_Computed_Is_Followed_Whatever_The_Getter_Reads_And_Called_Once_Before_Its_Activation()
    {
        // R15.3, R3.10.
        var hub = new MessageHub();
        var pair = new PairVM(hub);
        var sleeping = new Watch<string>(hub, () => ReactiveGraph.Read(pair, nameof(pair.Label), () => pair.Label), "sleeping");
        pair.Calls.Should().Be(1, "a computed that is not activated is a plain call");
        sleeping.Sources().Should().Equal("Invalidation Label:invalidate", "State B", "State A");

        ReactiveGraph.Activate(pair);
        var copy = "copy";
        var copied = new Watch<string>(hub, () => ReactiveGraph.Read(pair, nameof(pair.Label), () => copy), "copied");
        copied.Sources().Should().Equal("Computed Label");
        pair.Calls = 0;
        copy = "changed";
        pair.A = 2;
        copied.Announced.Should().Equal("changed");
        pair.Calls.Should().Be(1);
    }

    [Fact]
    public void A_Hand_Written_Send_Of_A_Native_Name_Is_Followed_Through_The_Native_Node()
    {
        // R15.1, R15.3: also when the getter does not read the library's property.
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var current = false;
        var reader = new Watch<bool>(hub, () => ReactiveGraph.Read(legacy, nameof(legacy.IsCurrent), () => current));
        reader.Sources().Should().Equal("Native IsCurrent");

        current = true;
        legacy.Notify(nameof(legacy.IsCurrent));
        reader.Announced.Should().Equal(true);

        // Also a name that reads the node of another property.
        var tree = new NotifyingNode(hub);
        var leaf = false;
        var isLeaf = new Watch<bool>(hub, () => ReactiveGraph.Read(tree, nameof(tree.IsLeaf), () => leaf), "isLeaf");
        leaf = true;
        tree.Notify(nameof(tree.IsLeaf));
        isLeaf.Announced.Should().Equal(true);
    }

    private sealed class NotifyingNode(IMessageHub hub)
        : HierarchicalVM<string, NotifyingNode>("tree", _ => [], hub, new TestDispatcher(), "tree")
    {
        public override ViewModelType Type => ViewModelType.Component;

        internal void Notify(string name) => NotifyPropertyChanged(name);
    }

    [Fact]
    public void Every_Native_Name_Of_A_View_Model_Class_Is_Read_Through_Its_Node()
    {
        // R15.1, R15.3.
        var hub = new MessageHub();
        var tree = new Node(hub, "tree");
        var rows = new (IComponentVM Source, string[] Names, string[] Nodes)[]
        {
            (Row(hub, "row"), ["Status", "IsConstructed", "IsCurrent"], ["Status", "IsConstructed", "IsCurrent"]),
            (new LabelVM(hub), ["Model", "ModeledHint"], ["Model", "ModeledHint"]),
            (ReadonlyComponentVM<int>.Builder().Name("fixed").Services(hub, new TestDispatcher()).Model(1).Build(),
                ["Model", "ModeledHint"], ["Model", "ModeledHint"]),
            (List(hub), ["Current", "Count"], ["Current", "Count"]),
            (Group(hub), ["Count"], ["Count"]),
            (tree, ["HierarchicalParent", "IsRoot", "IsFirst", "IsLast", "Children", "IsLeaf", "Path", "Depth"],
                ["HierarchicalParent", "HierarchicalParent", "HierarchicalParent", "HierarchicalParent", "Children", "Children", "Path", "Path"]),
            (AggregateVM2<ComponentVM, ComponentVM>.Builder().Name("two").Services(hub, new TestDispatcher())
                .Component1(() => Row(hub, "one")).Component2(() => Row(hub, "two")).Build(),
                ["Component1", "Component2"], ["Component1", "Component2"]),
            (new AsyncResourceVM<int>("query", _ => Task.FromResult(1), hub, new TestDispatcher()), ["State"], ["State"]),
        };
        foreach (var (source, names, nodes) in rows)
        {
            for (var i = 0; i < names.Length; i++)
            {
                var name = names[i];
                // A name that reads another property's node also has one of its own, for a hand-written send.
                new Watch<int>(hub, () => ReactiveGraph.Read(source, name, () => 0)).Sources()
                    .Should().Equal(new[] { nodes[i], name }.Distinct().Select(node => $"Native {node}"), $"{source.Name}.{name}");
            }
        }
        // A slot that the aggregate does not have, and a name that it does not announce natively.
        new Watch<int>(hub, () => ReactiveGraph.Read(rows[6].Source, "Component3", () => 0)).Sources()
            .Should().Equal("Announcement Component3");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Every_Native_Name_Of_A_Library_Object_Is_Read_And_Another_Name_Is_A_Usage_Error(bool nativeTracking)
    {
        // R15.3, §4.7: the error is raised inside and outside a frame, with the switch on and off.
        ReactiveGraph.NativeTracking = nativeTracking;
        var map = new ObservableDictionary<string, int, string>();
        var rows = new (object Source, string[] Names)[]
        {
            (new ExpandableState(), ["IsExpanded"]),
            (new DiscriminatorVM<string>("a"), ["ActiveKey", "ModalDepth"]),
            (new FormVM<string>("a", _ => Task.CompletedTask, snapshotter: model => model),
                ["Model", "Snapshot", "IsDirty", "Errors", "IsValid", "IsApproving"]),
            (DerivedProperty.From(System.Reactive.Linq.Observable.Return(1), n => n), ["Value"]),
            (new SearchableState<string>(() => [], (_, _) => true), ["SearchTerm"]),
            (new PagedComposition<string>([]), ["PageSize", "CurrentPageIndex", "PageCount", "IsPagingEnabled", "Items", "Count"]),
            (new TokenPagedComposition<string, string>(_ => Task.FromResult(new TokenPage<string, string>([], null))),
                ["Items", "CurrentToken", "HasMore"]),
            (new ServicedObservableCollection<string>(), ["Count", "Item[]"]),
            (new KeyedServicedObservableCollection<string, string>(item => item), ["Count", "Item[]"]),
            (new ObservableList<string>(), ["Count"]),
            (map, ["Count", "Keys1", "Keys2"]),
            (map.Keys1, ["Count"]),
            (new SelectionSet<string>(), ["Items", "Count"]),
            (new ChangeSet<string>(), ["Count", "IsEmpty"]),
            (new ChoiceState<string>(["a", "b"]), ["Current", "Options"]),
            (AsyncRelayCommand.Builder().Build(), ["IsExecuting"]),
            (new FilteredCompositeVM<ComponentVM>(List(new MessageHub())), ["Visible", "VisibleCount", "Current"]),
            (new TreeSelection<string, Node>(new Node(new MessageHub(), "root")), ["Current"]),
            (new ModalVM<string>("cancelled"), ["IsDismissed", "Result"]),
        };
        var hub = new MessageHub();
        foreach (var (source, names) in rows)
        {
            foreach (var name in names)
            {
                var because = $"{source.GetType().Name}.{name}";
                ReactiveGraph.Read(source, name, () => 1).Should().Be(1, because);
                var reader = new Watch<int>(hub, () => ReactiveGraph.Read(source, name, () => 1));
                reader.Value.Should().Be(1, because);
                reader.Sources().Length.Should().Be(!nativeTracking ? 0 : name == "IsDirty" ? 2 : 1, because);
            }
            Refused(source, "Absent");
        }
        Refused(new object(), "Count");
        Refused("text", "Length");

        void Refused(object source, string name)
        {
            ThrownBy(() => ReactiveGraph.Read(source, name, () => 1)).Should().BeOfType<ArgumentException>();
            var reader = new Watch<int>(hub, () => ReactiveGraph.Read(source, name, () => 1));
            ThrownBy(() => _ = reader.Value).Should().BeOfType<ArgumentException>();
        }
    }

    [Fact]
    public void Read_Tracks_The_Count_Of_A_Serviced_Collection_That_Is_Read_Through_Its_Concrete_Type()
    {
        // R15.1: the workaround for a read that is not tracked (#2168).
        var items = new ServicedObservableCollection<string>();
        var count = new Watch<int>(new MessageHub(), () => ReactiveGraph.Read(items, nameof(items.Count), () => items.Count));

        items.Add("a");
        count.Announced.Should().Equal(1);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Disposed_Source_Keeps_No_Node_And_A_Read_Records_Nothing(bool nativeTracking)
    {
        // R15.3, R5.6.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        legacy.Bump();
        var reader = Follow(hub, legacy);

        legacy.Dispose();
        AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count)).Should().BeNull();
        legacy.Bump();
        reader.Announced.Should().BeEmpty();
        reader.Invalidate(nameof(reader.Value));
        reader.Value.Should().Be(2, "the getter still answers");
        reader.Sources().Should().BeEmpty();
        AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count)).Should().BeNull();

        // A registered computed that was never activated is a plain call then too.
        var pair = new PairVM(hub);
        pair.Dispose();
        _ = new Watch<string>(hub, () => ReactiveGraph.Read(pair, nameof(pair.Label), () => pair.Label));
        pair.Calls.Should().Be(1);
    }

    [Fact]
    public void A_Source_That_A_Hub_Observer_Disposes_Inside_The_Helper_Pair_Is_Announced_Once_And_Released()
    {
        // R15.2, R15.3.
        var hub = new MessageHub();
        var legacy = new LegacyVM(hub);
        var reader = Follow(hub, legacy);
        hub.OnHub(legacy, nameof(legacy.Count), legacy.Dispose);

        legacy.Bump();
        reader.Announced.Should().Equal(1);
        reader.Sources().Should().BeEmpty();
        AnnouncementNodes.Find(legacy, legacy, nameof(legacy.Count)).Should().BeNull();
    }

    [Fact]
    public void A_View_Model_That_Is_No_VMx_Class_Is_Followed_Through_Its_Event()
    {
        // R15.3: "when source is an IComponentVM". Its status is user code, which the reader does not depend on.
        var hub = new MessageHub();
        var status = new SourceVM(hub, "status");
        var foreign = new ForeignVM(hub, () => _ = status.N);
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(foreign, nameof(foreign.Count), () => foreign.Count), "reader");
        reader.Sources().Should().Equal("Announcement Count");

        foreign.Set(1, nameof(foreign.Count));
        foreign.Set(2, "Other");
        reader.Announced.Should().Equal(1);
        foreign.Set(3, null);
        reader.Announced.Should().Equal(1);

        // R16.10, R16.7: a failing observer of the reader does not reach the raise, and an emission
        // inside an evaluation bumps nothing and is reported.
        using var reports = new StreamFedReports();
        var fails = true;
        reader.PropertyChanged += (_, _) =>
        {
            if (fails) throw new InvalidOperationException("observer failed");
        };
        foreign.Set(4, nameof(foreign.Count));
        reports.Messages.Should().Equal("observer failed");
        fails = false;
        var evaluations = reader.Evaluations;
        _ = new Watch<int>(hub, () =>
        {
            foreign.Set(5, nameof(foreign.Count));
            return 0;
        }, "emitting");
        reader.Evaluations.Should().Be(evaluations);
        reports.Errors[^1].Should().BeOfType<ReactiveWriteException>();

        foreign.Status = ConstructionStatus.Disposed;
        reader.Invalidate(nameof(reader.Value));
        reader.Value.Should().Be(5);
        reader.Sources().Should().BeEmpty();
    }

    [Fact]
    public void A_View_Model_Whose_Event_Refuses_A_Handler_Once_Is_Followed_By_The_Next_Read()
    {
        // R15.3.
        var hub = new MessageHub();
        var foreign = new ForeignVM(hub, () => { }) { RefusesHandlers = true };
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(foreign, nameof(foreign.Count), () => foreign.Count));
        ThrownBy(() => _ = reader.Value).Should().BeOfType<InvalidOperationException>();

        foreign.RefusesHandlers = false;
        reader.Value.Should().Be(0);
        foreign.Set(1, nameof(foreign.Count));
        reader.Value.Should().Be(1);
    }

    /// <summary>A hand-written <see cref="IComponentVM"/>.</summary>
    private sealed class ForeignVM(IMessageHub hub, Action onStatusRead) : IComponentVM
    {
        private ConstructionStatus _status = ConstructionStatus.Destructed;

        private PropertyChangedEventHandler? _handlers;

        internal bool RefusesHandlers { get; set; }

        public event PropertyChangedEventHandler? PropertyChanged
        {
            add
            {
                if (RefusesHandlers) throw new InvalidOperationException("no handler now");
                _handlers += value;
            }
            remove => _handlers -= value;
        }

        public int Count { get; private set; }

        internal void Set(int count, string? announced)
        {
            Count = count;
            _handlers?.Invoke(this, new PropertyChangedEventArgs(announced));
        }

        public ConstructionStatus Status
        {
            get
            {
                onStatusRead();
                return _status;
            }
            internal set => _status = value;
        }

        public string Name => "foreign";
        public string Hint => "";
        public ViewModelType Type => ViewModelType.Component;
        public bool IsCurrent => false;
        public bool IsConstructed => false;
        public IMessageHub Hub => hub;
        public ICommand SelectCommand => throw new NotSupportedException();
        public ICommand DeselectCommand => throw new NotSupportedException();
        public ICommand SelectNextCommand => throw new NotSupportedException();
        public ICommand SelectPreviousCommand => throw new NotSupportedException();
        public ICommand ReconstructCommand => throw new NotSupportedException();
        public bool CanConstruct() => false;
        public void Construct() => throw new NotSupportedException();
        public Task ConstructAsync() => throw new NotSupportedException();
        public bool CanDestruct() => false;
        public void Destruct() => throw new NotSupportedException();
        public Task DestructAsync() => throw new NotSupportedException();
        public bool CanReconstruct() => false;
        public void Reconstruct() => throw new NotSupportedException();
        public Task ReconstructAsync() => throw new NotSupportedException();
        public bool CanSelect() => false;
        public void Select() => throw new NotSupportedException();
        public bool CanDeselect() => false;
        public void Deselect() => throw new NotSupportedException();
        public void Dispose()
        {
        }
    }
}
