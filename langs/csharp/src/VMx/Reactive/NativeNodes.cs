using System.Runtime.CompilerServices;
using VMx.Components;
using VMx.Lifecycle;

namespace VMx.Reactive;

/// <summary>
/// A VMx object whose announced properties are native nodes (R15.1): a
/// view-model, or a library object such as a collection, a form or a command.
/// </summary>
/// <remarks>Implemented in VMx.Notifications too (ADR-0486), which accepts only the VMx major it was built against (ADR-0411): keep its members within the major.</remarks>
internal interface INativeNodeSource
{
    /// <summary>
    /// Records a read of the native node of property <paramref name="name"/>
    /// in the running frame, while native tracking is on. Returns false, and
    /// records nothing, when the object has no native node of that name.
    /// </summary>
    bool TrackNativeNode(string name);
}

/// <summary>
/// The native nodes of the library objects (R15.1): each object's nodes by
/// property name, in a table that a frame's first read of one of its
/// properties makes. A commit of a property that no frame read costs one
/// lookup. The object gains no field: the tables live in a weak table keyed by
/// the object, so an object that no frame read keeps nothing here. The table
/// holds the nodes only; their edges to dependents are the graph's (R17.2). The
/// graph release of a view-model releases its table (R17.1). Any other object
/// drops its table in its <c>Dispose()</c>. The nodes of an object that is no
/// view-model have no owner.
/// </summary>
internal static class NativeNodes
{
    private static readonly ConditionalWeakTable<object, Dictionary<string, VersionNode>> s_tables = new();

    /// <summary>
    /// Records a read of the native node <paramref name="name"/> of
    /// <paramref name="source"/> in the running frame, and nothing outside
    /// every frame. The caller checked the switch and the disposal (R5.6).
    /// </summary>
    internal static void Track(object source, string name)
    {
        if (!ReactiveGraph.IsTracking) return;
        var nodes = s_tables.GetValue(source, static _ => new Dictionary<string, VersionNode>(StringComparer.Ordinal));
        ReactiveGraph.TrackNative(GetOrAdd(nodes, ReactiveNodeKind.Native, source, name));
    }

    /// <summary>
    /// Commits the native node <paramref name="name"/> of <paramref name="source"/>
    /// where the library stored its new value and before it delivers (R15.2).
    /// It only marks: the library operation around it settles. A property that
    /// no frame read has no node, and the commit is one lookup.
    /// </summary>
    internal static void Commit(object source, string name)
    {
        if (Find(source, name) is { } node) ReactiveGraph.CommitNative(node, publication: false);
    }

    /// <summary>Commits each native node of <paramref name="names"/>; see <see cref="Commit(object, string)"/>.</summary>
    internal static void Commit(object source, string[] names)
    {
        foreach (var name in names) Commit(source, name);
    }

    /// <summary>The native node <paramref name="name"/> of <paramref name="source"/>, or null when no frame read it.</summary>
    internal static VersionNode? Find(object source, string name)
        => s_tables.TryGetValue(source, out var nodes) ? Find(nodes, name) : null;

    /// <summary>Drops the native node <paramref name="name"/> of <paramref name="source"/>. Its edges stay, so a commit that is not settled yet reaches its readers.</summary>
    internal static void Drop(object source, string name)
    {
        if (!s_tables.TryGetValue(source, out var nodes)) return;
        lock (nodes) nodes.Remove(name);
    }

    /// <summary>Drops the table of <paramref name="source"/>, which was disposed.</summary>
    internal static void Drop(object source) => s_tables.Remove(source);

    /// <summary>Releases the nodes of <paramref name="source"/>, a disposed view-model, and drops its table (R17.1).</summary>
    internal static void Release(object source)
    {
        if (!s_tables.TryGetValue(source, out var nodes)) return;
        ReleaseAll(nodes);
        s_tables.Remove(source);
    }

    /// <summary>Releases every node of the table <paramref name="nodes"/>.</summary>
    internal static void ReleaseAll(Dictionary<string, VersionNode> nodes)
    {
        VersionNode[] taken;
        lock (nodes) taken = nodes.Values.ToArray();
        foreach (var node in taken) ReactiveGraph.ReleaseNode(node);
    }

    /// <summary>Test seam: whether <paramref name="source"/> has a table.</summary>
    internal static bool HasTable(object source) => s_tables.TryGetValue(source, out _);

    /// <summary>The node <paramref name="name"/> of the table <paramref name="nodes"/>, or null.</summary>
    internal static VersionNode? Find(Dictionary<string, VersionNode> nodes, string name)
    {
        lock (nodes) return nodes.TryGetValue(name, out var node) ? node : null;
    }

    /// <summary>The node <paramref name="name"/> of <paramref name="source"/> in its table <paramref name="nodes"/>, made at the first call.</summary>
    internal static VersionNode GetOrAdd(
        Dictionary<string, VersionNode> nodes, ReactiveNodeKind kind, object source, string name)
    {
        lock (nodes)
        {
            if (!nodes.TryGetValue(name, out var node))
            {
                node = new VersionNode(kind, source is IComponentVM vm ? new NodeSourceOwner(vm) : null, name)
                {
                    IsImmutable = source is ComponentVMBase component && component.IsImmutableNode(name),
                };
                nodes.Add(name, node);
            }
            return node;
        }
    }
}

/// <summary>
/// The owner of the native and announcement nodes of <paramref name="source"/>,
/// a view-model or a forwarding decorator. It refers to the source weakly, so
/// no frame keeps a disposed source reachable through one of its nodes (R15.3,
/// R17.2). Its state and its switch are those of the source's canonical
/// ownership identity (R3.8). A collected source announces nothing more.
/// </summary>
internal sealed class NodeSourceOwner(IComponentVM source) : INodeOwner
{
    private readonly WeakReference<IComponentVM> _source = new(source);

    private IComponentVM? Source => _source.TryGetTarget(out var source) ? source : null;

    public bool Disposing => Source is not { } source || IsDisposed(source.GetOwnershipIdentity());

    public string Label => Source is { } source
        ? ReactiveRegistration.LabelOf(source, source.Name)
        : "a collected view-model";

    public bool DevelopmentDiagnostics
        => (Source?.GetOwnershipIdentity() as INodeOwner)?.DevelopmentDiagnostics ?? ReactiveGraph.DebugDefault;

    public object Target => (object?)Source ?? this;

    /// <summary>
    /// True once <paramref name="identity"/>, a canonical ownership identity,
    /// published Disposed (R5.6). The status of an <see cref="IComponentVM"/>
    /// that is no VMx class is user code, so the running frame records none of
    /// its reads.
    /// </summary>
    internal static bool IsDisposed(IComponentVM identity)
        => identity is INodeOwner owner
            ? owner.Disposing
            : ReactiveGraph.Untracked(() => identity.Status == ConstructionStatus.Disposed);
}
