using VMx.Forwarding;
using VMx.Internal;

namespace VMx.Reactive;

/// <summary>
/// The registration helpers of a view-model or a forwarding decorator (R3,
/// §4.3): state, signals, computeds, memos and <c>Invalidate</c>. Each helper
/// throws <see cref="ReactiveWriteException"/> inside an evaluation frame
/// before it changes anything (R3.3, R16.7), and registers nothing once the
/// host's disposal started (R3.4).
/// </summary>
internal static class ReactiveRegistration
{
    /// <summary>
    /// Registers public state <paramref name="name"/> (R3.1). Registration
    /// announces nothing. On an activated host it is one write that evaluates
    /// every registered computed again (R3.13). The state is registered
    /// whatever that write's drain does, so an overflow (R9.6) or a failed
    /// delivery (R16.10) goes to the stream-fed route and the call returns the
    /// state.
    /// </summary>
    internal static State<T> ObservableState<T>(
        IReactiveHost host, string name, T initial, IEqualityComparer<T>? comparer)
    {
        ReactiveGraph.AssertWritable("ObservableState()");
        RequireName(name);
        if (host.DisposalStarted)
            return new State<T>(new SourceNode<T>(ReactiveNodeKind.State, new ReleasedOwner(host), name, initial, comparer));
        RefuseLibraryName(host, name);
        var node = new SourceNode<T>(ReactiveNodeKind.State, host, name, initial, comparer)
        {
            Publish = () => host.Announce(name),
        };
        if (host.EnsureRegistry().Add(host, name, node, invalidation: null))
        {
            ReactiveDiagnostics.NoteLateState(host, name);
            var invalidations = host.Registry!.Invalidations();
            try
            {
                if (invalidations.Length > 0) ReactiveGraph.Bump(invalidations);
            }
            catch (Exception error)
            {
                ReactiveGraph.DiscardStreamFed(error);
            }
        }
        NotifyFollowers(host, name);
        return new State<T>(node);
    }

    /// <summary>A private signal (R3.11), never announced. After the disposal started it is released (R3.4).</summary>
    internal static Signal<T> Signal<T>(IReactiveHost host, T initial, IEqualityComparer<T>? comparer)
    {
        ReactiveGraph.AssertWritable("Signal()");
        var node = new SourceNode<T>(ReactiveNodeKind.Signal, PrivateOwner(host), "signal", initial, comparer);
        KeepPrivateNode(host, node);
        return new Signal<T>(node);
    }

    /// <summary>
    /// Registers computed <paramref name="name"/> (R3.2): <paramref name="evaluate"/>
    /// is called directly until the host is activated (R3.10). Registered on
    /// an activated host, it takes its silent baseline at once (R4.3).
    /// </summary>
    internal static Computed<T> Computed<T>(
        IReactiveHost host, string name, Func<T> evaluate, IEqualityComparer<T>? comparer)
    {
        ReactiveGraph.AssertWritable("Computed()");
        RequireName(name);
        ThrowHelper.ThrowIfNull(evaluate, nameof(evaluate));
        var released = host.DisposalStarted;
        if (!released) RefuseLibraryName(host, name);
        INodeOwner owner = released ? new ReleasedOwner(host) : host;
        var invalidation = new VersionNode(ReactiveNodeKind.Invalidation, owner, $"{name}:invalidate");
        var node = new DerivedNode<T>(ReactiveNodeKind.Computed, owner, name, _ =>
        {
            // R3.10: a direct call records the invalidation node in the caller's frame.
            invalidation.Read();
            return evaluate();
        }, comparer);
        if (!released)
        {
            node.Publish = () => host.Announce(name);
            if (host.EnsureRegistry().Add(host, name, node, invalidation))
                ReactiveActivation.ActivateLate(node);
            NotifyFollowers(host, name);
        }
        return new Computed<T>(node);
    }

    /// <summary>
    /// A private memo (R3.11): lazy, never announced, and its function receives
    /// the previous value. After the disposal started it is released: a read
    /// calls the function and memoizes nothing (R3.4).
    /// </summary>
    internal static Memo<T> Memo<T>(IReactiveHost host, Func<T?, T> evaluate, IEqualityComparer<T>? comparer)
    {
        ReactiveGraph.AssertWritable("Memo()");
        ThrowHelper.ThrowIfNull(evaluate, nameof(evaluate));
        var owner = PrivateOwner(host);
        var invalidation = new VersionNode(ReactiveNodeKind.Invalidation, owner, "memo:invalidate");
        var node = new DerivedNode<T>(ReactiveNodeKind.Memo, owner, "memo", previous =>
        {
            invalidation.Read();
            return evaluate(previous);
        }, comparer);
        KeepPrivateNode(host, node);
        KeepPrivateNode(host, invalidation);
        return new Memo<T>(node, invalidation);
    }

