using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;
using static VMx.Tests.Reactive.NativeSupport;

namespace VMx.Tests.Reactive;

/// <summary>
/// <c>ReactiveGraph.Read</c> through forwarding decorators (R15.3, R3.8). A
/// read records the announcement node of each decorator layer and the node of
/// the wrapped view-model, down to the first layer that registered the name.
/// Several readers return an array: it is a new value at each evaluation, so
/// an evaluation without a cause is announced, and a change that reached the
/// reader twice is announced twice. The first group runs with native tracking
/// on and off.
/// </summary>
[Collection("Reactive")]
public sealed class ReadDecoratorTests : NativeTrackingTests
{
    /// <summary>A decorator that can register <c>Count</c> and <c>Total</c> late, and passes <c>Count</c> on until then.</summary>
    private sealed class LateDecorator(IComponentVM<int> wrapped, Func<int> below) : ForwardingComponentVM<int>(wrapped)
    {
        private State<int>? _count;
        private Computed<int>? _total;

        internal int Factor { get; set; } = 2;

        public int Count => _count?.Value ?? below();

        public int Total => _total?.Value ?? below();

        internal void RegisterCount(int initial) => _count = ObservableState(nameof(Count), initial);

        internal void RegisterTotal() => _total = Computed(nameof(Total), () => Factor);

        internal void Set(int count) => _count!.Value = count;

        internal void Recompute() => Invalidate(nameof(Total));
    }

    /// <summary>A modeled composite: <c>Count</c> is a native node of a view-model that a decorator can wrap.</summary>
    private sealed class RowsVM(IMessageHub hub)
        : CompositeVMBase<ComponentVM>("rows", hub, new TestDispatcher()), IComponentVM<int>
    {
        public int Model { get; set; }

        public string ModeledHint => "";

        public void RepublishModel()
        {
        }
    }

    /// <summary>A decorator with a computed over the property of the same name below it; its value is new at each evaluation.</summary>
    private sealed class SameName : ForwardingComponentVM<int>
    {
        private readonly Computed<int[]> _value;
        private readonly string _name;

        internal SameName(IComponentVM<int> below, string name, Func<int> read) : base(below)
        {
            _name = name;
            _value = Computed(name, () =>
            {
                Evaluations++;
                return new[] { ReactiveGraph.Read(below, name, read) };
            });
        }

        internal int Evaluations { get; set; }

        internal int[] Value => _value.Value;

        internal void Send() => NotifyPropertyChanged(_name);
    }

    private static Watch<string[]> Labels(IMessageHub hub, IComponentVM source, Func<string> get, string name = "reader")
        => new(hub, () => [ReactiveGraph.Read(source, "Label", get)], name);

    private static LabelVM Inner(IMessageHub hub, bool registered) => registered ? new RegisteredLabelVM(hub) : new LabelVM(hub);

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void Another_Decorator_That_Registers_The_Name_Announces_Nothing_To_A_Reader(bool nativeTracking)
    {
        // R15.3: 100 unrelated decorators, also when the reader's own observer makes one.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var decorator = new LabelDecorator(inner);
        var reader = Labels(hub, decorator, () => decorator.Label);

        for (var i = 0; i < 100; i++) _ = new RegisteredLabelDecorator(inner);
        reader.Evaluations.Should().Be(1);

        var made = 0;
        reader.PropertyChanged += (_, _) =>
        {
            if (made++ < 20) _ = new RegisteredLabelDecorator(inner);
        };
        decorator.Rename("mine");
        made.Should().Be(1, "an observer that makes one runs once per change");
    }

