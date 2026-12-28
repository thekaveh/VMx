using System.Collections.Specialized;
using System.Reactive.Concurrency;
using Microsoft.Reactive.Testing;
using VMx.Components;
using VMx.Composites;
using VMx.Groups;
using VMx.Hierarchical;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;

namespace VMx.Tests.Reactive;

// R15.1, R15.2, R9.5, R9.8, R5.7, R5.8, R16.7: support for the phase 3a
// tests of native nodes, state first and the publication hold, producer order
// and library operations, with native tracking on (proposal §7.1).

/// <summary>
/// The base of a test class whose tests run with native tracking on: each test
/// turns the switch on and restores both switches, with the stream-fed seam, at
/// its end, and fails when it leaves the graph busy, so that the next test does
/// not inherit its state. The classes run in the "Reactive" collection, one test
/// at a time.
/// </summary>
public abstract class NativeTrackingTests : IDisposable
{
    private readonly bool _previous = ReactiveGraph.NativeTracking;
    private readonly bool _previousPredicates = ReactiveGraph.TrackedPredicates;

    protected NativeTrackingTests()
    {
        ReactiveGraph.NativeTracking = true;
        // In a Debug build the later tasks of the diagnostics would run on another thread during the test.
        ReactiveGraph.DiagnosticsScheduler = new TestScheduler();
    }

    /// <summary>Restores what a test class set besides the switches, at the end of each test.</summary>
    protected virtual void Reset()
    {
    }

    public void Dispose()
    {
        Reset();
        var idle = ReactiveGraph.IsIdle;
        ReactiveGraph.NativeTracking = _previous;
        ReactiveGraph.TrackedPredicates = _previousPredicates;
        ReactiveGraph.StreamFedObserver = null;
        ReactiveGraph.DevelopmentDiagnostics = null;
        ReactiveGraph.DiagnosticsScheduler = DefaultScheduler.Instance;
        GC.SuppressFinalize(this);
        if (!idle) throw new InvalidOperationException("The test left the reactive graph busy.");
    }
}

/// <summary>
/// An activated view-model with one registered computed <c>Value</c> over
/// <c>evaluate</c> (the TypeScript tests' <c>watch</c>): it records each
/// announced value and counts the evaluations.
/// </summary>
internal sealed class Watch<T> : RegisteringVM
{
    private readonly Computed<T> _value;

    internal Watch(IMessageHub hub, Func<T> evaluate, string name = "watch") : base(name, hub)
    {
        _value = Computed(nameof(Value), () =>
        {
            Evaluations++;
            return evaluate();
        });
        // The first handler activates this view-model (R4.2 b): the baseline is one evaluation.
        PropertyChanged += (_, args) =>
        {
            if (args.PropertyName == nameof(Value)) Announced.Add(_value.Peek());
        };
    }

    public T Value => _value.Value;

    internal List<T> Announced { get; } = [];

    internal int Evaluations { get; private set; }
}

/// <summary>A component with registered state <c>N</c>, a hand-written send and a local-only raise.</summary>
internal sealed class MixedVM : RegisteringVM
{
    private readonly State<int> _n;

    internal MixedVM(IMessageHub hub, string name) : base(name, hub) => _n = ObservableState(nameof(N), 0);

    public int N
    {
        get => _n.Value;
        set => _n.Value = value;
    }

    internal void Ping() => NotifyPropertyChanged("Ping");

    internal void Raise() => RaisePropertyChanged("Raised");

    internal void Notify(string name) => NotifyPropertyChanged(name);
}

/// <summary>A tree node whose children come from <c>factory</c> (spec/18).</summary>
internal sealed class Node : HierarchicalVM<string, Node>
{
    internal Node(IMessageHub hub, string name, Func<Node, IEnumerable<Node>>? factory = null)
        : base(name, factory ?? (_ => []), hub, new TestDispatcher(), name)
    {
    }

    public override ViewModelType Type => ViewModelType.Component;
}

