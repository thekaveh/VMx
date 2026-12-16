using FluentAssertions;
using VMx.Components;
using VMx.Messages;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Components;

/// <summary>
/// Unit tests for the optional model equality of <see cref="ComponentVM{M}"/> through the
/// protected constructor, <see cref="ComponentVMOptions{M}"/> and the builder (spec/05 §3.4).
/// Conformance-level tests live in VMx.Conformance.Tests.
/// </summary>
public class ComponentVMModelEqualityTests
{
    private sealed record Item(int Id, string Text);

    private sealed class ProbeVM : ComponentVMBaseOfM<Item>
    {
        public ProbeVM(Item model, Func<Item, Item, bool>? modelEquals, Action<Item>? onModelChanged = null)
            : base("probe", "probe", model, item => item.Text, modelEquals, onModelChanged,
                new TestHub(), new TestDispatcher(), null, null, false)
        {
        }

        public override ViewModelType Type => ViewModelType.Component;

        public Item Current
        {
            get => ModelValue;
            set => ModelValue = value;
        }
    }

    [Fact]
    public void Constructor_Equality_Decides_Whether_An_Assignment_Is_Silent()
    {
        var calls = new List<(Item Current, Item Candidate)>();
        var callbacks = new List<Item>();
        var original = new Item(1, "first");
        var vm = new ProbeVM(original,
            (current, candidate) =>
            {
                calls.Add((current, candidate));
                return current.Id == candidate.Id;
            },
            callbacks.Add);
        var events = new List<string?>();
        vm.PropertyChanged += (_, args) => events.Add(args.PropertyName);

        vm.Current = new Item(1, "second");

        calls.Should().ContainSingle();
        calls[0].Current.Should().BeSameAs(original);
        vm.Current.Should().BeSameAs(original);
        vm.ModeledHint.Should().Be("first");
        events.Should().BeEmpty();
        callbacks.Should().BeEmpty();
    }

    [Fact]
    public void Constructor_Null_Equality_Uses_The_Default_Equality()
    {
        // Item is a record, so the default equality compares Text as well as Id.
        var vm = new ProbeVM(new Item(1, "first"), null);
        var events = new List<string?>();
        vm.PropertyChanged += (_, args) => events.Add(args.PropertyName);

        vm.Current = new Item(1, "second");
        events.Should().Contain("Model");

        events.Clear();
        vm.Current = new Item(1, "second");
        events.Should().BeEmpty("an equal record under the default equality is silent");
    }

    [Fact]
    public void Builder_Equality_Decides_Whether_An_Assignment_Is_Silent_And_Notifies_When_It_Is_Not()
    {
        var hub = new TestHub();
        var calls = 0;
        var callbacks = new List<Item>();
        var original = new Item(1, "first");
        var vm = ComponentVM<Item>.Builder()
            .Name("builder")
            .Services(hub, new TestDispatcher())
            .Model(original)
            .ModeledHinter(item => item.Text)
            .ModelEquals((current, candidate) => { calls++; return current.Id == candidate.Id; })
            .OnModelChanged(callbacks.Add)
            .Build();
        var hubMessages = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<IComponentVM> pcm) hubMessages.Add(pcm.PropertyName);
        });
        var localEvents = new List<string?>();
        vm.PropertyChanged += (_, args) => localEvents.Add(args.PropertyName);

        vm.Model = new Item(1, "second");

        calls.Should().Be(1);
        vm.Model.Should().BeSameAs(original);
        vm.ModeledHint.Should().Be("first");
        hubMessages.Should().BeEmpty();
        localEvents.Should().BeEmpty();
        callbacks.Should().BeEmpty();

        vm.Model = new Item(2, "third");

        calls.Should().Be(2);
        vm.ModeledHint.Should().Be("third");
        hubMessages.Should().Contain("Model");
        localEvents.Should().Contain("Model");
        callbacks.Should().ContainSingle();
    }

    [Fact]
    public void Options_Equality_Is_Used_By_The_Created_VM()
    {
        var calls = 0;
        var original = new Item(1, "first");
        var vm = ComponentVM<Item>.Create(new ComponentVMOptions<Item>
        {
            Name = "options",
            Model = original,
            Hub = new TestHub(),
            Dispatcher = new TestDispatcher(),
            ModeledHinter = item => item.Text,
            ModelEquals = (current, candidate) => { calls++; return current.Id == candidate.Id; },
        });
        var events = new List<string?>();
        vm.PropertyChanged += (_, args) => events.Add(args.PropertyName);

        vm.Model = new Item(1, "second");

        calls.Should().Be(1);
        vm.Model.Should().BeSameAs(original);
        events.Should().BeEmpty();
    }

    [Fact]
    public void Throwing_Constructor_Equality_Reaches_The_Caller_And_Leaves_The_Model_Unchanged()
    {
        var original = new Item(1, "first");
        var vm = new ProbeVM(original, (_, _) => throw new InvalidOperationException("equality failed"));
        var events = new List<string?>();
        vm.PropertyChanged += (_, args) => events.Add(args.PropertyName);

        var assign = () => vm.Current = new Item(2, "second");

        assign.Should().Throw<InvalidOperationException>().WithMessage("equality failed");
        vm.Current.Should().BeSameAs(original);
        vm.ModeledHint.Should().Be("first");
        events.Should().BeEmpty();
    }

    [Fact]
    public void Throwing_Builder_Equality_Reaches_The_Caller_And_Leaves_The_Model_Unchanged()
    {
        var hub = new TestHub();
        var original = new Item(1, "first");
        var callbacks = new List<Item>();
        var vm = ComponentVM<Item>.Builder()
            .Name("throwing")
            .Services(hub, new TestDispatcher())
            .Model(original)
            .ModeledHinter(item => item.Text)
            .ModelEquals((_, _) => throw new InvalidOperationException("equality failed"))
            .OnModelChanged(callbacks.Add)
            .Build();
        var hubMessages = 0;
        hub.Messages.Subscribe(_ => hubMessages++);
        var events = new List<string?>();
        vm.PropertyChanged += (_, args) => events.Add(args.PropertyName);

        var assign = () => vm.Model = new Item(2, "second");

        assign.Should().Throw<InvalidOperationException>().WithMessage("equality failed");
        vm.Model.Should().BeSameAs(original);
        vm.ModeledHint.Should().Be("first");
        hubMessages.Should().Be(0);
        events.Should().BeEmpty();
        callbacks.Should().BeEmpty();
    }

    [Fact]
    public void Construction_And_Republish_Do_Not_Call_The_Equality()
    {
        var calls = 0;
        var vm = ComponentVM<Item>.Builder()
            .Name("construct")
            .Services(new TestHub(), new TestDispatcher())
            .Model(new Item(1, "first"))
            .ModelEquals((_, _) => { calls++; return true; })
            .Build();

        vm.RepublishModel();

        calls.Should().Be(0);
    }
}
