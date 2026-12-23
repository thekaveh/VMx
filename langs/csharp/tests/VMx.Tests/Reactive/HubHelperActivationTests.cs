using System.Reactive.Linq;
using FluentAssertions;
using VMx.Forms;
using VMx.Forwarding;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// Trigger (f) (R4.2): a subscription to a hub helper activates the view-model
/// that it names as the sender. The trigger needs no switch.
/// </summary>
[Collection("Reactive")]
public sealed class HubHelperActivationTests : NativeTrackingTests
{
    /// <summary>A store-like view-model: never constructed and never observed locally.</summary>
    private sealed class SettingsVM : LabelVM
    {
        private readonly State<string> _unit;
        private readonly Computed<string> _unitLabel;

        internal SettingsVM(IMessageHub hub) : base(hub, "settings")
        {
            _unit = ObservableState(nameof(Unit), "s");
            _unitLabel = Computed(nameof(UnitLabel), () =>
            {
                Evaluations++;
                return Unit == "s" ? "seconds" : "milliseconds";
            });
        }

        internal int Evaluations { get; private set; }

        public string Unit
        {
            get => _unit.Value;
            set => _unit.Value = value;
        }

        public string UnitLabel => _unitLabel.Value;
    }

    /// <summary>A decorator with a computed of its own over the wrapped view-model.</summary>
    private sealed class SettingsDecorator : ForwardingComponentVM<int>
    {
        private readonly Computed<string> _shout;

        internal SettingsDecorator(SettingsVM wrapped) : base(wrapped)
        {
            Settings = wrapped;
            _shout = Computed(nameof(Shout), () => wrapped.UnitLabel.ToUpperInvariant());
        }

        internal SettingsVM Settings { get; }

        public string Shout => _shout.Value;

        public string UnitLabel => Settings.UnitLabel;
    }

    /// <summary>A hub without the sender route: the helpers filter its whole stream.</summary>
    private sealed class PlainHub(MessageHub hub) : IMessageHub
    {
        public IObservable<IMessage> Messages => hub.Messages;

        public void Send<TMessage>(TMessage message) where TMessage : IMessage => hub.Send(message);
    }

    /// <summary>The helpers by name: each returns a cold stream of its deliveries for the property <c>UnitLabel</c>.</summary>
    private static readonly Dictionary<string, Func<IMessageHub, SettingsVM, IObservable<object>>> s_streams = new()
    {
        ["WhenPropertyChanged"] = (hub, vm) => hub.WhenPropertyChanged(vm, nameof(vm.UnitLabel)),
        ["WhenPropertyChanged (names)"] = (hub, vm) => hub.WhenPropertyChanged(vm, nameof(vm.Label), nameof(vm.UnitLabel)),
        ["PropertyValueChangedMessagesFor"] = (hub, vm) => hub.PropertyValueChangedMessagesFor(vm, source => source.UnitLabel),
    };

    public static TheoryData<string, bool> Streams()
    {
        var data = new TheoryData<string, bool>();
        foreach (var name in s_streams.Keys)
        {
            data.Add(name, true);
            data.Add(name, false);
        }
        return data;
    }

