using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Reactive;

namespace VMx.Collections;

/// <summary>
/// Applies a keyed snapshot to a container of view-models (spec/06 §4.5, ADR-0451).
/// </summary>
public static class VmCollectionReconcileExtensions
{
    /// <summary>
    /// The ownership identity of each collection that a call reconciles now. A forwarding
    /// decorator and its wrapped composite are one identity. Guarded by <see cref="s_gate"/>.
    /// </summary>
    private static readonly ConditionalWeakTable<object, object> s_reconciling = new();
    private static readonly object s_gate = new();

    /// <summary>
    /// Makes the children of <paramref name="collection"/> equal the snapshot
    /// <paramref name="items"/>, matched by key.
    /// <para>
    /// A child whose key is missing from <paramref name="items"/> is removed. A child whose
    /// key is in <paramref name="items"/> keeps its instance, moves to the place of its item,
    /// and <paramref name="update"/> receives both. <paramref name="create"/> makes the child
    /// of a new key. Everything runs in one batch, so the collection publishes one
    /// <c>Reset</c> when its members or their order changed, and nothing otherwise.
    /// <c>Current</c> stays, unless its child is removed. After the batch, each removed child
    /// is destructed when it is Constructed, and then disposed.
    /// </para>
    /// <para>
    /// Every key is read once, before the first change. When <paramref name="create"/>,
    /// <paramref name="update"/> or a change of the collection fails, the call stops there and
    /// keeps the changes that it made. It publishes them, disposes the removed children, and
    /// then rethrows that failure. A child that <paramref name="create"/> returned and the
    /// collection refused stays the caller's.
    /// </para>
    /// </summary>
    /// <param name="collection">The composite or group to change.</param>
    /// <param name="items">The full snapshot, in the wanted order. It is enumerated once.</param>
    /// <param name="itemKey">Returns the key of an item.</param>
    /// <param name="childKey">Returns the key of a child.</param>
    /// <param name="create">Creates the child of an item whose key has no child.</param>
    /// <param name="update">Applies an item to the child that has its key.</param>
    /// <exception cref="ArgumentException">Two items or two children have one key. Nothing changed.</exception>
    /// <exception cref="ObjectDisposedException">
    /// The collection is disposed, before the call or by a callback.
    /// </exception>
    /// <exception cref="InvalidOperationException">
    /// A reconcile of the collection is already running, or something else changed the
    /// collection during the call.
    /// </exception>
    public static void Reconcile<VM, TItem, TKey>(
        this IVmCollection<VM> collection,
        IEnumerable<TItem> items,
        Func<TItem, TKey> itemKey,
        Func<VM, TKey> childKey,
        Func<TItem, VM> create,
        Action<VM, TItem>? update = null)
        where VM : class, IComponentVM
        where TKey : notnull
    {
        ThrowHelper.ThrowIfNull(collection, nameof(collection));
        ThrowHelper.ThrowIfNull(items, nameof(items));
        ThrowHelper.ThrowIfNull(itemKey, nameof(itemKey));
        ThrowHelper.ThrowIfNull(childKey, nameof(childKey));
        ThrowHelper.ThrowIfNull(create, nameof(create));
        // R5.7: refused inside an evaluation frame before anything changes, else untracked. Each
        // change of the collection is a library mutation of its own open batch (R15.2).
        ReactiveGraph.LibraryOperation("Reconcile()", LibraryOperationKind.Call,
            (collection, items, itemKey, childKey, create, update), static s =>
                Run(s.collection, s.items, s.itemKey, s.childKey, s.create, s.update));
    }

    private static void Run<VM, TItem, TKey>(
        IVmCollection<VM> collection,
        IEnumerable<TItem> items,
        Func<TItem, TKey> itemKey,
        Func<VM, TKey> childKey,
        Func<TItem, VM> create,
        Action<VM, TItem>? update)
        where VM : class, IComponentVM
        where TKey : notnull
    {
        ThrowIfDisposed(collection);
        var identity = collection.GetOwnershipIdentity();
        lock (s_gate)
        {
            if (s_reconciling.TryGetValue(identity, out _))
                throw new InvalidOperationException("Reconcile: this collection is already being reconciled.");
            s_reconciling.Add(identity, identity);
        }
        try
        {
            var snapshot = items.ToList();
            var itemKeys = Keys(snapshot, itemKey, nameof(items));
            // The enumerator reads one membership snapshot. ToList would read Count and then copy.
            var children = new List<VM>();
            foreach (var child in collection) children.Add(child);
            var childKeys = Keys(children, childKey, nameof(collection));
            // The key functions are caller code: they must not have changed the collection.
            var pass = new Pass<VM>(collection, children.Count);
            pass.RequireChildren(children);

            ExceptionDispatchInfo? failure = null;
            var batch = collection.BatchUpdate();
            FirstFailure.Capture(ref failure, () =>
            {
                var kept = pass.RemoveMissing(children, childKeys, new HashSet<TKey>(itemKeys));
                pass.Place(snapshot, itemKeys, kept, create, update);
            });
            FirstFailure.Capture(ref failure, batch.Dispose);
            foreach (var child in pass.Removed) Retire(child, ref failure);
            failure?.Throw();
        }
        finally
        {
            lock (s_gate) s_reconciling.Remove(identity);
        }
    }