    [Theory]
    [InlineData(true, true)]
    [InlineData(true, false)]
    [InlineData(false, true)]
    [InlineData(false, false)]
    public void A_Name_That_A_Decorator_Overrides_And_Sends_By_Hand_Is_Followed(bool nativeTracking, bool registered)
    {
        // R15.3: whether the wrapped view-model registers the name or sends it by hand.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = Inner(hub, registered);
        var decorator = new LabelDecorator(inner);
        var reader = Labels(hub, decorator, () => decorator.Label);
        reader.Sources().Should().Equal("Announcement Label", registered ? "State Label" : "Announcement Label");

        decorator.Rename("mine");
        decorator.RenameLocally("mine too");
        reader.Announced.Select(value => value[0]).Should().Equal("mine", "mine too");
        // A decorator can pass the property on, so a change below it reaches the reader too.
        inner.Rename("changed");
        reader.Announced.Should().HaveCount(3);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void What_A_Decorator_Sends_Reaches_No_Reader_Of_The_Wrapped_View_Model_Or_Of_A_Sibling(bool nativeTracking)
    {
        // R15.3: the emission is the decorator's; the wrapped property did not change.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var decorator = new LabelDecorator(inner);
        var sibling = new LabelDecorator(inner);
        var direct = Labels(hub, inner, () => inner.Label, "direct");
        var own = Labels(hub, decorator, () => decorator.Label, "own");
        var other = Labels(hub, sibling, () => sibling.Label, "other");
        int[] Counts() => [direct.Announced.Count, own.Announced.Count, other.Announced.Count];

        decorator.Rename("mine");
        Counts().Should().Equal(0, 1, 0);
        inner.Rename("changed");
        Counts().Should().Equal(1, 2, 1);
        // What an observer of the decorator's send makes the view-model send is the view-model's own.
        var once = true;
        inner.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != nameof(inner.Label) || !once) return;
            once = false;
            inner.Rename("changed again");
        };
        decorator.Rename("mine again");
        direct.Announced.Select(value => value[0]).Should().Equal("changed", "changed again");
    }

    [Theory]
    [InlineData(true, true)]
    [InlineData(true, false)]
    [InlineData(false, true)]
    [InlineData(false, false)]
    public void Each_Layer_Of_Two_Stacked_Decorators_Is_Followed_And_Each_Change_Is_Announced_Once(bool nativeTracking, bool registered)
    {
        // R15.3.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = Inner(hub, registered);
        var middle = new LabelDecorator(inner);
        var outer = new LabelDecorator(middle);
        var top = Labels(hub, outer, () => outer.Label, "top");
        var below = Labels(hub, middle, () => middle.Label, "below");
        int[] Counts() => [top.Announced.Count, below.Announced.Count];

        outer.Rename("outer");
        Counts().Should().Equal(1, 0);
        middle.Rename("middle");
        Counts().Should().Equal(2, 1);
        inner.Rename("changed");
        Counts().Should().Equal(3, 2);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void The_First_Layer_That_Registered_The_Name_Ends_The_Walk(bool nativeTracking)
    {
        // R15.3.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var middle = new RegisteredLabelDecorator(inner);
        var outer = new LabelDecorator(middle);
        var reader = Labels(hub, outer, () => outer.Label);
        reader.Sources().Should().Equal("Announcement Label", "State Label");

        middle.Label = "changed";
        reader.Announced.Should().ContainSingle();
        inner.Rename("below");
        reader.Announced.Should().ContainSingle();
        outer.Rename("outer");
        reader.Announced.Should().HaveCount(2);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Later_Registration_Is_Followed_At_The_Decorator_And_Through_One_Above_It(bool nativeTracking)
    {
        // Proposal §6 question 1: the registration evaluates the readers of the decorator again, and
        // they then read the registered node. The getter returns the state only once the decorator has
        // stored it, so the first announced value is that of the first write.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var late = new LateDecorator(inner, () => 0);
        var sibling = new LateDecorator(inner, () => 0);
        var outer = new LateDecorator(late, () => late.Count);
        var reader = new Watch<int>(hub, () => ReactiveGraph.Read(late, "Count", () => late.Count), "reader");
        var nested = new Watch<int>(hub, () => ReactiveGraph.Read(outer, "Count", () => outer.Count), "nested");
        var other = new Watch<int>(hub, () => ReactiveGraph.Read(sibling, "Count", () => sibling.Count), "other");

        late.RegisterCount(1);
        reader.Sources().Should().Equal("State Count");
        nested.Sources().Should().Equal("Announcement Count", "State Count");
        late.Set(2);
        reader.Announced.Should().Equal(2);
        nested.Announced.Should().Equal(2);
        other.Evaluations.Should().Be(1);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Later_Computed_Is_Followed_Before_And_After_Its_Activation(bool nativeTracking)
    {
        // Proposal §6 question 1, R3.10: a computed that is not activated announces nothing, but its reader follows it.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var late = new LateDecorator(new LabelVM(hub), () => 1);
        var total = new Watch<int>(hub, () => ReactiveGraph.Read(late, "Total", () => late.Total), "total");

        late.RegisterTotal();
        late.Factor = 4;
        late.Recompute();
        ReactiveGraph.Activate(late);
        late.Factor = 5;
        late.Recompute();
        total.Announced.Should().Equal(4, 5);
    }

    [Fact]
    public void A_Later_Registration_Stands_When_The_Drain_That_It_Starts_Fails()
    {
        // R3.13, R16.10.
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var late = new LateDecorator(new LabelVM(hub), () => 0);
        var reader = new Watch<int[]>(hub, () => [ReactiveGraph.Read(late, "Count", () => late.Count)]);
        var fails = true;
        reader.PropertyChanged += (_, _) =>
        {
            if (fails) throw new InvalidOperationException("observer failed");
        };

        late.RegisterCount(1);
        reports.Messages.Should().Equal("observer failed");
        fails = false;
        late.Set(2);
        reader.Announced.Should().HaveCount(2);
        reader.Value.Should().Equal(2);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Computed_Over_The_Hand_Sent_Property_Of_The_Same_Name_Below_It_Does_Not_Follow_Itself(bool between)
    {
        // R15.3: the decorator's announcement bumps no node of what it wraps, also with a decorator between.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        IComponentVM<int> below = between ? new LabelDecorator(inner) : inner;
        var length = 5;
        var decorator = new SameName(below, "Label", () => length);
        ReactiveGraph.Activate(decorator);
        decorator.Evaluations = 0;

        length = 7;
        inner.Rename("changed");
        decorator.Value.Should().Equal(7);
        decorator.Evaluations.Should().Be(1);
        // Its own hand-written send changes nothing below it either.
        decorator.Send();
        _ = decorator.Value;
        decorator.Evaluations.Should().Be(1);
    }

    [Fact]
    public void A_Computed_Over_The_Native_Property_Of_The_Same_Name_Below_It_Does_Not_Follow_Itself()
    {
        // R15.1, R15.3: its hand-written send commits the native node, and the announcement ends there.
        ReactiveGraph.DevelopmentDiagnostics = true;
        var hub = new MessageHub();
        var rows = new RowsVM(hub);
        var decorator = new SameName(rows, "Count", () => rows.Count);
        ReactiveGraph.Activate(decorator);
        decorator.Evaluations = 0;

        rows.Add(Row(hub, "row"));
        decorator.Value.Should().Equal(1);
        decorator.Evaluations.Should().Be(1);
        decorator.Send();
        _ = decorator.Value;
        decorator.Evaluations.Should().Be(2);
    }

    [Fact]
    public void A_Decorators_Own_Send_Of_A_Native_Name_Also_Commits_The_Native_Node()
    {
        // R15.1: so a frame that reads the property directly on the decorator follows it, and it is one write.
        var hub = new MessageHub();
        var rows = new RowsVM(hub);
        var decorator = new LabelDecorator(rows);
        var direct = new Watch<int[]>(hub, () => [rows.Count], "direct");
        var both = new Watch<int[]>(hub, () => [rows.Count, ReactiveGraph.Read(decorator, "Count", () => rows.Count)], "both");

        decorator.Notify("Count");
        direct.Announced.Should().ContainSingle();
        both.Announced.Should().ContainSingle();
        both.Evaluations.Should().Be(2);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Decorators_Send_Inside_An_Evaluation_Bumps_No_Node_And_Is_Reported(bool nativeTracking)
    {
        // R16.7. The cap ends the test when the getter would run without end.
        ReactiveGraph.NativeTracking = nativeTracking;
        using var reports = new StreamFedReports();
        var hub = new MessageHub();
        var decorator = new LabelDecorator(new LabelVM(hub));
        var runs = 0;
        var reader = new Watch<string>(hub, () =>
        {
            var label = ReactiveGraph.Read(decorator, "Label", () => decorator.Label);
            if (runs++ < 20) decorator.RenameLocally(label);
            return label;
        });

        reader.Value.Should().Be("plain");
        reader.Evaluations.Should().Be(1);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveWriteException>();
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Failing_Computed_Below_A_Decorator_Does_Not_Fail_The_Read_Of_A_Name_That_The_Decorator_Overrides(bool nativeTracking)
    {
        // R15.3, R16.1.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new FailingLabelVM(hub);
        ReactiveGraph.Activate(inner);
        var decorator = new LabelDecorator(inner);
        var reader = Labels(hub, decorator, () => decorator.Label);
        reader.Value.Should().Equal("plain");

        inner.Recover("inner");
        reader.Announced.Should().ContainSingle();
    }

    private sealed class FailingLabelVM : LabelVM
    {
        private readonly Computed<string> _label;
        private string? _text;

        internal FailingLabelVM(IMessageHub hub) : base(hub)
            => _label = Computed(nameof(Label), () => _text ?? throw new InvalidOperationException("no label yet"));

        public override string Label => _label.Value;

        internal void Recover(string text)
        {
            _text = text;
            Invalidate(nameof(Label));
        }
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void The_Disposal_Of_The_Wrapped_View_Model_Releases_The_Nodes_Of_Its_Decorators(bool nativeTracking)
    {
        // R15.3, R5.6.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var inner = new LabelVM(hub);
        var decorator = new LabelDecorator(inner);
        var reader = Labels(hub, decorator, () => decorator.Label);
        AnnouncementNodes.Find(inner, decorator, "Label").Should().NotBeNull();

        inner.Dispose();
        AnnouncementNodes.Find(inner, decorator, "Label").Should().BeNull();
        decorator.Rename("mine");
        reader.Announced.Should().BeEmpty();
        Labels(hub, decorator, () => decorator.Label, "late").Sources().Should().BeEmpty();
    }
}