    [Theory]
    [MemberData(nameof(Streams))]
    public void A_Subscription_Activates_The_Sender_And_The_Call_Does_Not(string helper, bool nativeTracking)
    {
        // R4.2 (f): the baseline is one evaluation, also for a second subscription.
        ReactiveGraph.NativeTracking = nativeTracking;
        var hub = new MessageHub();
        var settings = new SettingsVM(hub);
        var seen = new List<string>();

        var stream = s_streams[helper](hub, settings);
        settings.IsActivated().Should().BeFalse();
        settings.Evaluations.Should().Be(0);
        stream.Subscribe(_ => seen.Add(settings.UnitLabel));
        stream.Subscribe(_ => { });
        settings.IsActivated().Should().BeTrue();
        settings.Evaluations.Should().Be(1);

        settings.Unit = "ms";
        settings.Status.Should().Be(ConstructionStatus.Destructed);
        seen.Should().Equal("milliseconds");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void SubscribeValue_Activates_The_Sender_Before_Its_First_Read(bool nativeTracking)
    {
        // R4.2 (f): so the first read is memoized, and a later change reaches the callback.
        ReactiveGraph.NativeTracking = nativeTracking;
        var settings = new SettingsVM(new MessageHub());
        var activated = new List<bool>();
        var changes = new List<string>();
        using var subscription = settings.SubscribeValue(
            vm =>
            {
                activated.Add(vm.IsActivated());
                return vm.UnitLabel;
            },
            (current, previous) => changes.Add($"{previous} {current}"));
        settings.Evaluations.Should().Be(1);

        settings.Unit = "ms";
        activated.Should().OnlyContain(value => value).And.NotBeEmpty();
        changes.Should().Equal("seconds milliseconds");
    }

    [Theory]
    [InlineData(true)]
    [InlineData(false)]
    public void A_Decorator_As_The_Sender_Activates_The_View_Model_It_Wraps_And_Itself(bool routed)
    {
        // R3.8, R4.2 (f): for each of the four helpers, also through a hub without the sender route.
        var hub = new MessageHub();
        IMessageHub used = routed ? hub : new PlainHub(hub);
        var subscribe = new Dictionary<string, Func<SettingsDecorator, Action, IDisposable>>
        {
            ["WhenPropertyChanged"] = (vm, seen) => used.WhenPropertyChanged(vm, nameof(vm.Shout)).Subscribe(_ => seen()),
            ["WhenPropertyChanged (names)"] = (vm, seen) => used.WhenPropertyChanged(vm, nameof(vm.Shout), "Other").Subscribe(_ => seen()),
            ["PropertyValueChangedMessagesFor"] = (vm, seen) =>
                used.PropertyValueChangedMessagesFor(vm, source => source.Shout).Subscribe(_ => seen()),
            ["SubscribeValue"] = (vm, seen) => vm.SubscribeValue(source => source.Shout, (_, _) => seen()),
        };
        foreach (var (name, attach) in subscribe)
        {
            var decorator = new SettingsDecorator(new SettingsVM(hub));
            var seen = 0;
            using var subscription = attach(decorator, () => seen++);
            decorator.Settings.IsActivated().Should().BeTrue(name);
            decorator.Settings.Evaluations.Should().Be(1, name);

            decorator.Settings.Unit = "ms";
            seen.Should().Be(1, name);
            decorator.Shout.Should().Be("MILLISECONDS", name);
        }
    }

    [Fact]
    public void A_Sender_That_Is_No_View_Model_Activates_Nothing_And_Its_Messages_Arrive()
    {
        // R4.2 (f): a form, a string and a boxed number, which names itself by reference.
        var hub = new MessageHub();
        var bystander = new SettingsVM(hub);
        var form = new FormVM<string>("a", _ => Task.CompletedTask, hub, snapshotter: model => model);
        object number = 5;
        var seen = new List<string>();
        foreach (var sender in new object[] { form, "legacy", number })
        {
            hub.WhenPropertyChanged(sender, "Model").Subscribe(message => seen.Add($"{message.PropertyName}"));
            hub.WhenPropertyChanged(sender, "Model", "Other").Subscribe(message => seen.Add($"{message.PropertyName}"));
        }

        form.SetModel("b");
        hub.Send(PropertyChangedMessage<object>.Create("legacy", "legacy", "Model"));
        hub.Send(PropertyChangedMessage<object>.Create(number, "number", "Model"));
        seen.Should().Equal(Enumerable.Repeat("Model", 6));
        hub.PropertyValueChangedMessagesFor("text", text => text.Length).Subscribe(length => seen.Add($"{length}"));
        hub.Send(PropertyChangedMessage<object>.Create("text", "text", "Length"));
        seen.Last().Should().Be("4");
        bystander.Evaluations.Should().Be(0);
        ReactiveGraph.IsIdle.Should().BeTrue();
    }

    [Fact]
    public void A_Subscription_Inside_An_Evaluation_Activates_As_The_Event_Does()
    {
        // R4.2, R5.7: only the activation entry itself is refused there.
        var hub = new MessageHub();
        var settings = new SettingsVM(hub);
        var reader = new Watch<int>(hub, () =>
        {
            hub.WhenPropertyChanged(settings, nameof(settings.UnitLabel)).Subscribe(_ => { }).Dispose();
            return 1;
        }, "reader");

        reader.Value.Should().Be(1);
        settings.IsActivated().Should().BeTrue();
    }

    [Fact]
    public async Task A_Baseline_That_Waits_On_An_Rx_Query_Completes()
    {
        // The activation runs before the subscription enters Rx: inside its
        // current-thread scheduler this baseline would wait for itself without end.
        var hub = new MessageHub();
        var inner = new WaitingVM(hub);
        var subscription = Task.Run(() => hub.WhenPropertyChanged(inner, nameof(inner.Sum)).Subscribe(_ => { }));
        (await Task.WhenAny(subscription, Task.Delay(TimeSpan.FromSeconds(10)))).Should().BeSameAs(subscription);
        inner.Sum.Should().Be(6);
    }

    private sealed class WaitingVM : RegisteringVM
    {
        private readonly Computed<int> _sum;

        internal WaitingVM(IMessageHub hub) : base("waiting", hub)
            => _sum = Computed(nameof(Sum), () => Observable.Range(1, 3).Sum().Wait());

        public int Sum => _sum.Value;
    }
}
