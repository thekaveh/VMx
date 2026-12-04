using System.Collections.Specialized;

namespace VMx.Internal;

/// <summary>
/// The ref-counted collection-change batch shared by composites and groups
/// (spec/06-composite-vm.md §4.1, spec/07-group-vm.md §5). A change inside an open batch
/// only marks it dirty; the
/// outermost close delivers one <c>Reset</c> if any change occurred.
/// The depth and the dirty flag change under one lock, so batches opened and
/// closed on several threads keep an exact depth, and a change that marks the
/// batch dirty is never lost to a concurrent close (#1344). Delivery runs
/// outside the lock. A close that finds the container's disposal requested or
/// deferred delivers nothing, so that close raises no local event without its hub
/// message. The check is best-effort: a disposal that another thread requests
/// after it and before the hub publish still lets the local <c>Reset</c> go
/// without a hub message. Every unbatched change has the same window, because
/// <see cref="ContainerMembership.DeliverCollectionChanged{TContainer, VM}"/>
/// reads its publish check after the local handlers.
/// </summary>
internal sealed class ContainerBatch
{
    private readonly Action<NotifyCollectionChangedEventArgs> _deliver;
    private readonly Func<bool> _canDeliverReset;
    private readonly object _gate = new();
    private int _depth;
    private bool _dirty;

    /// <param name="deliver">The container's local-event and hub delivery.</param>
    /// <param name="canDeliverReset">
    /// False once the container's disposal is requested or deferred (the
    /// container's hub publish check, ADR-0190); the outermost close
    /// then drops the pending <c>Reset</c>.
    /// </param>
    internal ContainerBatch(
        Action<NotifyCollectionChangedEventArgs> deliver,
        Func<bool> canDeliverReset)
    {
        _deliver = deliver;
        _canDeliverReset = canDeliverReset;
    }

    /// <summary>
    /// Test-only probe: runs in <see cref="Raise"/> after it sees an open
    /// batch and before it marks the batch dirty. Null in production.
    /// </summary>
    internal Action? RaiseProbe { get; set; }

    /// <summary>Opens one batch level; disposing the handle closes it once.</summary>
    internal IDisposable Enter()
    {
        lock (_gate) _depth++;
        return new Handle(this);
    }

    /// <summary>Delivers <paramref name="args"/> now, or marks an open batch dirty.</summary>
    internal void Raise(NotifyCollectionChangedEventArgs args)
    {
        lock (_gate)
        {
            if (_depth > 0)
            {
                RaiseProbe?.Invoke();
                _dirty = true;
                return;
            }
        }
        _deliver(args);
    }

    private void Exit()
    {
        lock (_gate)
        {
            _depth--;
            if (_depth != 0 || !_dirty) return;
            _dirty = false;
        }
        if (!_canDeliverReset()) return;
        _deliver(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset));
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
