using System.Runtime.CompilerServices;
using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The registration rules of the prototype's <c>rules.test.ts</c> (R3.8 and
/// the observer-failure row of R16), and the late registration, the labels and
/// the library names.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveRegistrationRulesTests
{
    // ── R3.8: forwarding decorators ─────────────────────────────────────────

    [Fact]
    public void A_Decorator_Computed_Activates_With_The_Wrapped_View_Model_And_Announces_It_As_Sender()
    {
        // R3.8, ADR-0124, ADR-0221 (prototype: rules R3.8, its effect replaced by a computed read)
        var hub = new MessageHub();
        var wrapped = Wrapped(hub);
        var count = wrapped.ObservableState("Count", 1);
        var decorator = new DoublingVM(wrapped, count);
        var senders = new List<object>();
        var names = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is not IPropertyChangedMessage<object> changed) return;
            senders.Add(changed.SenderObject);
            names.Add(changed.PropertyName);
        });

        decorator.Construct();
        decorator.Calls.Should().Be(1, "the construct of the wrapped view-model activated the decorator");
        decorator.Doubled.Should().Be(2);
        count.Value = 5;
        names.Should().Equal("Count", "Doubled");
        senders.Should().OnlyContain(sender => ReferenceEquals(sender, wrapped));
        decorator.Doubled.Should().Be(10);
        decorator.Calls.Should().Be(2);

        decorator.Dispose();
        count.Value = 6;
        decorator.Doubled.Should().Be(10, "after Disposed a read returns the last value");
        names.Should().HaveCount(2);
    }

    [Theory]
    [InlineData("construct")]
    [InlineData("construct-async")]
    [InlineData("member-walk")]
    [InlineData("subscribe")]
    [InlineData("container")]
    [InlineData("cascade")]
    [InlineData("container-construct")]
    [InlineData("activate")]
    [InlineData("identity")]
    public async Task A_Decorator_Made_After_Its_Identity_Was_Activated_Activates_At_The_Identitys_Next_Trigger(string trigger)
    {
        // R3.8, R4.3, R4.5: never inside the decorator's own constructor. The
        // identity's next trigger may reach it directly, through a construct
        // of the constructed identity, or through a cascade (R4.1 step 2).
        var hub = new MessageHub();
        var wrapped = Wrapped(hub);
        var count = wrapped.ObservableState("Count", 1);
        wrapped.Construct();

        var decorator = new SuffixedVM(wrapped, count);
        decorator.EvaluatedInConstructor.Should().BeFalse();
        decorator.Calls.Should().Be(0);
        switch (trigger)
        {
            case "construct":
                decorator.Construct();
                break;
            case "construct-async":
                await decorator.ConstructAsync();
                break;
            case "member-walk":
                // The walk joins the constructed identity through ConstructOrJoinAsync.
                new WalkingVM(hub, decorator).Construct();
                break;
            case "subscribe":
                decorator.PropertyChanged += (_, _) => { };
                break;
            case "container":
                var container = new PopulatedComposite("container", hub);
                ReactiveGraph.Activate(container);
                container.Add(decorator);
                break;
            case "cascade":
                var parent = new PopulatedComposite("parent", hub);
                parent.Add(wrapped);
                ReactiveGraph.Activate(parent);
                break;
            case "container-construct":
                var constructing = new PopulatedComposite("constructing", hub);
                constructing.Add(wrapped);
                constructing.Construct();
                break;
            case "activate":
                ReactiveGraph.Activate(decorator);
                break;
            default:
                ReactiveGraph.Activate(wrapped);
                break;
        }
        decorator.Calls.Should().Be(1);
        var names = hub.HubNames();
        count.Value = 2;
        names.Should().Equal("wrapped.Count", "wrapped.Label");
        decorator.Label.Should().Be("2!");
        decorator.EvaluatedInConstructor.Should().BeFalse();
    }

    [Fact]
    public void A_Decorator_Is_Not_Activated_Once_The_Disposal_Of_Its_Identity_Started()
    {
        // R3.8, R4.3: a decorator follows the disposal of its identity.
        var hub = new MessageHub();
        var container = new PopulatedComposite("container", hub);
        var level = container.ObservableState("Level", 1);
        ReactiveGraph.Activate(container);
        var decorator = new LateCompositeDecorator(container, level);
        bool? activated = null;
        container.CollectionChanged += (_, _) =>
        {
            // The open membership transaction defers the rest of the disposal.
            container.Dispose();
            ReactiveGraph.Activate(decorator);
            activated = ((IComponentVMInternals)decorator).DecoratorHost!.IsActivated;
        };

        container.Add(new RegisteringVM("child", hub));
        activated.Should().BeFalse();
        decorator.Calls.Should().Be(0);
    }

    [Fact]
    public void A_Container_Cascade_Does_Not_Activate_A_Decorator_Child_Whose_Identity_Started_Its_Disposal()
    {
        // R3.8, R4.3: the cascade reaches the decorator after its identity, which refuses.
        var hub = new MessageHub();
        var wrapped = Wrapped(hub);
        var decorator = new DoublingVM(wrapped, wrapped.ObservableState("Count", 1));
        var container = new PopulatedComposite("container", hub);
        container.Add(decorator);
        decorator.Dispose();
        container.Contains(decorator).Should().BeTrue();

        ReactiveGraph.Activate(container);
        container.IsActivated().Should().BeTrue();
        ((IComponentVMInternals)decorator).DecoratorHost!.IsActivated.Should().BeFalse();
        decorator.Calls.Should().Be(0);
    }

    [Fact]
    public void The_Weak_List_Of_Decorators_Drops_The_Released_Ones()
    {
        // R3.8: the list does not grow without bound.
        var wrapped = Wrapped(new MessageHub());
        var count = wrapped.ObservableState("Count", 1);
        MakeDroppedDecorators(wrapped, count, 50);
        GC.Collect();
        GC.WaitForPendingFinalizers();
        GC.Collect();

        var kept = new DoublingVM(wrapped, count);
        ((IReactiveHost)wrapped).Registry!.DecoratorEntryCount.Should().BeLessThanOrEqualTo(2);
        GC.KeepAlive(kept);
    }

    [Fact]
    public void A_Forwarding_Composite_Has_The_Same_Helpers()
    {
        // R3.8, §4.3: ForwardingCompositeVM<VM> delegates like ForwardingComponentVM<M>.
        var hub = new MessageHub();
        var wrapped = CompositeVM<IComponentVM>.Builder().Name("list").Services(hub, new TestDispatcher())
            .Children(() => []).Build();
        var decorator = new FilteringVM(wrapped);
        var names = hub.HubNames();

        decorator.Construct();
        decorator.Filter.Value = "b";
        names.Take().Should().Equal("list.Filter", "list.Summary");
        decorator.Summary.Value.Should().Be("b:2");
        decorator.Invalidate("Summary");
        names.Take().Should().Equal("list.Summary");
        decorator.Change(() => decorator.Filter.Value = "c");
        decorator.Change(() => decorator.Summary.Value).Should().Be("c:4");
        decorator.Hidden.Value = 9;
        decorator.Twice.Value.Should().Be(18);
        names.Should().Equal("list.Filter", "list.Summary");
        var library = () => decorator.ObservableState("Current", 1);
        library.Should().Throw<InvalidOperationException>().WithMessage("FilteringVM(list): 'Current' is a member of a VMx library class");
    }

    // ── R16.10: observers ───────────────────────────────────────────────────

    [Fact]
    public void A_Failing_Hub_Observer_And_A_Failing_Local_Observer_Do_Not_Stop_The_Drain()
    {
        // R16.10 (prototype: rules R16): the hub swallows its observer's failure; the
        // write rethrows the first local failure after the drain delivered everything.
        var hub = new MessageHub();
        var vm = new RegisteringVM("pair", hub);
        var a = vm.ObservableState("A", 0);
        vm.Computed("B", () => a.Value + 1);
        var events = new List<string>();
        hub.Messages.Subscribe(_ => throw new InvalidOperationException("hub observer failed"));
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed)
                events.Add($"hub:{changed.SenderName}.{changed.PropertyName}");
        });
        vm.PropertyChanged += (_, args) => events.Add($"local:pair.{args.PropertyName}");
        vm.PropertyChanged += (_, _) => throw new InvalidOperationException("local observer failed");

        var write = () => a.Value = 1;
        write.Should().Throw<InvalidOperationException>().WithMessage("local observer failed");
        events.Should().Equal("hub:pair.A", "local:pair.A", "hub:pair.B", "local:pair.B");
        a.Value.Should().Be(1);
    }

    // ── R3.13: a late registration whose drain fails ────────────────────────

    [Fact]
    public void A_Late_State_Registration_Whose_Drain_Overflows_Returns_The_Registered_State()
    {
        // R3.13, R9.6: the state is registered whatever the drain does; the
        // overflow goes to the stream-fed route.
        using var reports = new StreamFedReports();
        var vm = new RegisteringVM("late", new MessageHub(true));
        var tick = vm.Signal(0);
        var evaluations = 0;
        vm.Computed("Label", () =>
        {
            _ = tick.Value;
            return ++evaluations;
        });
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Label") tick.Value = tick.Peek() + 1;
        };

        var late = vm.ObservableState("Late", 1);
        late.Value.Should().Be(1);
        reports.Errors.Should().ContainSingle().Which.Should().BeOfType<ReactiveOverflowException>();
        ReactiveGraph.IsIdle.Should().BeTrue();
        var again = () => vm.ObservableState("Late", 2);
        again.Should().Throw<InvalidOperationException>().WithMessage("*'Late' is already registered");
    }

    // ── Labels and library names ────────────────────────────────────────────

    [Fact]
    public void A_Usage_Error_Names_The_Class_Of_The_Instance()
    {
        // R3.3, R9.6: Class(name) of the runtime class, a generic one without its arity.
        var sub = () => new DuplicatingSubVM(new MessageHub());
        sub.Should().Throw<InvalidOperationException>().WithMessage("DuplicatingSubVM(sub): 'A' is already registered");
        var generic = new GenericVM<int>(new MessageHub());
        var invalidate = () => generic.Invalidate("Missing");
        invalidate.Should().Throw<InvalidOperationException>().WithMessage("GenericVM(generic): 'Missing' is not a registered computed");
        var hub = new MessageHub();
        var wrapped = Wrapped(hub);
        var decorator = new DoublingVM(wrapped, wrapped.ObservableState("Count", 1));
        var duplicate = () => decorator.ObservableState("Doubled", 1);
        duplicate.Should().Throw<InvalidOperationException>().WithMessage("DoublingVM(wrapped): 'Doubled' is already registered");
        ((INodeOwner)wrapped).Label.Should().Be("ComponentVM(wrapped)");
    }

    [Fact]
    public void The_Library_Names_Come_From_Every_VMx_Base_Class_That_A_View_Model_Can_Derive_From()
    {
        // R3.3: the trim-safe table lists each unsealed VMx view-model class.
        var derivable = typeof(ComponentVMBase).Assembly.GetExportedTypes()
            .Where(type => type.IsClass && !type.IsSealed && typeof(IComponentVM).IsAssignableFrom(type));
        ReactiveLibraryNames.LibraryBases.Should().BeEquivalentTo(derivable);
    }

    [Fact]
    public void The_Types_Below_One_Library_Class_Share_Its_Name_Set()
    {
        // R3.3: one name set per library class, with the names of its library base classes.
        var names = ReactiveLibraryNames.NamesOf(typeof(DuplicatingSubVM));
        ReactiveLibraryNames.NamesOf(typeof(GenericVM<int>)).Should().BeSameAs(names);
        ReactiveLibraryNames.NamesOf(typeof(RegisteringVM)).Should().BeSameAs(names);
        names.Should().Contain(["Name", "IsConstructed", "NotifyPropertyChanged"]).And.NotContain("Model");
        var modeled = ReactiveLibraryNames.NamesOf(typeof(ComponentVM<int>));
        modeled.Should().Contain(["Model", "ModeledHint", "Name"]);
        ReactiveLibraryNames.NamesOf(typeof(ComponentVM<string>)).Should().BeSameAs(modeled);
        ReactiveLibraryNames.NamesOf(typeof(DoublingVM)).Should().Contain(["Model", "Name", "_wrapped"]);
    }

    // ── Test view-models ────────────────────────────────────────────────────

    private static ComponentVM<int> Wrapped(IMessageHub hub)
        => ComponentVM<int>.Builder().Name("wrapped").Services(hub, new TestDispatcher()).Model(1).Build();

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static void MakeDroppedDecorators(ComponentVM<int> wrapped, State<int> count, int howMany)
    {
        for (var i = 0; i < howMany; i++) _ = new DoublingVM(wrapped, count);
    }

    private sealed class DoublingVM : ForwardingComponentVM<int>
    {
        private readonly Computed<int> _doubled;

        internal DoublingVM(IComponentVM<int> wrapped, State<int> count) : base(wrapped)
            => _doubled = Computed(nameof(Doubled), () =>
            {
                Calls++;
                return count.Value * 2;
            });

        internal int Calls { get; private set; }

        public int Doubled => _doubled.Value;
    }

    private class LabeledVM : ForwardingComponentVM<int>
    {
        private readonly Computed<string> _label;

        protected LabeledVM(IComponentVM<int> wrapped, State<int> count) : base(wrapped)
        {
            Count = count;
            _label = Computed(nameof(Label), () =>
            {
                Calls++;
                return BuildLabel();
            });
        }

        internal State<int> Count { get; }

        internal int Calls { get; private set; }

        public string Label => _label.Value;

        protected virtual string BuildLabel() => Count.Value.ToString(System.Globalization.CultureInfo.InvariantCulture);
    }

    private sealed class SuffixedVM : LabeledVM
    {
        private readonly string _suffix;

        internal SuffixedVM(IComponentVM<int> wrapped, State<int> count) : base(wrapped, count) => _suffix = "!";

        internal bool EvaluatedInConstructor { get; private set; }

        protected override string BuildLabel()
        {
            if (_suffix is null) EvaluatedInConstructor = true;
            return base.BuildLabel() + _suffix;
        }
    }

    private sealed class WalkingVM(IMessageHub hub, IComponentVM member) : RegisteringVM("owner", hub)
    {
        protected override void OnConstruct()
            => CompleteLifecycleHookAfter(TransitionChildrenAsync([member], construct: true));
    }

    private sealed class LateCompositeDecorator : ForwardingCompositeVM<IComponentVM>
    {
        internal LateCompositeDecorator(ICompositeVM<IComponentVM> wrapped, State<int> level) : base(wrapped)
            => Computed("Doubled", () =>
            {
                Calls++;
                return level.Value * 2;
            });

        internal int Calls { get; private set; }
    }

    private sealed class FilteringVM : ForwardingCompositeVM<IComponentVM>
    {
        internal FilteringVM(ICompositeVM<IComponentVM> wrapped) : base(wrapped)
        {
            Filter = ObservableState(nameof(Filter), "a");
            var version = 0;
            Summary = Computed(nameof(Summary), () => $"{Filter.Value}:{++version}");
            Hidden = Signal(1);
            Twice = Memo<int>(_ => Hidden.Value * 2);
        }

        internal State<string> Filter { get; }

        internal Computed<string> Summary { get; }

        internal Signal<int> Hidden { get; }

        internal Memo<int> Twice { get; }
    }

    private class DuplicatingBaseVM : RegisteringVM
    {
        protected DuplicatingBaseVM(string name, IMessageHub hub) : base(name, hub) => ObservableState("A", 1);
    }

    private sealed class DuplicatingSubVM : DuplicatingBaseVM
    {
        internal DuplicatingSubVM(IMessageHub hub) : base("sub", hub) => ObservableState("A", 2);
    }

    private sealed class GenericVM<T>(IMessageHub hub) : RegisteringVM("generic", hub);
}