    /// <summary>
    /// One write that evaluates the registered computeds <paramref name="names"/>
    /// again (R6.1). Each one that changed is announced, and every frame that
    /// read one of them, also through a direct call before the activation,
    /// runs again (R3.10).
    /// </summary>
    /// <exception cref="InvalidOperationException">A name is not a registered computed (R3.3); nothing is written.</exception>
    internal static void Invalidate(IReactiveHost host, string[] names)
    {
        ReactiveGraph.AssertWritable("Invalidate()");
        ThrowHelper.ThrowIfNull(names, nameof(names));
        var nodes = new VersionNode[names.Length];
        for (var i = 0; i < names.Length; i++)
        {
            RequireName(names[i]);
            nodes[i] = host.Registry?.InvalidationOf(names[i])
                ?? throw UsageError(host, names[i], "is not a registered computed");
        }
        ReactiveGraph.Bump(nodes);
        ReactiveDiagnostics.NoteWrite(host);
    }

    /// <summary>The usage error for <paramref name="name"/> (R3.3, §4.7): <c>Class(name): 'x' &lt;reason&gt;</c>.</summary>
    internal static InvalidOperationException UsageError(INodeOwner host, string name, string reason)
        => new($"{host.Label}: '{name}' {reason}");

    /// <summary><c>Class(name)</c> (R9.6): the class of <paramref name="target"/>, without a generic arity, and its name.</summary>
    internal static string LabelOf(object target, string name) => $"{ClassNameOf(target)}({name})";

    /// <summary>The class name of <paramref name="target"/>, without a generic arity.</summary>
    internal static string ClassNameOf(object target) => ClassNameOf(target.GetType());

    /// <summary>The name of <paramref name="type"/>, without a generic arity.</summary>
    internal static string ClassNameOf(Type type)
    {
        var name = type.Name;
        var arity = name.IndexOf('`');
        return arity < 0 ? name : name.Substring(0, arity);
    }

    /// <summary>
    /// The frames that read <paramref name="name"/> through a forwarding
    /// decorator before it registered the name follow what is below it. One
    /// write evaluates them again, and they then follow the registered node,
    /// also a computed that is not activated yet and so announces nothing
    /// (R3.10, R15.3, proposal §6 question 1). The registration stands whatever
    /// the drain of that write does, as for a late state (R3.13). A frame that
    /// read the name on the view-model itself follows the graph's first
    /// announcement of it, so it follows a computed from its activation on.
    /// </summary>
    private static void NotifyFollowers(IReactiveHost host, string name)
    {
        if ((host as DecoratorReactiveHost)?.AnnouncementOf(name) is not { } node) return;
        try
        {
            ReactiveGraph.Bump(node);
        }
        catch (Exception error)
        {
            ReactiveGraph.DiscardStreamFed(error);
        }
    }

    /// <summary>The owner of a signal or a memo: the host, or a released owner once its disposal started (R3.4).</summary>
    private static INodeOwner PrivateOwner(IReactiveHost host)
        => host.DisposalStarted ? new ReleasedOwner(host) : host;

    /// <summary>Keeps a private node for the host's graph release (R17.1). A released one has no edge to remove.</summary>
    private static void KeepPrivateNode(IReactiveHost host, ReactiveNode node)
    {
        if (!node.OwnerDisposing) host.EnsureRegistry().KeepPrivateNode(node);
    }

    /// <summary>A null or empty name is a bad argument (§4.7).</summary>
    private static void RequireName(string name)
    {
        if (string.IsNullOrEmpty(name))
            throw new ArgumentException("A registered name must not be null or empty.", nameof(name));
    }

    /// <summary>R3.3: a library property is a native node already (R15.1), so its name is refused.</summary>
    private static void RefuseLibraryName(IReactiveHost host, string name)
    {
        if (ReactiveLibraryNames.Contains(host.Target.GetType(), name))
            throw UsageError(host, name, "is a member of a VMx library class");
    }
}
