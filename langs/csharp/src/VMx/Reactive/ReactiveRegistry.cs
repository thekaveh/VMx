namespace VMx.Reactive;

/// <summary>
/// A view-model or a forwarding decorator that registers reactive state (R3)
/// and is activated (R4). <c>ComponentVMBase</c> is one; a forwarding
/// decorator has one that follows its ownership identity (R3.8).
/// </summary>
internal interface IReactiveHost : INodeOwner
{
    /// <summary>The registrations, or null before the first one.</summary>
    ReactiveRegistry? Registry { get; }

    /// <summary>True once the host was activated (R4); never reset.</summary>
    bool IsActivated { get; }

    /// <summary>
    /// True once the disposal of the host's ownership identity started (R13.3
    /// step 1): a registration installs nothing and activation is refused
    /// (R3.4, R4.3).
    /// </summary>
    bool DisposalStarted { get; }

    /// <summary>The registrations, made at the first call.</summary>
    ReactiveRegistry EnsureRegistry();

    /// <summary>
    /// Marks the host activated. Returns false when it is activated already or
    /// its disposal started (R4.3).
    /// </summary>
    bool TryMarkActivated();

    /// <summary>One announcement through the helper: one hub message, then one local event (R8.3).</summary>
    void Announce(string name);

    /// <summary>
    /// Adds the hosts that the activation of this host cascades to (R4.1 step
    /// 2): its registered members in registration order, its materialized
    /// container children in container order, then the forwarding decorators
    /// that follow it (R3.8).
    /// </summary>
    void AddCascade(List<IReactiveHost> cascade);

    /// <summary>True when the host, or the view-model that a decorator follows, registered <paramref name="name"/>.</summary>
    bool Publishes(string name);

    /// <summary>Starts the alive reactions that have not started, after the baselines (R4.1 step 4).</summary>
    void StartAliveReactions();
}

/// <summary>
/// The registrations of one host (R3): its registered names, its computeds in
/// index order and, on a view-model, the forwarding decorators that follow it
/// (R3.8). Its lock is a leaf: no user code and no graph call runs under it.
/// </summary>
internal sealed class ReactiveRegistry
{
    private readonly object _gate = new();

    /// <summary>The node of each registered name and, for a computed, its invalidation node (R3.3, R6.1).</summary>
    private readonly Dictionary<string, (ReactiveNode Node, VersionNode? Invalidation)> _names = new(StringComparer.Ordinal);

    /// <summary>The registered computeds with their invalidation nodes, in index order (R3.5, R4.1 step 3).</summary>
    private readonly List<(DerivedNode Node, VersionNode Invalidation)> _computeds = [];

    /// <summary>The forwarding decorators that follow this view-model, held weakly (R3.8).</summary>
    private List<WeakReference<IReactiveHost>>? _decorators;

    /// <summary>The frames of the view-model's helper commands, held weakly, for its graph release (R10.9, R17.1).</summary>
    private List<WeakReference<CommandFrame>>? _commandFrames;

    /// <summary>The nodes of the signals and memos, held weakly, for the graph release (R3.6, R17.1).</summary>
    private List<WeakReference<ReactiveNode>>? _privateNodes;

    /// <summary>
    /// Set when a decorator joined after the activation: the next trigger
    /// activates it (R3.8, R4.3). Written under the lock; a trigger reads it
    /// without the lock.
    /// </summary>
    private volatile bool _pendingDecorators;

    /// <summary>
    /// Registers <paramref name="name"/> on <paramref name="host"/> with its
    /// <paramref name="node"/> and, for a computed, its <paramref name="invalidation"/>
    /// node. Returns whether the host is activated, read with
    /// the registration, so that an activation either takes the new computed's
    /// baseline or leaves it to the registration (R4.3).
    /// </summary>
    /// <exception cref="InvalidOperationException">The name is registered already (R3.3).</exception>
    internal bool Add(IReactiveHost host, string name, ReactiveNode node, VersionNode? invalidation)
    {
        lock (_gate)
        {
            if (!_names.TryGetValue(name, out _))
            {
                _names[name] = (node, invalidation);
                if (node is DerivedNode computed) _computeds.Add((computed, invalidation!));
                return host.IsActivated;
            }
        }
        // Outside the lock: a decorator's label reads its Name, which a subclass may override.
        throw ReactiveRegistration.UsageError(host, name, "is already registered");
    }

    /// <summary>The invalidation node of the registered computed <paramref name="name"/>, or null (R6.1).</summary>
    internal VersionNode? InvalidationOf(string name) => Find(name)?.Invalidation;

    /// <summary>The node registered as <paramref name="name"/>, with its invalidation node for a computed, or null (R15.3).</summary>
    internal (ReactiveNode Node, VersionNode? Invalidation)? Find(string name)
    {
        lock (_gate)
            return _names.TryGetValue(name, out var registered) ? registered : null;
    }

    /// <summary>The invalidation node of every registered computed (R3.13).</summary>
    internal VersionNode[] Invalidations()
    {
        lock (_gate)
        {
            var nodes = new VersionNode[_computeds.Count];
            for (var i = 0; i < nodes.Length; i++) nodes[i] = _computeds[i].Invalidation;
            return nodes;
        }
    }

    /// <summary>True when a computed is registered.</summary>
    internal bool HasComputeds
    {
        get { lock (_gate) return _computeds.Count > 0; }
    }

