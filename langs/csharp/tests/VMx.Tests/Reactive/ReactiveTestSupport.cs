using VMx.Components;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;
using VMx.Tests.Helpers;
using Xunit;

namespace VMx.Tests.Reactive;

/// <summary>
/// The reactive graph is process-wide, so its tests run one at a time. A test
/// that sets <see cref="ReactiveGraph.DevelopmentDiagnostics"/> resets it.
/// </summary>
[CollectionDefinition("Reactive", DisableParallelization = true)]
public sealed class ReactiveTestGroup
{
}

/// <summary>
/// A view-model that owns graph nodes. It is disposing once it has published
/// Disposed, and <see cref="DevelopmentDiagnostics"/> is its switch (R19.11).
/// It creates nodes directly, without the registration helpers of the base,
/// announces through the helper and marks its computeds eager itself.
/// </summary>
internal sealed class ReactiveTestVM : ComponentVMBase, INodeOwner
{
    private readonly List<DerivedNode> _computeds = [];
    private readonly Dictionary<DerivedNode, VersionNode> _invalidations = new(ReferenceComparer.Instance);

    internal ReactiveTestVM(string name, MessageHub? hub = null, bool developmentDiagnostics = true)
        : base(name, hub ?? new MessageHub(), new TestDispatcher())
    {
        MessageHub = (MessageHub)Hub;
        DevelopmentDiagnostics = developmentDiagnostics;
    }

    public override ViewModelType Type => ViewModelType.Component;

    internal MessageHub MessageHub { get; }

    internal bool DevelopmentDiagnostics { get; set; }

    bool INodeOwner.Disposing => Status == ConstructionStatus.Disposed;

    string INodeOwner.Label => $"{nameof(ReactiveTestVM)}({Name})";

    bool INodeOwner.DevelopmentDiagnostics => DevelopmentDiagnostics;

    object INodeOwner.Target => this;

    /// <summary>Announces <paramref name="name"/> through the helper: the hub message, then the local event (R8.3).</summary>
    internal void Announce(string name) => NotifyPropertyChanged(name);

    /// <summary>A published state node (R3.1). Its publish callback is the helper (R8.3).</summary>
    internal SourceNode<T> State<T>(string name, T initial, IEqualityComparer<T>? comparer = null)
        => new(ReactiveNodeKind.State, this, name, initial, comparer) { Publish = () => Announce(name) };

    /// <summary>A private signal (R3.11): never announced.</summary>
    internal SourceNode<T> Signal<T>(string name, T initial) => new(ReactiveNodeKind.Signal, this, name, initial);

    /// <summary>
    /// A registered computed (R3.2): it reads its invalidation node first.
    /// Activation makes it an eager, announced node.
    /// </summary>
    internal DerivedNode<T> ComputedNode<T>(string name, Func<T> evaluate, IEqualityComparer<T>? comparer = null)
    {
        var invalidation = new VersionNode(ReactiveNodeKind.Invalidation, this, $"{name}:invalidate");
        var node = new DerivedNode<T>(
            ReactiveNodeKind.Computed,
            this,
            name,
            _ =>
            {
                invalidation.Read();
                return evaluate();
            },
            comparer);
        _computeds.Add(node);
        _invalidations.Add(node, invalidation);
        return node;
    }

    /// <summary>A private memo (R3.11): an invalidation node and a lazy derived node that is never announced.</summary>
    internal DerivedNode<T> MemoNode<T>(Func<T?, T> evaluate, IEqualityComparer<T>? comparer = null)
    {
        var invalidation = new VersionNode(ReactiveNodeKind.Invalidation, this, "memo:invalidate");
        var node = new DerivedNode<T>(
            ReactiveNodeKind.Memo,
            this,
            "memo",
            previous =>
            {
                invalidation.Read();
                return evaluate(previous);
            },
            comparer);
        _invalidations.Add(node, invalidation);
        return node;
    }

    /// <summary>The invalidation node of a computed or memo (R3.10).</summary>
    internal VersionNode InvalidationOf(DerivedNode node) => _invalidations[node];

    /// <summary>
    /// Activates the computeds at graph level: each becomes an eager node that
    /// the helper announces, and takes a silent baseline (R4.1 step 3, R6.4 i).
    /// </summary>
    internal void Activate()
    {
        foreach (var node in _computeds)
        {
            var name = node.Name;
            node.Publish = () => Announce(name);
            node.EagerPublished = true;
            ReactiveGraph.Baselines([node]);
        }
    }

