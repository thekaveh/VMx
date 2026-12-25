using System.Collections.Specialized;
using VMx.Reactive;

namespace VMx.Internal;

/// <summary>
/// The ref-counted collection-change batch shared by composites and groups
/// (spec/06-composite-vm.md §4.1, spec/07-group-vm.md §5). A change inside an open batch
/// only marks it dirty; the
/// outermost close delivers one <c>Reset</c> if any change occurred.
/// The depth and the dirty flag change under one lock, so batches opened and
/// closed on several threads keep an exact depth, and a change that marks the
/// batch dirty is never lost to a concurrent close (#1344). Delivery runs
/// outside the lock.
/// </summary>
/// <remarks>
/// The <c>Reset</c> belongs to the container's membership transaction (ADR-0266):
/// the container's <c>deliverReset</c> opens that transaction, or defers the
/// <c>Reset</c> until an open one ends, and it drops the <c>Reset</c> once the
/// container's disposal is requested or deferred. Every unbatched change is
/// delivered by <c>deliver</c> while the container already holds the transaction,
/// because <see cref="ContainerMembership.DeliverCollectionChanged{TContainer, VM}"/>
/// reads its publish check after the local handlers.
/// </remarks>
internal sealed class ContainerBatch
{
    private readonly Action<NotifyCollectionChangedEventArgs> _deliver;
    private readonly Action<NotifyCollectionChangedEventArgs> _deliverReset;
    private readonly object _gate = new();
    private int _depth;
    private bool _dirty;

    /// <param name="deliver">The container's local-event and hub delivery of one unbatched change.</param>
    /// <param name="deliverReset">
    /// The container's delivery of the outermost close's <c>Reset</c>: it holds
    /// the membership transaction through publication, or defers the <c>Reset</c>
    /// until the open transaction ends (ADR-0266).
    /// </param>
    internal ContainerBatch(
        Action<NotifyCollectionChangedEventArgs> deliver,
        Action<NotifyCollectionChangedEventArgs> deliverReset)
    {
        _deliver = deliver;
        _deliverReset = deliverReset;
    }

    /// <summary>
    /// Test-only probe: runs in <see cref="Raise"/> after it sees an open
    /// batch and before it marks the batch dirty. Null in production.
    /// </summary>
    internal Action? BeforeMarkDirtyForTesting { get; set; }

    /// <summary>Opens one batch level; disposing the handle closes it once.</summary>
    internal IDisposable Enter()
    {
        // R5.7: opening a batch is a library operation; closing it is not refused.
        ReactiveGraph.RefuseInFrame("BatchUpdate()");
        lock (_gate) _depth++;
        return new Handle(this);
    }

    /// <summary>
    /// The kind of a structural mutation now (R15.2): inside an open batch its
    /// native commits settle when the batch closes.
    /// </summary>
    internal LibraryOperationKind MutationKind
    {
        get
        {
            lock (_gate) return _depth > 0 ? LibraryOperationKind.Batched : LibraryOperationKind.Mutation;
        }
    }

    /// <summary>Delivers <paramref name="args"/> now, or marks an open batch dirty.</summary>
    internal void Raise(NotifyCollectionChangedEventArgs args)
    {
        lock (_gate)
        {
            if (_depth > 0)
            {
                BeforeMarkDirtyForTesting?.Invoke();
                _dirty = true;
                return;
            }
        }
        _deliver(args);
    }

    // R15.2: the outermost close delivers the Reset as a publication of the
    // container, which settles the batch's native commits once, after it.
    private void Exit()
    {
        lock (_gate)
        {
            _depth--;
            if (_depth != 0 || !_dirty) return;
            _dirty = false;
        }
        _deliverReset(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
    }

    /// <summary>The handle <see cref="Enter"/> returns.</summary>
    private sealed class Handle : IDisposable
    {
        private readonly ContainerBatch _owner;
        private bool _disposed;

        internal Handle(ContainerBatch owner) => _owner = owner;

        /// <summary>Closes the batch and emits a Reset event if mutations occurred.</summary>
        public void Dispose()
        {
            if (_disposed) return;
            _disposed = true;
            _owner.Exit();
        }
    }
}
