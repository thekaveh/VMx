using FluentAssertions;
using VMx.Components;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Registered state, signals, computeds and memos on the view-model (R3):
/// the C# clauses of the prototype's <c>state.test.ts</c> (RSTATE-001 to
/// RSTATE-005), the registration errors and the registration rules.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveStateTests
{
    // ── RSTATE-001, RSTATE-002: registration ────────────────────────────────

    [Fact]
    public void Each_ObservableState_Call_Registers_One_Node_And_Announces_Nothing()
    {
        // R3.1 (prototype: RSTATE-001, the C# clauses)
        var hub = new MessageHub();
        var names = hub.HubNames();
        var vm = new PairVM(hub);
        vm.A.Should().Be(1);
        vm.B.Should().Be("x");
        ReactiveGraph.Activate(vm);
        names.Should().BeEmpty("neither registration nor activation announces");

        vm.A = 2;
        names.Take().Should().Equal("pair.A", "pair.Label");
        vm.B = "y";
        names.Take().Should().Equal("pair.B", "pair.Label");
    }

    [Fact]
    public void A_Value_Assignment_Is_One_Write_Announced_On_The_Hub_Then_Locally()
    {
        // R3.1, R6.1, R8.3 (prototype: RSTATE-001)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        var events = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed)
                events.Add($"hub:{changed.SenderName}.{changed.PropertyName}");
        });
        vm.PropertyChanged += (_, args) => events.Add($"local:{vm.Name}.{args.PropertyName}");

        vm.A = 2;
        events.Take().Should().Equal("hub:pair.A", "local:pair.A", "hub:pair.Label", "local:pair.Label");
        vm.B = "y";
        events.Take().Should().Equal("hub:pair.B", "local:pair.B", "hub:pair.Label", "local:pair.Label");
        vm.Label.Should().Be("y2");
    }

    [Fact]
    public void A_Duplicate_Name_Is_A_Usage_Error()
    {
        // R3.3 (prototype: RSTATE-002)
        var vm = new RegisteringVM("dup", new MessageHub());
        vm.ObservableState("A", 1);

        var state = () => vm.ObservableState("A", 2);
        var computed = () => vm.Computed("A", () => 3);
        state.Should().Throw<InvalidOperationException>().WithMessage("RegisteringVM(dup): 'A' is already registered");
        computed.Should().Throw<InvalidOperationException>().WithMessage("*'A' is already registered");
        vm.Computed("Total", () => 1);
        var again = () => vm.ObservableState("Total", 2);
        again.Should().Throw<InvalidOperationException>().WithMessage("*'Total' is already registered");
    }

    [Theory]
    [InlineData("Name")]
    [InlineData("IsConstructed")]
    [InlineData("Status")]
    [InlineData("PropertyChanged")]
    [InlineData("NotifyPropertyChanged")]
    public void A_Name_That_The_Library_Declares_Is_A_Usage_Error(string name)
    {
        // R3.3: the public and protected members of the VMx base types.
        var vm = new RegisteringVM("library", new MessageHub());
        var state = () => vm.ObservableState(name, 1);
        var computed = () => vm.Computed(name, () => 1);
        state.Should().Throw<InvalidOperationException>()
            .WithMessage($"RegisteringVM(library): '{name}' is a member of a VMx library class");
        computed.Should().Throw<InvalidOperationException>().WithMessage($"*'{name}' is a member of a VMx library class");
    }

    [Fact]
    public void Model_Is_A_Library_Name_Only_On_A_Modeled_View_Model()
    {
        // R3.3: the names come from the VMx base types of the instance's own class.
        var modeled = new ModeledVM(new MessageHub());
        var refused = () => modeled.ObservableState("Model", 1);
        refused.Should().Throw<InvalidOperationException>().WithMessage("ModeledVM(modeled): 'Model' is a member of a VMx library class");
        var hint = () => modeled.Computed("ModeledHint", () => "h");
        hint.Should().Throw<InvalidOperationException>();
        // A second instance of the class reads the cached names.
        var second = () => new ModeledVM(new MessageHub()).Computed("Model", () => 1);
        second.Should().Throw<InvalidOperationException>();

        var plain = new RegisteringVM("plain", new MessageHub());
        plain.ObservableState("Model", 1).Value.Should().Be(1, "a plain component declares no Model");
    }

    [Fact]
    public void Invalidate_Of_A_Name_That_Is_Not_A_Registered_Computed_Is_A_Usage_Error_And_Writes_Nothing()
    {
        // R3.3, R6.1 (prototype: RSTATE-002)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        ReactiveGraph.Activate(vm);
        vm.Calls = 0;
        var names = hub.HubNames();

        var unknown = () => vm.Invalidate("Label", "Nope");
        unknown.Should().Throw<InvalidOperationException>().WithMessage("PairVM(pair): 'Nope' is not a registered computed");
        var state = () => vm.Invalidate("A");
        state.Should().Throw<InvalidOperationException>().WithMessage("*'A' is not a registered computed");
        var none = () => new RegisteringVM("empty", hub).Invalidate("X");
        none.Should().Throw<InvalidOperationException>().WithMessage("RegisteringVM(empty): 'X' is not a registered computed");
        vm.Calls.Should().Be(0, "a refused call bumps none of its names");
        names.Should().BeEmpty();
    }

    [Theory]
    [InlineData("state")]
    [InlineData("signal")]
    [InlineData("computed")]
    [InlineData("memo")]
    public void A_Registration_Inside_An_Evaluation_Frame_Throws_ReactiveWriteException(string kind)
    {
        // R3.3, R16.7 (prototype: RSTATE-002)
        var vm = new RegisteringVM("inner", new MessageHub());
        var bad = vm.Computed("Bad", () =>
        {
            _ = kind switch
            {
                "state" => vm.ObservableState("Late", 1),
                "signal" => vm.Signal(1),
                "computed" => vm.Computed("Late", () => 1),
                _ => (object)vm.Memo<int>(_ => 1),
            };
            return 1;
        });
        ReactiveGraph.Activate(vm);

        var read = () => bad.Value;
        read.Should().Throw<ReactiveWriteException>();
        // The refused registration installed nothing.
        vm.ObservableState("Late", 2).Value.Should().Be(2);
    }

    [Fact]
    public void A_Null_Or_Empty_Name_And_A_Null_Function_Are_Bad_Arguments()
    {
        // §4.7: ArgumentException for bad arguments.
        var vm = new RegisteringVM("args", new MessageHub());
        var nullName = () => vm.ObservableState<int>(null!, 1);
        var emptyName = () => vm.Computed(string.Empty, () => 1);
        var nullEvaluate = () => vm.Computed<int>("X", null!);
        var nullMemo = () => vm.Memo<int>(null!);
        var nullNames = () => vm.Invalidate(null!);
        nullName.Should().Throw<ArgumentException>();
        emptyName.Should().Throw<ArgumentException>();
        nullEvaluate.Should().Throw<ArgumentNullException>();
        nullMemo.Should().Throw<ArgumentNullException>();
        nullNames.Should().Throw<ArgumentNullException>();
    }

    // ── RSTATE-003: accepted writes ─────────────────────────────────────────

    [Fact]
    public void An_Equal_Write_Is_Silent()
    {
        // R6.2 (prototype: RSTATE-003)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();

        vm.A = 1;
        vm.B = "x";
        names.Should().BeEmpty();
    }

    [Fact]
    public void A_Custom_Equality_Decides()
    {
        // R3.1, R6.2 (prototype: RSTATE-003)
        var hub = new MessageHub();
        var vm = new RegisteringVM("holder", hub);
        var item = vm.ObservableState("Item", new Item(1, "a"), new DelegateComparer<Item>((x, y) => x.Id == y.Id));
        var names = hub.HubNames();

        item.Value = new Item(1, "changed");
        names.Should().BeEmpty();
        item.Peek().Text.Should().Be("a");
        item.Value = new Item(2, "b");
        names.Should().Equal("holder.Item");
    }

    [Fact]
    public void Writes_After_Disposal_Are_Ignored_Including_From_OnDispose()
    {
        // R6.2, R5.6 (prototype: RSTATE-003)
        var hub = new MessageHub();
        var vm = new DisposingVM(hub);
        ReactiveGraph.Activate(vm);
        vm.Construct();
        var names = hub.HubNames();

        vm.Dispose();
        vm.V.Value = 5;
        vm.V.Value.Should().Be(0);
        vm.WroteInOnDispose.Should().BeTrue();
        names.Should().BeEmpty();
    }

    // ── RSTATE-004: one change scope is one write ───────────────────────────

    [Fact]
    public void A_Change_Scope_Evaluates_And_Announces_A_Dependent_Once_After_Its_Keys_In_Registration_Order()
    {
        // R6.4, R6.6, R7.1 (prototype: RSTATE-004, a multi-key writer call as a Change scope)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();
        vm.Calls = 0;

        vm.Change(() =>
        {
            vm.B = "z";
            vm.A = 9;
        });
        vm.Calls.Should().Be(1);
        names.Should().Equal("pair.A", "pair.B", "pair.Label");
    }

    [Fact]
    public void Two_Writes_Are_Two_Settles()
    {
        // R6.9 (prototype: RSTATE-004)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();
        vm.Calls = 0;

        vm.A = 2;
        vm.Change(() => vm.B = "q");
        vm.Calls.Should().Be(2);
        names.Should().Equal("pair.A", "pair.Label", "pair.B", "pair.Label");
    }

    // ── RSTATE-005: a computed before activation ────────────────────────────

    [Fact]
    public void Before_Activation_A_Computed_Calls_Its_Function_On_Every_Read_And_Announces_Nothing()
    {
        // R3.10 (prototype: RSTATE-005)
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        var names = hub.HubNames();

        vm.Label.Should().Be("x1");
        vm.Label.Should().Be("x1");
        vm.Calls.Should().Be(2);
        vm.A = 3;
        names.Should().Equal("pair.A");
        vm.Calls.Should().Be(2, "nothing evaluates a computed of a view-model that is not activated");
    }

    [Fact]
    public void Before_Activation_The_Reads_Of_A_Computed_Belong_To_The_Callers_Frame()
    {
        // R3.10, R5.3 (prototype: RSTATE-005)
        var hub = new MessageHub();
        var inner = new PairVM(hub, "inner");
        var outer = new RegisteringVM("outer", hub);
        var shout = outer.Computed("Shout", () => inner.Label.ToUpperInvariant());
        ReactiveGraph.Activate(outer);
        var names = hub.HubNames();

        inner.A = 4;
        names.Should().Equal("inner.A", "outer.Shout");
        shout.Value.Should().Be("X4");
    }

    // ── R3.10: invalidation and cycles before activation ───────────────────

    [Fact]
    public void Before_Activation_Invalidate_Reaches_A_Frame_That_Read_The_Computed()
    {
        // R3.10, R6.1
        var hub = new MessageHub();
        var suffix = "a";
        var inner = new RegisteringVM("inner", hub);
        var label = inner.Computed("Label", () => suffix);
        var outer = new RegisteringVM("outer", hub);
        var calls = 0;
        var shout = outer.Computed("Shout", () =>
        {
            calls++;
            return label.Value.ToUpperInvariant();
        });
        ReactiveGraph.Activate(outer);
        calls = 0;
        var names = hub.HubNames();

        suffix = "b";
        inner.Invalidate("Label");
        calls.Should().Be(1);
        names.Should().Equal("outer.Shout");
        shout.Value.Should().Be("B");
    }

    [Fact]
    public void Before_Activation_A_Computed_That_Reads_Itself_Throws_ReactiveCycleException()
    {
        // R3.10, R16.8
        var vm = new RegisteringVM("self", new MessageHub());
        Computed<int>? self = null;
        self = vm.Computed("Self", () => self!.Value + 1);

        var read = () => self.Value;
        read.Should().Throw<ReactiveCycleException>().WithMessage("RegisteringVM(self).Self was read during its own evaluation");
        var caught = vm.Computed("Caught", () =>
        {
            try
            {
                return self.Value;
            }
            catch (ReactiveCycleException)
            {
                return 0;
            }
        });
        caught.Value.Should().Be(0, "a cycle of another computed is that computed's error");
    }

    // ── R3.11: signals and memos ────────────────────────────────────────────

    [Fact]
    public void A_Signal_Read_Is_Tracked_An_Assignment_Is_One_Write_And_It_Is_Never_Announced()
    {
        // R3.11, R5.5
        var hub = new MessageHub();
        var vm = new RegisteringVM("signals", hub);
        var signal = vm.Signal(1);
        var tracked = vm.Computed("Tracked", () => signal.Value * 10);
        var peeked = vm.Computed("Peeked", () => signal.Peek() * 10);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();

        signal.Value = 2;
        names.Should().Equal("signals.Tracked");
        tracked.Value.Should().Be(20);
        peeked.Value.Should().Be(10, "a peek records no dependency");
        signal.Peek().Should().Be(2);
    }

    [Fact]
    public void A_Memo_Is_Lazy_Memoized_And_Receives_Its_Previous_Value()
    {
        // R3.11 (prototype: RSTATE-008)
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var vm = new RegisteringVM("memo", hub);
        var calls = 0;
        var history = vm.Memo<IReadOnlyList<int>>(previous =>
        {
            calls++;
            return [.. previous ?? [], source.N];
        });

        calls.Should().Be(0);
        history.Value.Should().Equal(1);
        history.Value.Should().Equal(1);
        calls.Should().Be(1);
        source.N = 2;
        calls.Should().Be(1, "a memo is evaluated only when a read finds it dirty");
        history.Peek().Should().Equal(1, 2);
        calls.Should().Be(2);
        history.Invalidate();
        calls.Should().Be(2);
        history.Value.Should().Equal(1, 2, 2);
    }

    [Fact]
    public void An_Activated_Computed_Read_Is_Tracked_And_A_Peek_Is_Not()
    {
        // R3.9, R5.4, R5.5
        var hub = new MessageHub();
        var source = new SourceVM(hub);
        var vm = new RegisteringVM("reads", hub);
        var twice = vm.Computed("Twice", () => source.N * 2);
        var tracked = vm.Computed("Tracked", () => twice.Value + 1);
        var peeked = vm.Computed("Peeked", () => twice.Peek() + 1);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();

        source.N = 5;
        names.Should().Equal("source.N", "reads.Twice", "reads.Tracked");
        peeked.Value.Should().Be(3);
        tracked.Value.Should().Be(11);
    }

    // ── R3.4, R5.6: after disposal ──────────────────────────────────────────

    [Fact]
    public void After_Disposal_A_Registration_Is_Released_And_A_Read_Returns_The_Last_Value()
    {
        // R3.4, R5.6
        var hub = new MessageHub();
        var vm = new RegisteringVM("late", hub);
        var signal = vm.Signal(1);
        var memoCalls = 0;
        var twice = vm.Memo<int>(_ =>
        {
            memoCalls++;
            return signal.Value * 2;
        });
        var computedCalls = 0;
        var never = vm.Computed("Never", () => ++computedCalls);
        twice.Value.Should().Be(2);
        vm.Dispose();

        // After Disposed: a write is ignored and a read returns the last value.
        signal.Value = 5;
        signal.Peek().Should().Be(1);
        twice.Value.Should().Be(2);
        memoCalls.Should().Be(1);
        // A computed that was never evaluated calls its function without memoizing.
        never.Value.Should().Be(1);
        never.Value.Should().Be(2);

        // A registration after the disposal started installs nothing.
        var state = vm.ObservableState("X", 1);
        state.Value = 2;
        state.Value.Should().Be(1);
        var late = vm.Signal("a");
        late.Value = "b";
        late.Peek().Should().Be("a");
        var lateMemoCalls = 0;
        var lateMemo = vm.Memo<int>(_ => ++lateMemoCalls);
        lateMemo.Value.Should().Be(1);
        lateMemo.Peek().Should().Be(2, "a released memo memoizes nothing");
        var lateComputed = vm.Computed("Y", () => ++lateMemoCalls);
        lateComputed.Value.Should().Be(3);
        lateComputed.Value.Should().Be(4);
        // Nothing was installed: the names are free and no computed is registered.
        vm.ObservableState("X", 3).Value.Should().Be(3);
        var invalidate = () => vm.Invalidate("Y");
        invalidate.Should().Throw<InvalidOperationException>();
    }

    // ── R3.5, R3.7: several registrations ───────────────────────────────────

    [Fact]
    public void A_Base_Class_And_A_Subclass_Register_Their_Own_Names_And_Are_Announced_In_Registration_Order()
    {
        // R3.5, R3.7 (prototype: rules R3.7)
        var hub = new MessageHub();
        var vm = new SumVM(hub);
        ReactiveGraph.Activate(vm);
        var names = hub.HubNames();

        vm.A.Value = 2;
        vm.B.Value = 3;
        names.Take().Should().Equal("sub.A", "sub.DoubleA", "sub.Sum", "sub.B", "sub.Sum");
        vm.Sum.Should().Be(7);

        // One settle: the states first, in index order, then each computed by height.
        vm.Change(() =>
        {
            vm.B.Value = 4;
            vm.A.Value = 3;
        });
        names.Should().Equal("sub.A", "sub.B", "sub.DoubleA", "sub.Sum");
    }

    // ── R3.13: state registered after activation ────────────────────────────

    [Fact]
    public void State_Registered_In_OnConstruct_Evaluates_Each_Computed_Once_And_Announces_The_Changed_Ones()
    {
        // R3.13: OnConstruct runs after activation (R4.2 a).
        var hub = new MessageHub();
        var vm = new LateStateVM(hub);
        var names = hub.HubNames();

        vm.Construct();
        vm.WithExtraCalls.Should().Be(2, "the baseline, then the late registration's write");
        vm.ConstantCalls.Should().Be(2);
        names.Should().Equal("late.WithExtra");
        vm.WithExtra.Should().Be(15);
    }

    // ── R6.1, R7.1: Invalidate and Change ───────────────────────────────────

    [Fact]
    public void Invalidate_Evaluates_That_Computed_Once_And_Change_Settles_Once_At_The_Outermost_Exit()
    {
        // R6.1, R7.1, R7.2
        var hub = new MessageHub();
        var vm = new PairVM(hub);
        var untracked = 0;
        var other = vm.Computed("Other", () => untracked);
        ReactiveGraph.Activate(vm);
        vm.Calls = 0;
        var names = hub.HubNames();

        untracked = 1;
        vm.Invalidate("Label", "Other");
        vm.Calls.Should().Be(1);
        names.Take().Should().Equal(["pair.Other"], "the label did not change, the other value did");
        other.Value.Should().Be(1);

        vm.Change(() =>
        {
            vm.A = 5;
            vm.Change(() => vm.B = "n");
            names.Should().BeEmpty("an inner scope's exit does not settle");
            vm.Calls.Should().Be(1);
            vm.Label.Should().Be("n5", "a read inside a scope is fresh");
        });
        vm.Calls.Should().Be(2);
        names.Should().Equal("pair.A", "pair.B", "pair.Label");
    }

    [Fact]
    public void Change_Returns_The_Result_Of_Its_Body()
    {
        // R7.1
        var vm = new PairVM(new MessageHub());
        vm.Change(() =>
        {
            vm.A = 7;
            return vm.A;
        }).Should().Be(7);
    }

    // ── R19.11: the switch follows the hub (option 1) ───────────────────────

    [Fact]
    public void The_Development_Switch_Follows_The_Hub_And_The_Override_Wins()
    {
        // R19.11 (owner decision of 2026-12-13, option 1), R19.13
#if DEBUG
        const bool buildDefault = true;
#else
        const bool buildDefault = false;
#endif
        INodeOwner off = new RegisteringVM("off", new MessageHub(false));
        INodeOwner on = new RegisteringVM("on", new MessageHub(true));
        INodeOwner other = new RegisteringVM("other", new TestHub());
        off.DevelopmentDiagnostics.Should().BeFalse();
        on.DevelopmentDiagnostics.Should().BeTrue();
        other.DevelopmentDiagnostics.Should().Be(buildDefault);
        ReactiveGraph.DevelopmentDiagnosticsFor(off).Should().BeFalse();
        try
        {
            ReactiveGraph.DevelopmentDiagnostics = true;
            ReactiveGraph.DevelopmentDiagnosticsFor(off).Should().BeTrue();
            ReactiveGraph.DevelopmentDiagnostics = false;
            ReactiveGraph.DevelopmentDiagnosticsFor(on).Should().BeFalse();
        }
        finally
        {
            ReactiveGraph.DevelopmentDiagnostics = null;
        }
    }

    // ── Test view-models ────────────────────────────────────────────────────

    private sealed record Item(int Id, string Text);

    private sealed class ModeledVM(IMessageHub hub)
        : ComponentVMBaseOfM<int>("modeled", 0, hub, new TestDispatcher())
    {
        public override ViewModelType Type => ViewModelType.Component;
    }

    private sealed class DisposingVM : RegisteringVM
    {
        internal DisposingVM(IMessageHub hub) : base("disposing", hub) => V = ObservableState("V", 0);

        internal State<int> V { get; }

        internal bool WroteInOnDispose { get; private set; }

        protected override void OnDispose()
        {
            V.Value = 99;
            V.Value = 7;
            WroteInOnDispose = V.Value == 0;
            base.OnDispose();
        }
    }

    private class DoubleVM : RegisteringVM
    {
        private readonly Computed<int> _doubleA;

        protected DoubleVM(string name, IMessageHub hub) : base(name, hub)
        {
            A = ObservableState("A", 1);
            _doubleA = Computed(nameof(DoubleA), () => A.Value * 2);
        }

        internal State<int> A { get; }

        public int DoubleA => _doubleA.Value;
    }

    private sealed class SumVM : DoubleVM
    {
        private readonly Computed<int> _sum;

        internal SumVM(IMessageHub hub) : base("sub", hub)
        {
            B = ObservableState("B", 1);
            _sum = Computed(nameof(Sum), () => DoubleA + B.Value);
        }

        internal State<int> B { get; }

        public int Sum => _sum.Value;
    }

    private sealed class LateStateVM : RegisteringVM
    {
        private readonly Computed<int> _withExtra;
        private readonly Computed<int> _constant;
        // Read by WithExtra without tracking: only an evaluation sees a change.
        private int _offset;

        internal LateStateVM(IMessageHub hub) : base("late", hub)
        {
            _withExtra = Computed(nameof(WithExtra), () =>
            {
                WithExtraCalls++;
                return 10 + _offset;
            });
            _constant = Computed("Constant", () =>
            {
                ConstantCalls++;
                return 1;
            });
        }

        internal int WithExtraCalls { get; private set; }

        internal int ConstantCalls { get; private set; }

        public int WithExtra => _withExtra.Value;

        protected override void OnConstruct()
        {
            WithExtraCalls.Should().Be(1, "the baseline ran before OnConstruct");
            _offset = 5;
            ObservableState("Extra", 0);
            base.OnConstruct();
        }
    }
}