    /// <summary>True while a check of a write before the activation waits (R19.7).</summary>
    internal bool CheckPending { get; set; }

    /// <summary>The registered computeds, in index order (R4.1 step 3).</summary>
    internal DerivedNode[] Computeds()
    {
        lock (_gate)
        {
            var nodes = new DerivedNode[_computeds.Count];
            for (var i = 0; i < nodes.Length; i++) nodes[i] = _computeds[i].Node;
            return nodes;
        }
    }

    /// <summary>
    /// Adds a forwarding decorator that follows this view-model (R3.8). When
    /// the view-model is activated already, the decorator waits for its next
    /// activation trigger, never activating inside its own constructor (R4.5).
    /// The released entries are dropped here, so the list does not grow
    /// without bound.
    /// </summary>
    internal void AddDecorator(IReactiveHost identity, IReactiveHost decorator)
    {
        lock (_gate)
        {
            KeepWeakly(ref _decorators, decorator);
            // Read under the lock: an activation that marked the identity
            // before takes the list after, or this sets the mark it reads.
            if (identity.IsActivated) _pendingDecorators = true;
        }
    }

    /// <summary>Keeps the frame of a helper command (R10.9). The released entries are dropped here.</summary>
    internal void KeepCommandFrame(CommandFrame frame)
    {
        lock (_gate) KeepWeakly(ref _commandFrames, frame);
    }

    /// <summary>The live frames of the view-model's helper commands, in creation order (R10.9).</summary>
    internal List<CommandFrame> CommandFrames()
    {
        lock (_gate) return Live(_commandFrames);
    }

    /// <summary>Keeps the node of a signal or a memo (R3.6). The released entries are dropped here.</summary>
    internal void KeepPrivateNode(ReactiveNode node)
    {
        lock (_gate) KeepWeakly(ref _privateNodes, node);
    }

    /// <summary>Adds <paramref name="item"/> and drops the entries whose object was collected. Caller holds the lock.</summary>
    private static void KeepWeakly<T>(ref List<WeakReference<T>>? entries, T item) where T : class
    {
        entries ??= [];
        entries.RemoveAll(static entry => !entry.TryGetTarget(out _));
        entries.Add(new WeakReference<T>(item));
    }

    /// <summary>The objects of <paramref name="entries"/> that still exist, in order. Caller holds the lock.</summary>
    private static List<T> Live<T>(List<WeakReference<T>>? entries) where T : class
    {
        var live = new List<T>();
        foreach (var entry in entries ?? [])
        {
            if (entry.TryGetTarget(out var item)) live.Add(item);
        }
        return live;
    }

    /// <summary>
    /// The graph release of the registrations (R17.1): the frames of the helper
    /// commands, the registered and the private nodes, and the registrations of
    /// the forwarding decorators that follow the view-model (R3.8).
    /// </summary>
    internal void Release()
    {
        foreach (var frame in CommandFrames()) frame.Release();
        List<ReactiveNode> nodes;
        List<IReactiveHost> decorators;
        lock (_gate)
        {
            nodes = Live(_privateNodes);
            foreach (var (node, invalidation) in _names.Values)
            {
                nodes.Add(node);
                if (invalidation is not null) nodes.Add(invalidation);
            }
            decorators = Live(_decorators);
        }
        foreach (var node in nodes) ReactiveGraph.ReleaseNode(node);
        foreach (var decorator in decorators) decorator.Registry?.Release();
    }

    /// <summary>True when a decorator joined since the activation (R3.8).</summary>
    internal bool HasPendingDecorators => _pendingDecorators;

    /// <summary>
    /// Adds the live decorators, in the order they joined, and clears the
    /// pending mark: the caller activates each one that is not activated. The
    /// released entries are dropped.
    /// </summary>
    internal void TakeDecorators(List<IReactiveHost> into)
    {
        lock (_gate)
        {
            _pendingDecorators = false;
            if (_decorators is null) return;
            _decorators.RemoveAll(entry =>
            {
                if (!entry.TryGetTarget(out var decorator)) return true;
                into.Add(decorator);
                return false;
            });
        }
    }

    /// <summary>
    /// R9.8, R3.8: delivers the queued announcements of the live decorators,
    /// which send through this view-model. The flushes run outside the lock.
    /// </summary>
    internal bool FlushDecorators()
    {
        List<IReactiveHost> live;
        lock (_gate)
        {
            if (_decorators is not { Count: > 0 }) return true;
            live = Live(_decorators);
        }
        var flushed = true;
        foreach (var decorator in live) flushed &= ReactiveGraph.FlushProducer(decorator);
        return flushed;
    }

    /// <summary>Test seam: the number of entries in the decorator list, live or released.</summary>
    internal int DecoratorEntryCount
    {
        get { lock (_gate) return _decorators?.Count ?? 0; }
    }
}

/// <summary>
/// The owner of a node registered after its host's disposal started (R3.4).
/// It counts as disposed, so the node is released at once: a read returns
/// the initial value (a computed or a memo calls its function and memoizes
/// nothing), a write is ignored and nothing is announced.
/// </summary>
internal sealed class ReleasedOwner(INodeOwner host) : INodeOwner
{
    public bool Disposing => true;

    public string Label { get; } = host.Label;

    public bool DevelopmentDiagnostics => false;

    public object Target { get; } = host.Target;
}
