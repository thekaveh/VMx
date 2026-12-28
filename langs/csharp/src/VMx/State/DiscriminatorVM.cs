using System.Reactive.Subjects;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Reactive;

namespace VMx.State;

/// <summary>
/// Owns one active discriminator key with modal precedence helpers.
/// </summary>
/// <typeparam name="TKey">Discriminator key type.</typeparam>
public sealed class DiscriminatorVM<TKey> : IDisposable, INativeNodeSource
    where TKey : notnull
{
    private readonly Subject<TKey> _activeChanged = new();
    private readonly Stack<TKey> _modalStack = new();
    private TKey _activeKey;
    private bool _disposed;

    // The key changes that wait for delivery, in order. A change that a subscriber
    // makes while it receives a key waits here, so every subscriber receives the
    // keys in order (ADR-0474, spec/22). _gate orders a change from another thread.
    private readonly object _gate = new();
    private readonly Queue<TKey> _pending = new();
    private bool _delivering;

    /// <summary>Creates a discriminator with the initial active key.</summary>
    public DiscriminatorVM(TKey initial)
    {
        _activeKey = initial;
    }

    // ActiveKey and ModalDepth are native nodes of registered reactive state
    // (R15.1). Each mutation is one library operation: it is refused inside an
    // evaluation frame (R5.7), and commits each node where its value changes,
    // before ActiveChanged delivers (R15.2).

    private void TrackNative(string name)
    {
        if (ReactiveGraph.NativeTracking && !_disposed) NativeNodes.Track(this, name);
    }

    private void CommitNative(string name)
    {
        if (ReactiveGraph.NativeTracking) NativeNodes.Commit(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(ActiveKey) or nameof(ModalDepth))) return false;
        TrackNative(name);
        return true;
    }

    /// <summary>Currently active key.</summary>
    public TKey ActiveKey
    {
        get
        {
            TrackNative(nameof(ActiveKey));
            return _activeKey;
        }
    }

    /// <summary>Observable of active-key changes.</summary>
    public IObservable<TKey> ActiveChanged => _activeChanged.CompletesAfterDispose();

    /// <summary>Number of saved modal frames.</summary>
    public int ModalDepth
    {
        get
        {
            TrackNative(nameof(ModalDepth));
            return _modalStack.Count;
        }
    }

    /// <summary>Returns <see langword="true"/> when <paramref name="key"/> is active.</summary>
    public bool IsActive(TKey key) => EqualityComparer<TKey>.Default.Equals(ActiveKey, key);

    /// <summary>Set the active key and abandon any saved modal history.</summary>
    public void SetActiveKey(TKey key)
        => ReactiveGraph.LibraryOperation("SetActiveKey()", LibraryOperationKind.Publication, (Self: this, Key: key),
            static s =>
            {
                if (s.Self._disposed) return;
                s.Self.EmptyModalStack();
                s.Self.SetActiveKeyPreservingModals(s.Key);
            });

    /// <summary>Activate <paramref name="modalKey"/> and remember the previous key.</summary>
    public void ModalOpen(TKey modalKey)
        => ReactiveGraph.LibraryOperation("ModalOpen()", LibraryOperationKind.Publication, (Self: this, Key: modalKey),
            static s =>
            {
                if (s.Self._disposed) return;
                s.Self._modalStack.Push(s.Self._activeKey);
                s.Self.CommitNative(nameof(ModalDepth));
                s.Self.SetActiveKeyPreservingModals(s.Key);
            });

    /// <summary>Restore the active key that preceded the most recent modal.</summary>
    public void ModalClose()
        => ReactiveGraph.LibraryOperation("ModalClose()", LibraryOperationKind.Publication, this, static self =>
        {
            if (self._disposed || self._modalStack.Count == 0) return;
            var previous = self._modalStack.Pop();
            self.CommitNative(nameof(ModalDepth));
            self.SetActiveKeyPreservingModals(previous);
        });

    /// <summary>Release all saved modal frames without changing the active key.</summary>
    public void ClearModals()
        => ReactiveGraph.LibraryOperation("ClearModals()", LibraryOperationKind.Publication, this, static self =>
        {
            if (!self._disposed) self.EmptyModalStack();
        });

    /// <summary>Complete the active-changed stream. Idempotent.</summary>
    public void Dispose()
        => ReactiveGraph.LibraryOperation("Dispose()", LibraryOperationKind.Publication, this,
            static self => self.DisposeCore());

    private void DisposeCore()
    {
        if (_disposed) return;
        _disposed = true;
        lock (_gate) _pending.Clear();
        EmptyModalStack();
        if (ReactiveGraph.NativeTracking) NativeNodes.Drop(this);
        // A throwing completion observer must not skip disposing the subject.
        // Run every step, then rethrow the first failure (#768).
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(ref firstError, _activeChanged.OnCompleted);
        FirstFailure.Capture(ref firstError, _activeChanged.Dispose);
        firstError?.Throw();
    }

    private void EmptyModalStack()
    {
        if (_modalStack.Count == 0) return;
        _modalStack.Clear();
        CommitNative(nameof(ModalDepth));
    }

    private void SetActiveKeyPreservingModals(TKey key)
    {
        if (IsActive(key)) return;
        _activeKey = key;
        CommitNative(nameof(ActiveKey));
        lock (_gate) _pending.Enqueue(key);
        DeliverPending();
    }

    // Delivers the waiting key changes in order, unless another call already does.
    private void DeliverPending()
    {
        while (true)
        {
            TKey next;
            lock (_gate)
            {
                if (_delivering || _pending.Count == 0) return;
                _delivering = true;
                next = _pending.Dequeue();
            }
            try
            {
                _activeChanged.OnNext(next);
            }
            finally
            {
                lock (_gate) _delivering = false;
            }
        }
    }
}
