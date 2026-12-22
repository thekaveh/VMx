using System.Runtime.CompilerServices;
using VMx.Components;

namespace VMx.Reactive;

/// <summary>
/// The native nodes of the view-models (R15.1): each view-model's nodes by
/// property name, in a table that a frame's first read of one of its
/// properties makes. A commit of a property that no frame read costs one
/// lookup. The view-model gains no field: the tables live in a weak table
/// keyed by the view-model, so a view-model that no frame read keeps nothing
/// here. The table holds the nodes only; their edges to dependents are the
/// graph's (R17.2). The Disposed publication drops the table; #2148 moves the
/// drop into the graph release (R17.1).
/// </summary>
internal static class NativeNodes
{
    private static readonly ConditionalWeakTable<ComponentVMBase, Dictionary<string, VersionNode>> s_tables = new();

    /// <summary>The native node <paramref name="name"/> of <paramref name="vm"/>, made at the first call.</summary>
    internal static VersionNode GetOrAdd(ComponentVMBase vm, string name)
    {
        var nodes = s_tables.GetValue(vm, static _ => new Dictionary<string, VersionNode>(StringComparer.Ordinal));
        lock (nodes)
        {
            if (!nodes.TryGetValue(name, out var node))
            {
                node = new VersionNode(ReactiveNodeKind.Native, vm, name);
                nodes.Add(name, node);
            }
            return node;
        }
    }

    /// <summary>The native node <paramref name="name"/> of <paramref name="vm"/>, or null when no frame read it.</summary>
    internal static VersionNode? Find(ComponentVMBase vm, string name)
    {
        if (!s_tables.TryGetValue(vm, out var nodes)) return null;
        lock (nodes) return nodes.TryGetValue(name, out var node) ? node : null;
    }

    /// <summary>Drops the table of <paramref name="vm"/>: later reads record nothing (R5.6).</summary>
    internal static void Drop(ComponentVMBase vm) => s_tables.Remove(vm);

    /// <summary>Test seam: whether <paramref name="vm"/> has a table.</summary>
    internal static bool HasTable(ComponentVMBase vm) => s_tables.TryGetValue(vm, out _);
}
