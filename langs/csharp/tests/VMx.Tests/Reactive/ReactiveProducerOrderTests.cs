using FluentAssertions;
using VMx.Components;
using VMx.Forwarding;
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
/// Producer order at every view-model send path (R9.8), the flush before
/// Disposed (R9.5), and the publication hold with the development bound of a
/// flush under it (R15.2, R9.6), with native tracking on. Ported from the
/// prototype: fix-r1 "R9.8 producer order", fix-r2 "a write by a hub observer
/// during a publication", and O1, O1b, O3, O4 (attack-r1-ordering) and OR5c,
/// OR7 (attack-r2-ordering). A hub observer of a registered announcement takes
/// the place of effect(), which arrives with #2148, so that the observer runs
/// while a graph drain is active.
/// </summary>
[Collection("Reactive")]
public sealed class ReactiveProducerOrderTests : NativeTrackingTests
{
    /// <summary>A component with registered state <c>Ready</c> that its construct hook sets.</summary>
    private sealed class ReadyVM : RegisteringVM
    {
        private readonly State<bool> _ready;

        internal ReadyVM(IMessageHub hub, string name) : base(name, hub) => _ready = ObservableState("Ready", false);

        protected override void OnConstruct()
        {
            _ready.Value = true;
            base.OnConstruct();
        }
    }

    /// <summary>A component whose construct hook notifies <c>Ready</c> by hand.</summary>
    private sealed class HandReadyVM(IMessageHub hub, string name) : RegisteringVM(name, hub)
    {
        protected override void OnConstruct()
        {
            NotifyPropertyChanged("Ready");
            base.OnConstruct();
        }
    }

    /// <summary>A forwarding decorator with registered state <c>Extra</c>, announced through the wrapped VM.</summary>
    private sealed class ExtraVM : ForwardingComponentVM<string>
    {
        private readonly State<int> _extra;

        internal ExtraVM(IComponentVM<string> wrapped) : base(wrapped) => _extra = ObservableState(nameof(Extra), 0);

        public int Extra
        {
            get => _extra.Value;
            set => _extra.Value = value;
        }
    }

    /// <summary>A hub that throws from <c>Send</c> while <see cref="Failing"/> is set.</summary>
    private sealed class FailingHub(MessageHub inner) : IMessageHub
    {
        internal bool Failing { get; set; } = true;

        public IObservable<IMessage> Messages => inner.Messages;

        public void Send<TMessage>(TMessage message) where TMessage : IMessage
        {
            if (Failing) throw new InvalidOperationException("hub failed");
            inner.Send(message);
        }
    }

    // ── Producer order at each send path (R9.8) ─────────────────────────────

    [Theory]
    [InlineData("helper", "sender.Ping")]
    [InlineData("status", "sender:Constructing")]
    [InlineData("model", "sender.Model")]
    [InlineData("composite collection", "sender:Add")]
    [InlineData("group collection", "sender:Add")]
    [InlineData("tree structure", "sender:Added")]
    [InlineData("tree property", "sender.Children")]
    [InlineData("resource state", "sender.State")]
    public void A_Direct_Send_Delivers_The_Queued_Announcements_Before_It_Across_Producers(string path, string send)
    {
        // R9.8 (fix-r1 "R9.8 producer order"): the sender's computed is queued
        // after the source's state, so the sender's flush delivers both, in
        // queue order, before its send.
        var hub = new MessageHub();
        var source = new MixedVM(hub, "source");
        var trigger = new MixedVM(hub, "trigger");
        var (sender, act) = Sender(hub, path);
        sender.Computed("Doubled", () => source.N * 2);
        ReactiveGraph.Activate(sender);
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            // Settles; the announcements wait in the graph queue, as a drain is active.
            source.N = 1;
            act();
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Take(4).Should().Equal("trigger.N", "source.N", "sender.Doubled", send);
    }