    /// <summary>Records the local <c>PropertyChanged</c> names, in delivery order.</summary>
    internal List<string> LocalNames()
    {
        var names = new List<string>();
        OnLocal(names.Add);
        return names;
    }

    /// <summary>Calls <paramref name="handler"/> with each local <c>PropertyChanged</c> name.</summary>
    internal void OnLocal(Action<string> handler) => PropertyChanged += (_, args) => handler(args.PropertyName!);
}

/// <summary>
/// Records the failures that the stream-fed route discards while it is open
/// (R6.10, R16.3, R16.11): the C# route has no caller, so a test observes it
/// through the graph's test seam.
/// </summary>
internal sealed class StreamFedReports : IDisposable
{
    private readonly List<Exception> _errors = [];

    internal StreamFedReports() => ReactiveGraph.StreamFedObserver = _errors.Add;

    internal IReadOnlyList<Exception> Errors => _errors;

    internal string[] Messages => _errors.Select(error => error.Message).ToArray();

    public void Dispose() => ReactiveGraph.StreamFedObserver = null;
}

/// <summary>An owner that is not a view-model, whose disposal the test controls (R6.2, R9.5).</summary>
internal sealed class TestOwner(string label, bool developmentDiagnostics = true) : INodeOwner
{
    public bool Disposing { get; set; }

    public string Label { get; } = label;

    public bool DevelopmentDiagnostics { get; set; } = developmentDiagnostics;

    public object Target => this;
}

/// <summary>
/// The stub command: a frame whose predicate reads through the graph, and
/// that is raised once when a settle changes a node it read. A raise clears
/// its dependency set (R6.6 b, R10.3).
/// </summary>
internal sealed class StubCommand(INodeOwner owner, Func<bool> predicate, Action? onRaise = null)
    : ReactiveFrame(ReactiveFrameKind.Command)
{
    internal string Key => $"{owner.Label}:command#{Index}";

    /// <summary>Evaluates the predicate as an evaluation frame (R10.2 at graph level).</summary>
    internal bool CanExecute() => ReactiveGraph.RunFrame(this, evaluation: true, predicate);

    internal override QueueEntry Affected()
    {
        ReactiveGraph.ReleaseConsumer(this);
        return new QueueEntry(owner, Key, this, isAnnouncement: false, onRaise ?? (() => { }));
    }
}

/// <summary>The stub effect: a reaction frame whose body reads and writes through the graph (R9.2).</summary>
internal sealed class StubEffect(INodeOwner owner, Action body) : ReactionFrame(owner, "effect")
{
    internal bool Active { get; set; } = true;

    internal bool Paused { get; set; }

    private protected override bool IsActive => Active;

    private protected override bool IsPaused => Paused;

    private protected override void Body(bool first) => ReactiveGraph.RunFrame(this, evaluation: false, body, static run =>
    {
        run();
        return 0;
    });
}

internal static class ReactiveTestExtensions
{
    /// <summary>The names of the hub's <c>PropertyChangedMessage</c>s, as <c>&lt;sender&gt;.&lt;name&gt;</c>, in delivery order.</summary>
    internal static List<string> HubNames(this IMessageHub hub)
    {
        var names = new List<string>();
        hub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed)
                names.Add($"{changed.SenderName}.{changed.PropertyName}");
        });
        return names;
    }

    /// <summary>The hub messages and the local names of <paramref name="vm"/>: <c>hub:&lt;sender&gt;.&lt;name&gt;</c> and <c>local:&lt;vm&gt;.&lt;name&gt;</c>.</summary>
    internal static List<string> Deliveries(this ReactiveTestVM vm)
    {
        var events = new List<string>();
        vm.MessageHub.Messages.Subscribe(message =>
        {
            if (message is IPropertyChangedMessage<object> changed)
                events.Add($"hub:{changed.SenderName}.{changed.PropertyName}");
        });
        vm.OnLocal(name => events.Add($"local:{vm.Name}.{name}"));
        return events;
    }

    /// <summary>Returns the items and clears the list.</summary>
    internal static string[] Take(this List<string> items)
    {
        var copy = items.ToArray();
        items.Clear();
        return copy;
    }
}
