using System.ComponentModel;
using System.Runtime.CompilerServices;
using VMx.Components;

namespace VMx.Reactive;

/// <summary>
/// The announcement nodes (R15.3): a version counter for a name that a
/// view-model announces by hand, made when <see cref="ReactiveGraph.Read{T}"/>
/// follows that name in a frame. A node belongs to (source, name), and a
/// forwarding decorator is a source of its own. <see cref="ComponentVMBase"/>
/// bumps the node of the source that makes an emission, before it delivers
/// (R15.2). No node subscribes to a view-model, so none activates it. Only an
/// emission of the name itself bumps its node: a null or an empty name, which
/// stands for every property in .NET, bumps none.
/// </summary>
/// <remarks>
/// A decorator emits on the VM-local surface of the view-model that it wraps
/// (ADR-0221), and such an emission bumps the decorator's node only: the
/// property of the view-model itself did not change. The nodes of a decorator
/// are kept by the decorator, weakly, below the view-model that it wraps: a
/// decorator that nothing else refers to takes its nodes with it, and the
/// disposal of the view-model drops them all (R15.3). These nodes need no
/// switch.
/// </remarks>
internal static class AnnouncementNodes
{
    private static readonly ConditionalWeakTable<IComponentVM, Sources> s_sources = new();

    /// <summary>
    /// True once a frame made an announcement node. Until then an emission
    /// has nothing to look up, and only <see cref="ReactiveGraph.Read{T}"/>
    /// makes one.
    /// </summary>
    internal static bool InUse { get; private set; }

    /// <summary>
    /// Records a read of the node of (<paramref name="source"/>, <paramref name="name"/>)
    /// in the running frame. <paramref name="source"/> is <paramref name="identity"/>,
    /// a canonical ownership identity, or a forwarding decorator of it. Once
    /// the identity published Disposed, nothing is recorded (R5.6).
    /// </summary>
    internal static void Track(IComponentVM identity, IComponentVM source, string name)
    {
        if (NodeSourceOwner.IsDisposed(identity)) return;
        InUse = true;
        if (!s_sources.TryGetValue(identity, out var sources))
        {
            var made = new Sources();
            // Before the table keeps it, so that an accessor that throws is called again by the next read.
            if (identity is not ComponentVMBase) made.Observe(identity);
            sources = s_sources.GetValue(identity, _ => made);
        }
        var nodes = ReferenceEquals(source, identity)
            ? sources.Own
            : sources.Decorators.GetValue(source, static _ => new Dictionary<string, VersionNode>(StringComparer.Ordinal));
        ReactiveGraph.TrackNative(NativeNodes.GetOrAdd(nodes, ReactiveNodeKind.Announcement, source, name));
    }

    /// <summary>
    /// The node of (<paramref name="source"/>, <paramref name="name"/>), or null
    /// when no frame follows that name; see <see cref="Track"/>. The helper of a
    /// view-model takes a null name too, which no frame follows.
    /// </summary>
    internal static VersionNode? Find(IComponentVM identity, IComponentVM source, string? name)
    {
        if (!InUse || name is null || !s_sources.TryGetValue(identity, out var sources)) return null;
        if (ReferenceEquals(source, identity)) return NativeNodes.Find(sources.Own, name);
        return sources.Decorators.TryGetValue(source, out var nodes) ? NativeNodes.Find(nodes, name) : null;
    }

    /// <summary>
    /// Releases the nodes of <paramref name="identity"/>, a disposed view-model, and
    /// drops them with the nodes of its forwarding decorators (R15.3, R17.1). Those
    /// refer to their decorator weakly, and a frame that read one loses it at its
    /// next run.
    /// </summary>
    internal static void Release(IComponentVM identity)
    {
        if (!InUse || !s_sources.TryGetValue(identity, out var sources)) return;
        NativeNodes.ReleaseAll(sources.Own);
        s_sources.Remove(identity);
    }

    /// <summary>The nodes of one canonical ownership identity and of its forwarding decorators.</summary>
    private sealed class Sources
    {
        internal Dictionary<string, VersionNode> Own { get; } = new(StringComparer.Ordinal);

        internal ConditionalWeakTable<IComponentVM, Dictionary<string, VersionNode>> Decorators { get; } = new();

        /// <summary>
        /// An <see cref="IComponentVM"/> that is no VMx class makes its
        /// emissions itself, so its public event bumps its nodes. The handler
        /// refers to the nodes, not to the view-model.
        /// </summary>
        internal void Observe(IComponentVM foreign) => foreign.PropertyChanged += Bump;

        private void Bump(object? sender, PropertyChangedEventArgs args)
        {
            if (args.PropertyName is not { } name || NativeNodes.Find(Own, name) is not { } node) return;
            if (ReactiveGraph.InEvaluation)
            {
                // R16.7, as for the helper of a VMx view-model.
                ReactiveGraph.DiscardStreamFed(new ReactiveWriteException(
                    $"An emission of {node.Label} inside an evaluation frame bumps no announcement node"));
                return;
            }
            // A failing observer of a dependent does not reach the view-model's own raise.
            ReactiveGraph.RunOperation(null, LibraryOperationKind.Mutation, node,
                static bumped => ReactiveGraph.CommitNative(bumped, publication: true), streamFed: true);
        }
    }
}
