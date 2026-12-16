using System.Reflection;
using System.ComponentModel;
using FluentAssertions;
using VMx.Components;
using VMx.Composites;
using VMx.Forwarding;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Conformance.Tests;

/// <summary>
/// Conformance tests for ComponentVM (the CVM-* IDs). See spec/12-conformance.md.
/// </summary>
public class ComponentVMConformanceTests
{
    // ── Factory helpers ──────────────────────────────────────────────────────

    private static (ComponentVM<string> vm, TestHub hub, TestDispatcher dispatcher) BuildVm(
        string name = "vm1", string model = "initial")
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM<string>.Builder()
            .Name(name)
            .Services(hub, dispatcher)
            .Model(model)
            .Build();
        return (vm, hub, dispatcher);
    }

    private static List<ConstructionStatusChangedMessage> RecordStatusMessages(TestHub hub)
    {
        var messages = new List<ConstructionStatusChangedMessage>();
        hub.Messages.Subscribe(m =>
        {
            if (m is ConstructionStatusChangedMessage csm) messages.Add(csm);
        });
        return messages;
    }

    // ── CVM-001 / LIFE-001 — Construct emits status messages ────────────────

    /// <summary>
    /// CVM-001 / LIFE-001: construct() from Destructed emits Constructing then Constructed.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-001")]
    public void CVM_001_Construct_Emits_Status_Messages()
    {
        var (vm, hub, _) = BuildVm();
        var messages = RecordStatusMessages(hub);

        vm.Construct();

        messages.Should().HaveCount(2);
        messages[0].Status.Should().Be(ConstructionStatus.Constructing);
        messages[1].Status.Should().Be(ConstructionStatus.Constructed);
        vm.IsConstructed.Should().BeTrue();
    }

    // ── CVM-002 / PROP-001 — Modeled component fires PropertyChanged("Model") ─

    /// <summary>
    /// CVM-002 / PROP-001: setting Model to a different value publishes PropertyChangedMessage.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-002")]
    public void CVM_002_Modeled_Component_Fires_PropertyChanged_Model_On_Set()
    {
        var (vm, hub, _) = BuildVm(model: "m1");
        var propMessages = new List<IMessage>();
        hub.Messages.Subscribe(m =>
        {
            if (m is IPropertyChangedMessage<IComponentVM> pcm && pcm.PropertyName == "Model")
                propMessages.Add(m);
        });

        vm.Model = "m2";

        propMessages.Should().HaveCount(1);
    }

    // ── CVM-003 — ReadonlyComponentVM has no Model setter ────────────────────

    /// <summary>
    /// CVM-003: ReadonlyComponentVM&lt;M&gt; exposes no public Model setter.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-003")]
    public void CVM_003_ReadonlyComponentVM_Has_No_Model_Setter()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ReadonlyComponentVM<string>.Builder()
            .Name("ro").Services(hub, dispatcher).Model("fixed").Build();

        // Model value is accessible.
        vm.Model.Should().Be("fixed");

        // No public setter exists.
        var prop = typeof(ReadonlyComponentVM<string>)
            .GetProperty(nameof(ReadonlyComponentVM<string>.Model),
                BindingFlags.Public | BindingFlags.Instance);
        prop.Should().NotBeNull();
        prop!.CanWrite.Should().BeFalse("ReadonlyComponentVM must have no public Model setter");
        prop.GetSetMethod(nonPublic: true).Should().BeNull(
            "ReadonlyComponentVM must have no non-public Model setter either");
    }

    // ── CVM-004 — ModeledHint recomputes when Model changes ──────────────────

    /// <summary>
    /// CVM-004: changing Model causes ModeledHint to recompute and emits
    /// PropertyChangedMessage("ModeledHint").
    /// </summary>
    [Fact, Trait("Conformance", "CVM-004")]
    public void CVM_004_ModeledHint_Recomputes_When_Model_Changes()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM<int>.Builder()
            .Name("v").Services(hub, dispatcher).Model(7)
            .ModeledHinter(n => $"hint:{n}")
            .Build();

        var hintMessages = new List<string>();
        hub.Messages.Subscribe(m =>
        {
            if (m is IPropertyChangedMessage<IComponentVM> pcm &&
                pcm.PropertyName == nameof(vm.ModeledHint))
                hintMessages.Add(pcm.PropertyName);
        });

        vm.Model = 8;

        vm.ModeledHint.Should().Be("hint:8");
        hintMessages.Should().HaveCount(1);
    }

    // ── CVM-005 — Name and Hint are immutable ────────────────────────────────

    /// <summary>
    /// CVM-005: Name and Hint have no public setters.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-005")]
    public void CVM_005_Name_And_Hint_Are_Immutable()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM<string>.Builder()
            .Name("orig").Hint("h").Services(hub, dispatcher).Model("m").Build();

        vm.Name.Should().Be("orig");
        vm.Hint.Should().Be("h");

        var nameProp = typeof(ComponentVM<string>)
            .GetProperty(nameof(ComponentVM<string>.Name), BindingFlags.Public | BindingFlags.Instance);
        nameProp!.CanWrite.Should().BeFalse("Name must be read-only");

        var hintProp = typeof(ComponentVM<string>)
            .GetProperty(nameof(ComponentVM<string>.Hint), BindingFlags.Public | BindingFlags.Instance);
        hintProp!.CanWrite.Should().BeFalse("Hint must be read-only");
    }

    // ── CVM-006 — SelectCommand CanExecute reflects selection state ───────────

    /// <summary>
    /// CVM-006: SelectCommand.CanExecute reflects the selection state.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-006")]
    public void CVM_006_SelectCommand_CanExecute_Reflects_Selection_State()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM<string>.Builder()
            .Name("v").Services(hub, dispatcher).Model("m").Build();
        vm.Construct();

        // No parent: CanSelect is false.
        vm.SelectCommand.CanExecute(null).Should().BeFalse();

        // Set up a mock parent that can select.
        var parent = new MockCompositeVM();
        vm.Parent = parent;

        // Parent has no current: CanSelect is true.
        vm.SelectCommand.CanExecute(null).Should().BeTrue();

        // Select through the real pathway (catalog: "after vm.select()") —
        // Select() delegates to the parent's SelectChild.
        vm.Select();
        vm.IsCurrent = true; // the mock parent doesn't flip the child flag

        // Now SelectCommand.CanExecute reflects the new state after trigger fires.
        // The trigger fires asynchronously based on status changes, but for selection
        // the predicate is evaluated on-demand via CanExecute().
        vm.SelectCommand.CanExecute(null).Should().BeFalse();
    }

    // ── CVM-011 — Selection commands re-raise CanExecuteChanged on selection inputs ──

    /// <summary>
    /// CVM-011: select, the old child's deselect, add and remove each re-raise
    /// the selection commands, and each subscriber reads the new CanExecute.
    /// A subscriber that reads its container from another thread sees the
    /// committed membership, so the notification runs with no container lock
    /// held (ADR-0242).
    /// </summary>
    [Fact, Trait("Conformance", "CVM-011")]
    public void CVM_011_Selection_Commands_Renotify_On_Selection_Inputs()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var a = ComponentVM.Builder().Name("a").Services(hub, dispatcher).Build();
        var b = ComponentVM.Builder().Name("b").Services(hub, dispatcher).Build();
        var parent = CompositeVM<ComponentVM>.Builder().Name("p").Services(hub, dispatcher)
            .Children(() => new[] { a, b }).Build();
        parent.Construct();

        var selectSeen = new List<bool>();
        var deselectSeen = new List<bool>();
        a.SelectCommand.CanExecuteChanged += (_, _) => selectSeen.Add(a.SelectCommand.CanExecute(null));
        a.DeselectCommand.CanExecuteChanged += (_, _) => deselectSeen.Add(a.DeselectCommand.CanExecute(null));

        a.Select();
        selectSeen.Should().Equal(false);
        deselectSeen.Should().Equal(true);
        selectSeen.Clear();
        deselectSeen.Clear();

        // The old child's DeselectCommand notifies, and its SelectCommand becomes enabled.
        b.Select();
        deselectSeen.Should().Equal(false);
        selectSeen.Should().Equal(true);

        var c = ComponentVM.Builder().Name("c").Services(hub, dispatcher).Build();
        c.Construct();
        var addedSeen = new List<bool>();
        var countSeen = new List<int?>();
        c.SelectCommand.CanExecuteChanged += (_, _) =>
        {
            addedSeen.Add(c.SelectCommand.CanExecute(null));
            countSeen.Add(ReadCountFromAnotherThread(() => parent.Count));
        };

        parent.Add(c);
        addedSeen.Should().Equal(true);
        countSeen.Should().Equal(new int?[] { 3 });
        addedSeen.Clear();
        countSeen.Clear();

        parent.Remove(c);
        addedSeen.Should().Equal(false);
        countSeen.Should().Equal(new int?[] { 2 });
    }

    // ── CVM-012 — A failed reconstruct is reported on the command's channel ──

    /// <summary>
    /// CVM-012: when the construct hook of a constructed component raises on its
    /// second call, ReconstructCommand.Execute raises that error and the VM rolls
    /// back to Destructed (spec/05 §5, spec/02 §2.5, ADR-0263).
    /// </summary>
    [Fact, Trait("Conformance", "CVM-012")]
    public void CVM_012_Failed_Reconstruct_Raises_From_Command_Execute()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM.Builder().Name("v").Services(hub, dispatcher)
            .OnConstruct(FailOnSecondCall("construct failed on reconstruct"))
            .Build();
        vm.Construct();
        var command = vm.ReconstructCommand;
        command.CanExecute(null).Should().BeTrue();

        var act = () => command.Execute(null);

        act.Should().Throw<InvalidOperationException>()
            .WithMessage("construct failed on reconstruct");
        vm.Status.Should().Be(ConstructionStatus.Destructed);
    }

    /// <summary>
    /// CVM-012: when a constructed child's construct hook raises on its second
    /// call, the composite's ReconstructCommand.Execute raises that error once and
    /// the composite is left Destructed, the same outcome as a plain component.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-012")]
    public void CVM_012_Failed_Child_Reconstruct_Raises_From_Composite_Command_Execute()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var child = ComponentVM.Builder().Name("child").Services(hub, dispatcher)
            .OnConstruct(FailOnSecondCall("child construct failed on reconstruct"))
            .Build();
        var parent = CompositeVM<ComponentVM>.Builder().Name("parent")
            .Services(hub, dispatcher)
            .Children(() => new[] { child })
            .Build();
        parent.Construct();
        var command = parent.ReconstructCommand;
        command.CanExecute(null).Should().BeTrue();

        var act = () => command.Execute(null);

        act.Should().Throw<InvalidOperationException>()
            .WithMessage("child construct failed on reconstruct");
        parent.Status.Should().Be(ConstructionStatus.Destructed);
    }

    /// <summary>
    /// CVM-012: a successful reconstruct raises nothing from ReconstructCommand.Execute
    /// and leaves the component Constructed.
    /// </summary>
    [Fact, Trait("Conformance", "CVM-012")]
    public void CVM_012_Successful_Reconstruct_Raises_Nothing()
    {
        var hub = new TestHub();
        var dispatcher = new TestDispatcher();
        var vm = ComponentVM.Builder().Name("w").Services(hub, dispatcher)
            .OnConstruct(() => { })
            .OnDestruct(() => { })
            .Build();
        vm.Construct();
        var command = vm.ReconstructCommand;

        var act = () => command.Execute(null);

        act.Should().NotThrow();
        vm.Status.Should().Be(ConstructionStatus.Constructed);
    }

    /// <summary>
    /// Returns a construct hook that raises <paramref name="message"/> on its
    /// second call and succeeds on every other call.
    /// </summary>
    private static Action FailOnSecondCall(string message)
    {
        var calls = 0;
        return () =>
        {
            if (++calls == 2) throw new InvalidOperationException(message);
        };
    }

    /// <summary>
    /// Reads <paramref name="read"/> on a thread pool thread. Returns null when
    /// the read does not finish, which happens while the calling thread holds
    /// the container's membership gate.
    /// </summary>
    private static int? ReadCountFromAnotherThread(Func<int> read)
    {
        var task = Task.Run(read);
        return task.Wait(TimeSpan.FromSeconds(5)) ? task.Result : null;
    }

    [Fact, Trait("Conformance", "CVM-007")]
    public void CVM_007_Notification_Helper_Emits_Hub_Then_Local_Exactly_Once()
    {
        var hub = new TestHub();
        var vm = new NotificationProbeVM(hub);
        var trace = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Value" })
                trace.Add($"hub:{vm.Value}");
        });
        ((INotifyPropertyChanged)vm).PropertyChanged += (_, args) =>
            trace.Add($"local:{args.PropertyName}:{vm.Value}");

        vm.Value = 7;

        trace.Should().Equal("hub:7", "local:Value:7");
    }

    [Fact, Trait("Conformance", "CVM-007")]
    public void CVM_007_Deferred_Delivery_And_Reentrant_Disposal_Complete_The_Pair()
    {
        var batchedHub = new MessageHub();
        var batchedVm = new NotificationProbeVM(batchedHub);
        var batchedTrace = new List<string>();
        batchedHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Value" })
                batchedTrace.Add("hub");
        });
        ((INotifyPropertyChanged)batchedVm).PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(NotificationProbeVM.Value)) batchedTrace.Add("local");
        };

        batchedHub.Batch(() => batchedVm.Value = 7);

        batchedTrace.Should().Equal("local", "hub");

        var disposingHub = new TestHub();
        var disposingVm = new NotificationProbeVM(disposingHub);
        var disposingTrace = new List<string>();
        disposingHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Value" })
            {
                disposingTrace.Add("hub");
                disposingVm.Dispose();
            }
        });
        ((INotifyPropertyChanged)disposingVm).PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(NotificationProbeVM.Value)) disposingTrace.Add("local");
        };

        disposingVm.Value = 7;

        disposingTrace.Should().Equal("hub", "local");
    }

    [Fact, Trait("Conformance", "CVM-008")]
    public void CVM_008_Equality_Guard_Suppresses_Both_Channels()
    {
        var hub = new TestHub();
        var vm = new NotificationProbeVM(hub);
        var hubCount = 0;
        var localCount = 0;
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Value" })
                hubCount++;
        });
        ((INotifyPropertyChanged)vm).PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(NotificationProbeVM.Value)) localCount++;
        };

        vm.Value = 7;
        vm.Value = 7;

        hubCount.Should().Be(1);
        localCount.Should().Be(1);
    }

    [Fact, Trait("Conformance", "CVM-009")]
    public void CVM_009_Notification_Helper_Is_Inert_After_Disposal()
    {
        var hub = new TestHub();
        var vm = new NotificationProbeVM(hub);
        var hubCount = 0;
        var localCount = 0;
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Value" })
                hubCount++;
        });
        ((INotifyPropertyChanged)vm).PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(NotificationProbeVM.Value)) localCount++;
        };
        vm.Dispose();

        vm.EmitValueNotification();
        // The local-only primitive is inert after disposal too (ADR-0223, #1542).
        vm.RaiseLocalValueNotification();

        hubCount.Should().Be(0);
        localCount.Should().Be(0);
    }

    [Fact, Trait("Conformance", "CVM-010")]
    public void CVM_010_Modeled_Components_Explicitly_Republish_The_Retained_Model()
    {
        var hub = new MessageHub();
        var model = new ReferenceModel(7);
        var hinterCalls = 0;
        var callbackCalls = 0;
        var vm = ComponentVM<ReferenceModel>.Builder()
            .Name("writable")
            .Services(hub, new TestDispatcher())
            .Model(model)
            .ModeledHinter(value =>
            {
                hinterCalls++;
                return $"hint:{value.Value}";
            })
            .OnModelChanged(_ => callbackCalls++)
            .Build();
        var hint = vm.ModeledHint;
        var hinterCallsAfterBuild = hinterCalls;
        var equalityCallsBeforeRepublish = model.EqualityCalls;
        var trace = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM>
                {
                    PropertyName: "Model",
                    SenderObject: var sender
                } && ReferenceEquals(sender, vm))
                trace.Add("hub:model");
        });
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.Model)) trace.Add("local:model");
        };

        vm.RepublishModel();

        vm.Model.Should().BeSameAs(model);
        vm.ModeledHint.Should().Be(hint);
        hinterCalls.Should().Be(hinterCallsAfterBuild);
        model.EqualityCalls.Should().Be(equalityCallsBeforeRepublish);
        callbackCalls.Should().Be(0);
        trace.Should().Equal("hub:model", "local:model");

        trace.Clear();
        vm.Model = model;
        trace.Should().BeEmpty("ordinary equal assignment remains silent");

        var replacement = new ReferenceModel(8);
        trace.Clear();
        vm.Model = replacement;

        vm.Model.Should().BeSameAs(replacement);
        vm.ModeledHint.Should().Be("hint:8");
        hinterCalls.Should().Be(hinterCallsAfterBuild + 1);
        callbackCalls.Should().Be(1);
        model.EqualityCalls.Should().BeGreaterThan(equalityCallsBeforeRepublish);
        trace.Should().Equal("hub:model", "local:model");

        var readonlyHub = new MessageHub();
        var readonlyVm = ReadonlyComponentVM<ReferenceModel>.Builder()
            .Name("readonly")
            .Services(readonlyHub, new TestDispatcher())
            .Model(model)
            .Build();
        var readonlyTrace = new List<string>();
        readonlyHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Model" })
                readonlyTrace.Add("hub:model");
        });
        readonlyVm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(readonlyVm.Model)) readonlyTrace.Add("local:model");
        };

        readonlyVm.RepublishModel();

        readonlyVm.Model.Should().BeSameAs(model);
        readonlyTrace.Should().Equal("hub:model", "local:model");

        var wrappedHub = new MessageHub();
        var wrapped = ComponentVM<ReferenceModel>.Builder()
            .Name("wrapped")
            .Services(wrappedHub, new TestDispatcher())
            .Model(model)
            .Build();
        var forwarding = new TestForwardingComponentVM<ReferenceModel>(wrapped);
        object? forwardedSender = null;
        var forwardedLocalCount = 0;
        wrappedHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Model" } change)
                forwardedSender = change.SenderObject;
        });
        forwarding.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(forwarding.Model)) forwardedLocalCount++;
        };

        forwarding.RepublishModel();

        forwardedSender.Should().BeSameAs(wrapped);
        forwardedLocalCount.Should().Be(1);

        var nullVm = ComponentVM<ReferenceModel>.Builder()
            .Name("null")
            .Model(model)
            .WithNullServices()
            .Build();
        var nullLocalCount = 0;
        nullVm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(nullVm.Model)) nullLocalCount++;
        };

        nullVm.RepublishModel();

        nullLocalCount.Should().Be(1);

        var disposedHub = new MessageHub();
        var disposedVm = ComponentVM<ReferenceModel>.Builder()
            .Name("disposed")
            .Services(disposedHub, new TestDispatcher())
            .Model(model)
            .Build();
        var disposedHubCount = 0;
        var disposedLocalCount = 0;
        disposedHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { PropertyName: "Model" })
                disposedHubCount++;
        });
        disposedVm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(disposedVm.Model)) disposedLocalCount++;
        };
        disposedVm.Dispose();

        disposedVm.RepublishModel();

        disposedHubCount.Should().Be(0);
        disposedLocalCount.Should().Be(0);

        var reentrantHub = new MessageHub();
        var reentrantVm = ComponentVM<ReferenceModel>.Builder()
            .Name("reentrant")
            .Services(reentrantHub, new TestDispatcher())
            .Model(model)
            .Build();
        var reentered = false;
        var reentrantTrace = new List<string>();
        reentrantHub.Messages.Subscribe(message =>
        {
            if (message is not IPropertyChangedMessage<IComponentVM> { PropertyName: "Model" }) return;
            reentrantTrace.Add("hub:model");
            if (reentered) return;
            reentered = true;
            reentrantVm.RepublishModel();
        });
        reentrantVm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(reentrantVm.Model)) reentrantTrace.Add("local:model");
        };

        reentrantVm.RepublishModel();

        reentrantTrace.Should().Equal("hub:model", "local:model", "hub:model", "local:model");
    }

    // ── CVM-017 — A model equality decides whether an assignment is silent ───

    /// <summary>
    /// CVM-017: with a model equality that compares only Id, a new object with the same Id
    /// and changed content emits nothing and leaves the model, ModeledHint and callback
    /// unchanged; a different Id emits one Model notification per channel and runs the
    /// callback once; the equality receives (current, candidate) (spec/05 §3.4).
    /// </summary>
    [Fact, Trait("Conformance", "CVM-017")]
    public void CVM_017_Model_Equality_Decides_Whether_An_Assignment_Is_Silent()
    {
        var hub = new TestHub();
        var calls = new List<(KeyedModel Current, KeyedModel Candidate)>();
        var callbacks = new List<KeyedModel>();
        var original = new KeyedModel(1, "first");
        var vm = ComponentVM<KeyedModel>.Builder()
            .Name("keyed")
            .Services(hub, new TestDispatcher())
            .Model(original)
            .ModeledHinter(model => $"hint:{model.Text}")
            .ModelEquals((current, candidate) =>
            {
                calls.Add((current, candidate));
                return current.Id == candidate.Id;
            })
            .OnModelChanged(callbacks.Add)
            .Build();
        var hubNotifications = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> { SenderObject: var sender } pcm
                && ReferenceEquals(sender, vm))
                hubNotifications.Add(pcm.PropertyName);
        });
        var localNotifications = new List<string?>();
        vm.PropertyChanged += (_, args) => localNotifications.Add(args.PropertyName);

        var sameId = new KeyedModel(1, "second");
        vm.Model = sameId;

        calls.Should().ContainSingle();
        calls[0].Current.Should().BeSameAs(original);
        calls[0].Candidate.Should().BeSameAs(sameId);
        vm.Model.Should().BeSameAs(original);
        vm.ModeledHint.Should().Be("hint:first");
        callbacks.Should().BeEmpty();
        hubNotifications.Should().BeEmpty();
        localNotifications.Should().BeEmpty();

        var otherId = new KeyedModel(2, "third");
        vm.Model = otherId;

        calls.Should().HaveCount(2);
        calls[1].Current.Should().BeSameAs(original);
        calls[1].Candidate.Should().BeSameAs(otherId);
        vm.Model.Should().BeSameAs(otherId);
        vm.ModeledHint.Should().Be("hint:third");
        callbacks.Should().ContainSingle().Which.Should().BeSameAs(otherId);
        hubNotifications.Count(name => name == "Model").Should().Be(1);
        localNotifications.Count(name => name == "Model").Should().Be(1);
    }

    // ── Mock composite for CVM-006 ────────────────────────────────────────────

    /// <summary>
    /// Minimal mock composite that supports selection for CVM-006 testing.
    /// Implements IParentCompositeVM so it can be assigned to ComponentVMBase.Parent.
    /// </summary>
    private sealed class MockCompositeVM : IParentCompositeVM
    {
        private IComponentVM? _current;

        public bool SupportsChildSelection => true;

        public IComponentVM? Owner => null;

        public IParentCompositeVM? OwnerParent => null;

        public IComponentVM? CurrentChild => _current;

        public void SetCurrent(IComponentVM vm) => _current = vm;

        public void SelectChild(IComponentVM vm) => _current = vm;
        public void DeselectChild(IComponentVM vm) { if (_current == vm) _current = null; }
        public void ChildDisposed(IComponentVM vm) { }
        public bool ContainsChild(IComponentVM vm) => false;
        public ParentTransferToken DetachForTransfer(IComponentVM vm)
            => throw new InvalidOperationException("Selection-only test parent cannot transfer children.");
    }

    private sealed class NotificationProbeVM : ComponentVMBase
    {
        private int _value;

        public NotificationProbeVM(IMessageHub hub)
            : base("probe", "", hub, new TestDispatcher(), null, null)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;

        public int Value
        {
            get => _value;
            set
            {
                if (_value == value) return;
                _value = value;
                NotifyPropertyChanged(nameof(Value));
            }
        }

        public void EmitValueNotification() => NotifyPropertyChanged(nameof(Value));

        public void RaiseLocalValueNotification() => RaisePropertyChanged(nameof(Value));
    }

    private sealed record KeyedModel(int Id, string Text);

    private sealed class ReferenceModel(int value) : IEquatable<ReferenceModel>
    {
        public int Value { get; } = value;

        public int EqualityCalls { get; private set; }

        public bool Equals(ReferenceModel? other)
        {
            EqualityCalls++;
            return other is not null && Value == other.Value;
        }

        public override bool Equals(object? obj) => Equals(obj as ReferenceModel);

        public override int GetHashCode() => Value;
    }

    private sealed class TestForwardingComponentVM<M>(IComponentVM<M> wrapped)
        : ForwardingComponentVM<M>(wrapped)
    {
    }
}