    /// <summary>The key of each value, in order. Each key is read once (ADR-0097).</summary>
    private static List<TKey> Keys<T, TKey>(List<T> values, Func<T, TKey> keyOf, string parameterName)
        where TKey : notnull
    {
        var keys = new List<TKey>(values.Count);
        var seen = new HashSet<TKey>();
        foreach (var value in values)
        {
            var key = keyOf(value);
            if (!seen.Add(key))
                throw new ArgumentException($"Reconcile: two entries have the key '{key}'.", parameterName);
            keys.Add(key);
        }
        return keys;
    }

    /// <summary>Ends the life of a removed child, unless it has an owner again (rule 9).</summary>
    private static void Retire(IComponentVM child, ref ExceptionDispatchInfo? failure)
    {
        if (UnownedCandidates.HasOwner(child)) return;
        if (child.Status == ConstructionStatus.Constructed) FirstFailure.Capture(ref failure, child.Destruct);
        FirstFailure.Capture(ref failure, child.Dispose);
    }

    private static void ThrowIfDisposed(IComponentVM collection)
        => ThrowHelper.ThrowIfDisposed(collection.Status == ConstructionStatus.Disposed, collection);

    /// <summary>
    /// The structural changes of one reconcile, and what the collection must hold after each.
    /// </summary>
    private sealed class Pass<VM>(IVmCollection<VM> collection, int count)
        where VM : class, IComponentVM
    {
        private int _count = count;

        /// <summary>The children that this pass took out of the collection, in removal order.</summary>
        internal List<VM> Removed { get; } = [];

        /// <summary>
        /// Removes every child whose key is not wanted, in child order, and returns the others
        /// by key, each with its rank among them.
        /// </summary>
        internal Dictionary<TKey, (VM Child, int Rank)> RemoveMissing<TKey>(
            List<VM> children, List<TKey> keys, HashSet<TKey> wanted)
            where TKey : notnull
        {
            var kept = new Dictionary<TKey, (VM Child, int Rank)>();
            for (var i = 0; i < children.Count; i++)
            {
                var child = children[i];
                var position = kept.Count;
                if (wanted.Contains(keys[i]))
                {
                    kept.Add(keys[i], (child, position));
                    continue;
                }
                Require(position, child);
                try
                {
                    collection.RemoveAt(position);
                }
                finally
                {
                    // A failing subscriber of the removal throws after the child has left.
                    if (!Holds(position, child))
                    {
                        Removed.Add(child);
                        _count--;
                    }
                }
                Require();
            }
            return kept;
        }

        /// <summary>Brings the child of each item to the item's index: a kept child or a new one.</summary>
        internal void Place<TItem, TKey>(
            List<TItem> items,
            List<TKey> keys,
            Dictionary<TKey, (VM Child, int Rank)> kept,
            Func<TItem, VM> create,
            Action<VM, TItem>? update)
            where TKey : notnull
        {
            // The kept children, by rank, that are at their final index. The others stand after
            // the placed ones, in their old order.
            var settled = new bool[kept.Count];
            var placed = new List<VM>(items.Count);
            for (var index = 0; index < items.Count; index++)
            {
                VM child;
                if (kept.TryGetValue(keys[index], out var entry))
                {
                    child = entry.Child;
                    if (!Holds(index, child))
                    {
                        var source = index;
                        for (var rank = 0; rank < entry.Rank; rank++)
                            if (!settled[rank]) source++;
                        Require(source, child);
                        collection.Move(source, index);
                        Require(index, child);
                    }
                    settled[entry.Rank] = true;
                    if (update is not null)
                    {
                        update(child, items[index]);
                        Require(index, child);
                    }
                }
                else
                {
                    child = create(items[index]);
                    Require();
                    collection.Insert(index, child);
                    _count++;
                    Require(index, child);
                }
                placed.Add(child);
            }
            RequireChildren(placed);
        }

        /// <summary>Throws unless the collection holds exactly <paramref name="expected"/>, in order.</summary>
        internal void RequireChildren(List<VM> expected)
        {
            Require();
            var index = 0;
            foreach (var child in collection)
                if (index == expected.Count || !ReferenceEquals(child, expected[index++])) throw ChangedUnexpectedly();
            if (index != expected.Count) throw ChangedUnexpectedly();
        }

        /// <summary>Throws unless the collection is as this pass left it (rule 6).</summary>
        private void Require()
        {
            ThrowIfDisposed(collection);
            if (collection.Count != _count) throw ChangedUnexpectedly();
        }

        private void Require(int index, VM child)
        {
            Require();
            if (!Holds(index, child)) throw ChangedUnexpectedly();
        }

        private bool Holds(int index, VM child)
        {
            try
            {
                return index < collection.Count && ReferenceEquals(collection[index], child);
            }
            catch (ArgumentOutOfRangeException)
            {
                // Another thread removed a child between the two reads.
                return false;
            }
        }

        private static InvalidOperationException ChangedUnexpectedly()
            => new("Reconcile: the collection changed during the call.");
    }
}