    [Fact]
    public void The_Local_Only_Raise_Delivers_The_Queued_Announcements_Before_It()
    {
        // R9.8: RaisePropertyChanged is a send outside the graph; the order shows on the local events.
        var hub = new MessageHub();
        var source = new MixedVM(hub, "source");
        var sender = new MixedVM(hub, "sender");
        var trigger = new MixedVM(hub, "trigger");
        sender.Computed("Doubled", () => source.N * 2);
        ReactiveGraph.Activate(sender);
        var local = new List<string>();
        source.PropertyChanged += (_, args) => local.Add($"source~{args.PropertyName}");
        sender.PropertyChanged += (_, args) => local.Add($"sender~{args.PropertyName}");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            source.N = 1;
            sender.Raise();
        });

        trigger.N = 2;
        local.Should().Equal("source~N", "sender~Doubled", "sender~Raised");
    }

    /// <summary>A sender of the kind that <paramref name="path"/> names, and its direct send.</summary>
    private static (ComponentVMBase Sender, Action Send) Sender(IMessageHub hub, string path)
    {
        switch (path)
        {
            case "helper":
                {
                    var vm = new MixedVM(hub, "sender");
                    return (vm, vm.Ping);
                }
            case "status":
                {
                    var vm = new MixedVM(hub, "sender");
                    return (vm, vm.Construct);
                }
            case "model":
                {
                    var vm = ComponentVM<string>.Builder().Name("sender").Services(hub, new TestDispatcher()).Model("a").Build();
                    return (vm, () => vm.Model = "b");
                }
            case "composite collection":
                {
                    var list = List(hub, "sender");
                    return (list, () => list.Add(Row(hub, "row")));
                }
            case "group collection":
                {
                    var group = Group(hub, "sender");
                    return (group, () => group.Add(Row(hub, "row")));
                }
            case "tree structure":
                {
                    var node = new Node(hub, "sender");
                    return (node, () => node.AddChild(new Node(hub, "child")));
                }
            case "tree property":
                {
                    var node = new Node(hub, "sender", _ => [new Node(hub, "child")]);
                    _ = node.Children;
                    return (node, node.InvalidateChildren);
                }
            default:
                {
                    var vm = new AsyncResourceVM<string>(
                        "sender", _ => new TaskCompletionSource<string>().Task, hub, new TestDispatcher());
                    return (vm, () => _ = vm.LoadAsync());
                }
        }
    }

    [Fact]
    public void The_Child_Of_A_Structural_Call_Flushes_Before_Its_Own_Parent_Send()
    {
        // R9.8: the child's HierarchicalParent message is a send of the child.
        var hub = new MessageHub();
        var source = new MixedVM(hub, "source");
        var trigger = new MixedVM(hub, "trigger");
        var root = new Node(hub, "root");
        var child = new Node(hub, "child");
        child.Computed("Doubled", () => source.N * 2);
        ReactiveGraph.Activate(child);
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            source.N = 1;
            root.AddChild(child);
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Should().Equal("trigger.N", "root:Added", "source.N", "child.Doubled", "child.HierarchicalParent");
    }

    [Fact]
    public void A_Send_Of_A_View_Model_Also_Flushes_The_Forwarding_Decorators_That_Send_Through_It()
    {
        // R9.8, R3.8: a decorator's announcements name the wrapped view-model as their sender.
        var hub = new MessageHub();
        var doc = ComponentVM<string>.Builder().Name("doc").Services(hub, new TestDispatcher()).Model("a").Build();
        var decorated = new ExtraVM(doc);
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            decorated.Extra = 1;
            doc.RepublishModel();
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Should().Equal("trigger.N", "doc.Extra", "doc.Model");
    }

    [Fact]
    public void O1_A_View_Model_Constructed_During_A_Graph_Drain_Announces_Its_Hook_Write_Before_Constructed()
    {
        // R9.8 (attack-r1-ordering O1).
        var hub = new MessageHub();
        var trigger = new MixedVM(hub, "trigger");
        var reactive = new ReadyVM(hub, "reactive");
        var hand = new HandReadyVM(hub, "hand");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            hand.Construct();
            reactive.Construct();
        });
        var log = hub.Log();
        // The hook's write waits in the queue; the flush before Constructed is assigned delivers it.
        var seen = new List<ConstructionStatus>();
        reactive.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Ready") seen.Add(reactive.Status);
        };

        trigger.N = 2;
        log.Of("hand").Should().Equal("hand:Constructing", "hand.Ready", "hand:Constructed");
        log.Of("reactive").Should().Equal("reactive:Constructing", "reactive.Ready", "reactive:Constructed");
        seen.Should().Equal(ConstructionStatus.Constructing);
    }

    [Fact]
    public void O1b_The_Same_Construct_At_Top_Level_Keeps_That_Order()
    {
        // R9.8 (attack-r1-ordering O1b).
        var hub = new MessageHub();
        var reactive = new ReadyVM(hub, "reactive");
        var log = hub.Log();
        var seen = new List<ConstructionStatus>();
        reactive.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Ready") seen.Add(reactive.Status);
        };

        reactive.Construct();
        log.Should().Equal("reactive:Constructing", "reactive.Ready", "reactive:Constructed");
        seen.Should().Equal(ConstructionStatus.Constructing);
    }

    [Fact]
    public void OR5c_Control_The_Same_Run_With_Hand_Written_Sends_Only_Gives_Mirror_Other_Legacy()
    {
        // R9.8 (attack-r2-ordering OR5c).
        var hub = new MessageHub();
        var hand = new MixedVM(hub, "hand");
        hub.OnHub(hand, "Mirror", () => hand.Notify("Other"));
        var log = hub.Log();

        hand.Notify("Mirror");
        hand.Notify("Legacy");
        log.Should().Equal("hand.Mirror", "hand.Other", "hand.Legacy");
    }

    [Fact]
    public void A_Status_Transition_Flushes_Before_The_Status_Is_Assigned()
    {
        // R9.8, R15.2, R13.1 step 1: the flushed observers read the status before the transition.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        var trigger = new MixedVM(hub, "trigger");
        var seen = new List<ConstructionStatus>();
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.N)) seen.Add(vm.Status);
        };
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.N = 7;
            vm.Construct();
        });
        var log = hub.Log();

        trigger.N = 2;
        seen.Should().Equal(ConstructionStatus.Destructed);
        log.Of("vm").Should().Equal("vm.N", "vm:Constructing", "vm:Constructed");
    }

    [Fact]
    public void A_Container_And_A_Resource_Commit_Before_Their_Flush_So_The_Flushed_Observers_Read_Them_Fresh()
    {
        // R9.8, R15.2.
        var hub = new MessageHub();
        var list = List(hub);
        var label = list.ObservableState("Label", "");
        var query = new AsyncResourceVM<string>(
            "query", _ => new TaskCompletionSource<string>().Task, hub, new TestDispatcher());
        var note = query.ObservableState("Note", "");
        var count = new Watch<int>(hub, () => list.Count, "count");
        var state = new Watch<AsyncResourceStatus>(hub, () => query.State.Status, "state");
        var seen = new List<string>();
        list.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Label") seen.Add($"count={count.Value}");
        };
        query.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Note") seen.Add($"state={state.Value}");
        };
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            label.Value = "x";
            list.Add(Row(hub, "a"));
            note.Value = "y";
            _ = query.LoadAsync();
        });

        trigger.N = 2;
        seen.Should().Equal("count=1", "state=Loading");

        // The cancellation commits the state that its helper call publishes before that call's flush.
        var cancel = new MixedVM(hub, "cancel");
        hub.OnHub(cancel, nameof(cancel.N), () =>
        {
            note.Value = "z";
            query.Cancel();
        });
        cancel.N = 1;
        seen.Should().Equal("count=1", "state=Loading", "state=Idle");
    }

    [Fact]
    public void A_Tree_Node_Whose_Flush_Disposes_It_Sends_Nothing_More()
    {
        // R9.8, spec/02 invariant 3.
        var hub = new MessageHub();
        var root = new Node(hub, "root");
        var tag = root.ObservableState("Tag", "");
        var child = new Node(hub, "child");
        root.AddChild(child);
        root.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == "Tag") root.Dispose();
        };
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            tag.Value = "x";
            root.RemoveChild(child);
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Of("root").Should().Equal("root.Tag", "root:Disposed");
    }

    [Fact]
    public void A_Status_Transition_Whose_Flush_Disposes_The_View_Model_Publishes_Nothing_More()
    {
        // R9.8.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.N)) vm.Dispose();
        };
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.N = 7;
            NativeSupport.ThrownBy(vm.Construct).Should().BeOfType<StatusTransitionException>();
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Of("vm").Should().Equal("vm.N", "vm:Disposed");
        vm.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void A_Helper_Call_Or_A_Local_Raise_Whose_Flush_Disposes_The_View_Model_Delivers_Nothing()
    {
        // R9.8.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        var local = new List<string>();
        vm.PropertyChanged += (_, args) =>
        {
            local.Add(args.PropertyName!);
            if (args.PropertyName == nameof(vm.N)) vm.Dispose();
        };
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.N = 7;
            vm.Ping();
            vm.Raise();
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Of("vm").Should().Equal("vm.N", "vm:Disposed");
        local.Should().Equal("N", "Status", "IsConstructed");
    }

    // ── R9.5 disposal ───────────────────────────────────────────────────────

    [Fact]
    public void The_Queued_Announcements_Reach_The_Hub_Before_Disposed_And_Nothing_Of_The_View_Model_After_It()
    {
        // R9.5.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.N = 5;
            vm.Dispose();
        });
        hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage && ReferenceEquals(message.SenderObject, vm)) vm.N = 9;
        });
        var log = hub.Log();

        trigger.N = 2;
        log.Of("vm").Should().Equal("vm.N", "vm:Disposed");
        vm.N.Should().Be(5);
    }

    [Fact]
    public void A_Disposal_That_Flushes_Admits_No_Lifecycle_Transition_From_The_Flushed_Observers()
    {
        // R9.5, spec/02 §7.2: hook admission closes before the flush.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        var attempts = new List<Exception?>();
        vm.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(vm.N)) attempts.Add(NativeSupport.ThrownBy(vm.Construct));
        };
        var trigger = new MixedVM(hub, "trigger");
        hub.OnHub(trigger, nameof(trigger.N), () =>
        {
            vm.N = 5;
            vm.Dispose();
        });
        var log = hub.Log();

        trigger.N = 2;
        attempts.Should().ContainSingle().Which.Should().BeOfType<StatusTransitionException>();
        log.Of("vm").Should().Equal("vm.N", "vm:Disposed");
        vm.Status.Should().Be(ConstructionStatus.Disposed);
    }

    [Fact]
    public void A_Disposal_That_A_Hub_Observer_Of_Constructing_Queues_Comes_After_The_Announcements_Queued_Before_It()
    {
        // R9.5, R9.8: the observer runs inside the Constructing publication,
        // which holds the drain; Disposed is queued behind that delivery.
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "vm");
        hub.Messages.Subscribe(message =>
        {
            if (message is IConstructionStatusChangedMessage { Status: ConstructionStatus.Constructing } &&
                ReferenceEquals(message.SenderObject, vm))
            {
                vm.N = 5;
                vm.Dispose();
            }
        });
        var log = hub.Log();

        vm.Construct();
        log.Should().Equal("vm:Constructing", "vm.N", "vm:Disposed");
        vm.N.Should().Be(5);
    }

    // ── The publication hold (R15.2) ────────────────────────────────────────

    [Fact]
    public void Fix_R2_A_Write_By_A_Hub_Observer_During_A_Publication_Is_Announced_After_The_Library_Local_Emission()
    {
        // R15.2 (fix-r2 "a write by a hub observer during a publication").
        var hub = new MessageHub();
        var mirror = new MixedVM(hub, "mirror");
        var legacy = new MixedVM(hub, "legacy");
        var order = new List<string>();
        hub.OnHub(legacy, "Ping", () => mirror.N = 1);
        legacy.PropertyChanged += (_, args) => order.Add($"legacy:{args.PropertyName}");
        mirror.PropertyChanged += (_, args) => order.Add($"mirror:{args.PropertyName}");

        legacy.Ping();
        order.Should().Equal("legacy:Ping", "mirror:N");
    }

    [Fact]
    public void OR7_Inside_A_Hub_Batch_The_Reactive_And_Hand_Written_Sends_Of_A_View_Model_Keep_Statement_Order()
    {
        // R15.2, R9.8 (attack-r2-ordering OR7).
        var hub = new MessageHub();
        var vm = new MixedVM(hub, "mixed");
        var b = vm.ObservableState("B", 0);
        var log = hub.Log();

        hub.Batch(() =>
        {
            vm.N = 1;
            vm.Ping();
            b.Value = 2;
            log.Should().BeEmpty();
        });
        log.Should().Equal("mixed.N", "mixed.Ping", "mixed.B");
    }

    [Fact]
    public void O3_Inside_A_Hub_Batch_With_A_Re_Entrant_Local_Observer_The_Hub_Later_Delivers_In_The_Local_Order()
    {
        // R9.7, R8.3 (attack-r1-ordering O3).
        var hub = new MessageHub();
        var pair = new RegisteringVM("pair", hub);
        var a = pair.ObservableState("A", 0);
        var b = pair.ObservableState("B", 0);
        pair.Computed("Sum", () => a.Value + b.Value);
        var local = new List<string>();
        pair.PropertyChanged += (_, args) =>
        {
            local.Add($"pair.{args.PropertyName}");
            if (args.PropertyName == "A" && b.Value == 0) b.Value = 1;
        };
        var log = hub.Log();

        hub.Batch(() =>
        {
            a.Value = 1;
            log.Should().BeEmpty();
        });
        local.Should().Equal("pair.A", "pair.Sum", "pair.B", "pair.Sum");
        log.Should().Equal(local);
    }

    [Fact]
    public void O4_One_Write_Announces_Across_View_Models_By_Height_Then_Creation_Order()
    {
        // R8.1 (attack-r1-ordering O4).
        var hub = new MessageHub();
        var settings = new RegisteringVM("settings", hub);
        var theme = settings.ObservableState("Theme", "light");
        RegisteringVM Item(string name)
        {
            var item = new RegisteringVM(name, hub);
            var label = item.Computed("Label", () => $"{name}:{theme.Value}");
            item.Computed("Badge", () => label.Value.ToUpperInvariant());
            return item;
        }
        var second = Item("itemB");
        var first = Item("itemA");
        ReactiveGraph.Activate(first);
        ReactiveGraph.Activate(second);
        var log = hub.Log();

        theme.Value = "dark";
        log.Should().Equal("settings.Theme", "itemB.Label", "itemA.Label", "itemB.Badge", "itemA.Badge");
    }

    [Fact]
    public void A_Publication_Whose_Delivery_Throws_Releases_Its_Hold()
    {
        // R15.2.
        var inner = new MessageHub();
        var failing = new FailingHub(inner);
        var legacy = new MixedVM(failing, "legacy");
        var source = new MixedVM(inner, "source");
        var log = inner.Log();

        NativeSupport.ThrownBy(legacy.Ping).Should().BeOfType<InvalidOperationException>()
            .Which.Message.Should().Be("hub failed");
        failing.Failing = false;
        source.N = 3;
        log.Should().Equal("source.N");
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Drain_That_A_Publication_Held_Takes_The_Bound_Owner_Of_The_First_Write_That_Asked_For_It()
    {
        // R19.11, R9.6.
        ReactiveGraph.DevelopmentDiagnostics = null;
        var legacy = new MixedVM(new MessageHub(developmentDiagnostics: true), "legacy");
        var quiet = new MixedVM(new MessageHub(developmentDiagnostics: false), "quiet");
        var loud = new MixedVM(new MessageHub(developmentDiagnostics: true), "loud");
        quiet.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(quiet.N) && quiet.N < 12_000) quiet.N += 1;
        };
        legacy.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != "Ping") return;
            // The first write: the bound owner of the held drain has no bound.
            quiet.N = 1;
            loud.N = 1;
        };

        NativeSupport.ThrownBy(legacy.Ping).Should().BeNull();
        quiet.N.Should().Be(12_000);
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Producer_Flush_Under_A_Publication_Hold_Counts_Toward_The_Bound_Of_The_Held_Drain(bool diagnostics)
    {
        // R9.6, R9.8: each delivery of p.N that p's flush makes writes p.N again.
        ReactiveGraph.DevelopmentDiagnostics = diagnostics;
        var hub = new MessageHub(developmentDiagnostics: false);
        var legacy = new MixedVM(hub, "legacy");
        var p = new MixedVM(hub, "p");
        legacy.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName != "Ping") return;
            p.N = 1;
            p.Ping();
        };
        p.PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(p.N) && p.N < 12_000) p.N += 1;
        };

        var error = NativeSupport.ThrownBy(legacy.Ping);
        if (diagnostics)
        {
            error.Should().BeOfType<ReactiveOverflowException>()
                .Which.Message.Should().Contain("cycle involving: MixedVM(p).N x10001");
        }
        else
        {
            error.Should().BeNull();
            p.N.Should().Be(12_000);
        }
        ReactiveGraph.IsIdle.Should().BeTrue();
    }
}
