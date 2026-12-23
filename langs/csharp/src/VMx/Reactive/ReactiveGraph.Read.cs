using VMx.Components;
using VMx.Internal;

namespace VMx.Reactive;

// Read(source, name, get) (proposal phase 3b, internal until #2168): the
// migration bridge between registered state and view-models that notify by hand
// (R15.3, R15.4).
internal static partial class ReactiveGraph
{
    /// <summary>
    /// Returns <paramref name="get"/><c>()</c>. Inside a frame it also records a
    /// dependency on property <paramref name="name"/> of <paramref name="source"/>:
    /// on the state, computed or native node of that name, or else, for a
    /// view-model, on the announcement node of (source, name), which every
    /// emission of the name by the source bumps (R15.3). Once the view-model
    /// registers the name, the same call follows the registered node (R15.4).
    /// Outside every frame it records nothing. It activates nothing. A native
    /// node needs native tracking: while it is off, a native name is not followed.
    /// </summary>
    /// <remarks>
    /// A forwarding decorator can override a property or pass it on. A read
    /// through one therefore records the announcement node of each decorator
    /// layer and the node of the view-model that it wraps, down to the first
    /// layer that registered the name.
    /// </remarks>
    /// <exception cref="ArgumentException">
    /// <paramref name="source"/> is no view-model, and no VMx object with a
    /// native node of that name (§4.7), also outside a frame.
    /// </exception>
    internal static T Read<T>(object source, string name, Func<T> get)
    {
        ThrowHelper.ThrowIfNull(source, nameof(source));
        ThrowHelper.ThrowIfNull(name, nameof(name));
        ThrowHelper.ThrowIfNull(get, nameof(get));
        if (source is not IComponentVM vm)
        {
            if (source is not INativeNodeSource native || !native.TrackNativeNode(name))
            {
                throw new ArgumentException(
                    $"{ReactiveRegistration.ClassNameOf(source)} has no native node '{name}'; Read follows a view-model or a native property of a VMx object",
                    nameof(source));
            }
            return get();
        }
        // The dependency is recorded before the read, so a getter that throws
        // is followed too (R16.1), and a change that it makes counts (R9.2).
        if (!IsTracking || TrackNamed(vm, name) is not { } computed) return get();
        try
        {
            return get();
        }
        finally
        {
            TrackComputed(computed.Node, computed.Invalidation);
        }
    }

    /// <summary>
    /// Records a read of <paramref name="name"/> on <paramref name="source"/>
    /// and on each layer below it, down to the first one that registered the
    /// name. Returns a registered computed instead of recording it: its getter
    /// normally reads it.
    /// </summary>
    private static (DerivedNode Node, VersionNode Invalidation)? TrackNamed(IComponentVM source, string name)
    {
        var identity = source.GetOwnershipIdentity();
        for (var layer = source; ; layer = ((IComponentVMInternals)layer).Wrapped!)
        {
            var isIdentity = ReferenceEquals(layer, identity);
            var host = isIdentity ? identity as IReactiveHost : (layer as IComponentVMInternals)?.DecoratorHost;
            if (host?.Registry?.Find(name) is { } registered)
            {
                if (registered.Node is DerivedNode node) return (node, registered.Invalidation!);
                ReadSource(registered.Node);
                return null;
            }
            if (isIdentity) break;
            AnnouncementNodes.Track(identity, layer, name);
        }
        // Also for a getter that does not read the library's property.
        if (identity is not INativeNodeSource native || !native.TrackNativeNode(name))
            AnnouncementNodes.Track(identity, identity, name);
        return null;
    }

    /// <summary>
    /// Records a read of a registered computed that the getter did not read
    /// itself. Until its activation the read is a direct call (R3.10). A
    /// failure is recorded, and the getter decides what the read returns.
    /// </summary>
    private static void TrackComputed(DerivedNode node, VersionNode invalidation)
    {
        if (t_tracker is not { } tracker || node.OwnerDisposing ||
            tracker.Seen.Contains(node) || tracker.Seen.Contains(invalidation)) return;
        try
        {
            if (node.EagerPublished) PrepareRead(node, track: true);
            else node.TrackDirectCall();
        }
        catch
        {
            // The dependency stands (R16.1); a cycle still fails the running evaluation (R16.8).
        }
    }
}
