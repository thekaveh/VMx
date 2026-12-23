using FluentAssertions;
using VMx.Components;
using VMx.Forwarding;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;

namespace VMx.Tests.Reactive;

// R15.1 to R15.4, R5.7, R9.8 and R4.2 (f): support for the phase 3b tests of
// native nodes in the library classes that are no view-model, Read() and the
// hub helpers.

/// <summary>A view-model that notifies <c>Count</c> by hand.</summary>
internal sealed class LegacyVM(IMessageHub hub, string name = "legacy") : RegisteringVM(name, hub)
{
    public int Count { get; private set; }

    /// <summary>Changes <c>Count</c> and sends it through the helper.</summary>
    internal void Bump()
    {
        Count++;
        NotifyPropertyChanged(nameof(Count));
    }

    /// <summary>Changes <c>Count</c> and raises it on the VM-local surface only.</summary>
    internal void BumpLocally()
    {
        Count++;
        RaisePropertyChanged(nameof(Count));
    }

    internal void Notify(string name) => NotifyPropertyChanged(name);
}

/// <summary>A wrapped view-model whose <c>Label</c> is a plain property that it sends by hand.</summary>
internal class LabelVM(IMessageHub hub, string name = "inner")
    : ComponentVMBaseOfM<int>(name, 0, hub, new TestDispatcher()), IComponentVM<int>
{
    public override ViewModelType Type => ViewModelType.Component;

    public int Model
    {
        get => ModelValue;
        set => ModelValue = value;
    }

    public virtual string Label { get; protected set; } = "inner";

    internal virtual void Rename(string label)
    {
        Label = label;
        NotifyPropertyChanged(nameof(Label));
    }
}

/// <summary>A wrapped view-model that registers <c>Label</c>.</summary>
internal sealed class RegisteredLabelVM : LabelVM
{
    private readonly State<string> _label;

    internal RegisteredLabelVM(IMessageHub hub) : base(hub) => _label = ObservableState(nameof(Label), "inner");

    public override string Label => _label.Value;

    internal override void Rename(string label) => _label.Value = label;
}

/// <summary>A decorator that overrides <c>Label</c> with a plain property of its own, which it sends by hand.</summary>
internal sealed class LabelDecorator(IComponentVM<int> wrapped) : ForwardingComponentVM<int>(wrapped)
{
    public string Label { get; private set; } = "plain";

    internal void Rename(string label)
    {
        Label = label;
        NotifyPropertyChanged(nameof(Label));
    }

    /// <summary>Changes <c>Label</c> and raises it on the VM-local surface only.</summary>
    internal void RenameLocally(string label)
    {
        Label = label;
        RaisePropertyChanged(nameof(Label));
    }

    internal void Notify(string name) => NotifyPropertyChanged(name);
}

/// <summary>A decorator that registers <c>Label</c> when it is made.</summary>
internal sealed class RegisteredLabelDecorator : ForwardingComponentVM<int>
{
    private readonly State<string> _label;

    internal RegisteredLabelDecorator(IComponentVM<int> wrapped) : base(wrapped)
        => _label = ObservableState(nameof(Label), "registered");

    public string Label
    {
        get => _label.Value;
        set => _label.Value = value;
    }
}

internal static class ObjectNodes
{
    /// <summary>
    /// Follows <paramref name="read"/> in a registered computed. Each step
    /// changes the value once: it evaluates the computed once and announces it
    /// once (R15.1). An observer of the object's own channel, attached first
    /// through <paramref name="observe"/>, reads the computed fresh (R15.2).
    /// </summary>
    internal static void AssertFollowed<T>(
        Func<T> read, Action<Action> observe, params (Action Change, T Value)[] steps)
    {
        Watch<T>? watch = null;
        var observed = 0;
        var stale = new List<T>();
        observe(() =>
        {
            if (watch is null) return;
            observed++;
            if (!EqualityComparer<T>.Default.Equals(watch.Value, read())) stale.Add(watch.Value);
        });
        watch = new Watch<T>(new MessageHub(), read);

        foreach (var (change, value) in steps)
        {
            var evaluations = watch.Evaluations;
            change();
            watch.Announced.Should().Equal(value);
            watch.Evaluations.Should().Be(evaluations + 1);
            watch.Announced.Clear();
        }
        observed.Should().BeGreaterThan(0);
        stale.Should().BeEmpty();
    }

    /// <summary>
    /// Each change is one publication: a write that an observer of the
    /// object's own channel makes is announced after the last message of the
    /// object (R15.2).
    /// </summary>
    internal static void AssertHoldsTheDrain(Action<Action> observe, params Action[] changes)
    {
        var hub = new MessageHub();
        var other = new SourceVM(hub, "other");
        var log = new List<string>();
        observe(() => other.N++);
        observe(() => log.Add("own"));
        hub.Messages.Subscribe(_ => log.Add("other"));

        foreach (var change in changes)
        {
            change();
            log.Should().Contain("own").And.Contain("other");
            log.SkipWhile(entry => entry == "own").Should().OnlyContain(entry => entry == "other");
            log.Clear();
        }
    }

    /// <summary>The kinds and names of the nodes that <paramref name="watch"/>'s computed read last, after its own invalidation node.</summary>
    internal static string[] Sources<T>(this Watch<T> watch)
    {
        var registered = ((IReactiveHost)watch).Registry!.Find(nameof(Watch<T>.Value))!.Value;
        return ((DerivedNode)registered.Node).Sources.Skip(1).Select(node => $"{node.Kind} {node.Name}").ToArray();
    }
}