internal static class NativeSupport
{
    /// <summary>A plain component.</summary>
    internal static ComponentVM Row(IMessageHub hub, string name)
        => ComponentVM.Builder().Name(name).Services(hub, new TestDispatcher()).Build();

    /// <summary>A composite of plain components.</summary>
    internal static CompositeVM<ComponentVM> List(IMessageHub hub, string name = "list", bool autoConstructOnAdd = false)
        => CompositeVM<ComponentVM>.Builder().Name(name).Services(hub, new TestDispatcher()).Children(() => [])
            .AutoConstructOnAdd(autoConstructOnAdd).Build();

    /// <summary>A group of plain components.</summary>
    internal static GroupVM<ComponentVM> Group(IMessageHub hub, string name = "group")
        => GroupVM<ComponentVM>.Builder().Name(name).Services(hub, new TestDispatcher()).Children(() => []).Build();

    /// <summary>A constructed composite with one constructed child per name.</summary>
    internal static CompositeVM<ComponentVM> ConstructedList(IMessageHub hub, params string[] names)
    {
        var list = List(hub);
        foreach (var name in names) list.Add(Row(hub, name));
        list.Construct();
        return list;
    }

    /// <summary>
    /// Every hub message in delivery order: <c>sender.Name</c> for a property
    /// change, <c>sender:Status</c>, <c>sender:Action</c> for a collection
    /// change and <c>sender:Change</c> for a tree structure change.
    /// </summary>
    internal static List<string> Log(this IMessageHub hub)
    {
        var log = new List<string>();
        hub.Messages.Subscribe(message => log.Add(Describe(message)));
        return log;
    }

    internal static string Describe(IMessage message) => message switch
    {
        IPropertyChangedMessage<object> changed => $"{changed.SenderName}.{changed.PropertyName}",
        IConstructionStatusChangedMessage status => $"{status.SenderName}:{status.Status}",
        ICollectionChangedMessage<object> collection => $"{collection.SenderName}:{collection.Action}",
        TreeStructureChangedMessage tree => $"{tree.SenderName}:{tree.Change}",
        _ => message.GetType().Name,
    };

    /// <summary>Runs <paramref name="action"/> whenever <paramref name="sender"/> sends property <paramref name="name"/> on the hub.</summary>
    internal static void OnHub(this IMessageHub hub, object sender, string name, Action action)
        => hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed &&
                ReferenceEquals(changed.SenderObject, sender) && changed.PropertyName == name)
                action();
        });

    /// <summary>The entries of <paramref name="log"/> whose sender is one of <paramref name="names"/>.</summary>
    internal static string[] Of(this IEnumerable<string> log, params string[] names)
        => log.Where(entry => names.Any(name => entry.StartsWith($"{name}.", StringComparison.Ordinal) ||
                                               entry.StartsWith($"{name}:", StringComparison.Ordinal)))
            .ToArray();

    /// <summary>The exception that <paramref name="action"/> throws, or null.</summary>
    internal static Exception? ThrownBy(Action action)
    {
        try
        {
            action();
            return null;
        }
        catch (Exception error)
        {
            return error;
        }
    }

    /// <summary>Runs <paramref name="complete"/> without a synchronization context, so a continuation runs inline.</summary>
    internal static void Inline(Action complete)
    {
        var context = SynchronizationContext.Current;
        SynchronizationContext.SetSynchronizationContext(null);
        try
        {
            complete();
        }
        finally
        {
            SynchronizationContext.SetSynchronizationContext(context);
        }
    }

    /// <summary>The collection-change actions of <paramref name="collection"/>, as they reach its local handlers.</summary>
    internal static List<NotifyCollectionChangedAction> LocalActions(this INotifyCollectionChanged collection)
    {
        var actions = new List<NotifyCollectionChangedAction>();
        collection.CollectionChanged += (_, args) => actions.Add(args.Action);
        return actions;
    }
}
