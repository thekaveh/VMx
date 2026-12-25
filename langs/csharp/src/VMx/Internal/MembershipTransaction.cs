using System.Collections.Specialized;
using System.Runtime.ExceptionServices;
using VMx.Components;
using VMx.Lifecycle;
using VMx.Reactive;

namespace VMx.Internal;

/// <summary>
/// The membership-transaction state, the deferred batch <c>Reset</c>, the
/// member index and the child and population attach bodies that a composite
/// and a group share (spec/06 §4.1 to §4.3, spec/07 §1.1 and §5, ADR-0122,
/// ADR-0187, ADR-0218, ADR-0266). Every field is guarded by the owner's
/// <c>_membershipGate</c>, which the unit uses and never replaces; the unit
/// takes no lock of its own. Only composites pass the optional hooks: the
/// staged-flag reset (<c>onRelease</c>) and the <c>Current</c> publication
/// gate (<c>canRunDeferredDispose</c>).
/// </summary>
internal sealed class MembershipTransaction<TOwner, VM>
    where TOwner : ComponentVMBase, IParentCompositeVM
    where VM : class, IComponentVM
{
    private readonly TOwner _owner;
    private readonly object _gate;
    private readonly List<VM> _children;
    private readonly LateChildStarts _lateStarts;
    private readonly bool _autoConstructOnAdd;
    private readonly Func<bool> _isDisposed;
    private readonly Action<NotifyCollectionChangedEventArgs> _deliver;
    private readonly Action<NotifyCollectionChangedEventArgs> _raise;
    private readonly Action? _onRelease;
    private readonly Func<bool>? _canRunDeferredDispose;

    // Membership index (#2503): one entry per child, keyed by its ownership
    // identity. Written only with the children list, under the gate.
    private readonly Dictionary<IComponentVM, VM> _memberIndex =
        new(ComponentVMBase.ChildReferenceComparer.Instance);

    private bool _active;
    private int _ownerThreadId;
    private int _disposeRequested;
    private bool _disposeDeferred;
    // A batch close's Reset that found the transaction open (ADR-0266).
    private bool _batchResetPending;

    /// <summary>
    /// Test-only seam: runs in <see cref="EndMembershipTransaction"/> before each
    /// locked step that can release the transaction. Production code never sets it.
    /// </summary>
    internal Action? EndTransactionProbeForTesting { get; set; }

    /// <param name="owner">The composite or group that owns the children.</param>
    /// <param name="gate">The owner's membership gate.</param>
    /// <param name="children">The owner's children list, read and written under the gate.</param>
    /// <param name="lateStarts">The owner's late-child start records.</param>
    /// <param name="autoConstructOnAdd">Whether an add auto-constructs a constructed owner's child.</param>
    /// <param name="isDisposed">The owner's <c>IsDisposed</c> check.</param>
    /// <param name="deliver">The owner's local-event and hub delivery of one change.</param>
    /// <param name="raise">The owner's batched collection-change raise.</param>
    /// <param name="onRelease">Composite only: resets the staged flag under the gate at release.</param>
    /// <param name="canRunDeferredDispose">Composite only: the <c>Current</c> publication gate of a deferred disposal.</param>
    internal MembershipTransaction(
        TOwner owner,
        object gate,
        List<VM> children,
        LateChildStarts lateStarts,
        bool autoConstructOnAdd,
        Func<bool> isDisposed,
        Action<NotifyCollectionChangedEventArgs> deliver,
        Action<NotifyCollectionChangedEventArgs> raise,
        Action? onRelease = null,
        Func<bool>? canRunDeferredDispose = null)
    {
        _owner = owner;
        _gate = gate;
        _children = children;
        _lateStarts = lateStarts;
        _autoConstructOnAdd = autoConstructOnAdd;
        _isDisposed = isDisposed;
        _deliver = deliver;
        _raise = raise;
        _onRelease = onRelease;
        _canRunDeferredDispose = canRunDeferredDispose;
    }

    // ── State (read or written under the gate) ────────────────────────────────

    /// <summary>Whether a membership transaction is open. Caller holds the gate.</summary>
    internal bool ActiveLocked => _active;

    /// <summary>The thread that holds the open transaction. Caller holds the gate.</summary>
    internal int OwnerThreadIdLocked => _ownerThreadId;

    /// <summary>Whether disposal was requested. Readable without the gate.</summary>
    internal bool DisposeRequested => Volatile.Read(ref _disposeRequested) != 0;

    /// <summary>Whether disposal was deferred to the end of a transaction or publication. Caller holds the gate.</summary>
    internal bool DisposeDeferredLocked => _disposeDeferred;

    /// <summary>Whether disposal is requested or deferred. Caller holds the gate.</summary>
    internal bool DisposalPendingLocked => _disposeRequested != 0 || _disposeDeferred;

    /// <summary>Records that disposal starts now. Caller holds the gate.</summary>
    internal void RequestDisposeLocked() => _disposeRequested = 1;

    /// <summary>Defers disposal until the open transaction or publication ends. Caller holds the gate.</summary>
    internal void DeferDisposeLocked() => _disposeDeferred = true;

    /// <summary>
    /// Whether a local and hub publication may run: neither disposal is pending
    /// nor the owner disposed. Caller holds the gate.
    /// </summary>
    internal bool CanPublishLocked() => !DisposalPendingLocked && !_isDisposed();

    // ── Membership transaction ────────────────────────────────────────────────

    /// <summary>Opens a membership transaction under the gate (spec/07 §1.1, ADR-0187).</summary>
    internal void BeginMembershipTransaction()
    {
        lock (_gate) BeginMembershipTransactionLocked();
    }

    /// <summary>
    /// Opens a membership transaction. Caller holds the gate. A membership change
    /// never waits for another thread's transaction: it fails at once, like a
    /// re-entrant change (spec/07 §1.1, ADR-0187). Only disposal waits
    /// (<see cref="WaitForForeignTransactionLocked"/>).
    /// </summary>
    internal void BeginMembershipTransactionLocked()
    {
        EnsureChildAdmission();
        _active = true;
        _ownerThreadId = Environment.CurrentManagedThreadId;
        // Recorded so a disposal that waits for this transaction can see a
        // wait-for cycle (#717).
        WaitForGraph.Shared.Acquire(_gate, _ownerThreadId);
        // The transaction is a selection-input scope (ADR-0242). Its end closes it.
        SelectionInputScope.Enter();
    }

    /// <summary>
    /// Clears the transaction and wakes the waiters. Caller holds the gate. The
    /// owner's <c>onRelease</c> runs first, under the same gate.
    /// </summary>
    internal void ReleaseMembershipTransactionLocked()
    {
        _active = false;
        _ownerThreadId = 0;
        _onRelease?.Invoke();
        WaitForGraph.Shared.Release(_gate);
        Monitor.PulseAll(_gate);
    }

    /// <summary>
    /// Waits, under the gate, until no other thread holds the transaction
    /// (ADR-0122). A wait that would close a wait-for cycle records the disposal
    /// for the transaction owner instead, which disposes the owner when its
    /// transaction ends (#717). Returns <c>false</c> when the caller has nothing
    /// left to do. Caller holds the gate.
    /// </summary>
    internal bool WaitForForeignTransactionLocked()
    {
        var caller = Environment.CurrentManagedThreadId;
        var waits = WaitForGraph.Shared;
        while (_active && _ownerThreadId != caller)
        {
            if (!waits.TryBeginWait(_gate, caller))
            {
                _disposeDeferred = true;
                return false;
            }
            try { Monitor.Wait(_gate); }
            finally { waits.EndWait(caller); }
            if (_disposeRequested != 0) return false;
        }
        return true;
    }

    /// <summary>Throws when the owner is disposing. Caller holds the gate.</summary>
    internal void EnsureTransactionCanContinueLocked()
    {
        if (_disposeRequested != 0 || _disposeDeferred)
            throw new ObjectDisposedException(_owner.GetType().Name,
                "Cannot attach a child while the container is disposing.");
    }

    private void EnsureChildAdmission()
    {
        if (Volatile.Read(ref _disposeRequested) != 0 || _disposeDeferred)
            throw new ObjectDisposedException(_owner.GetType().Name,
                "Cannot attach a child while the container is disposing.");
        if (_active)
            throw new InvalidOperationException(
                "A container membership transaction is already in progress.");
    }

    /// <summary>
    /// Ends the transaction (spec/06 §4.1, ADR-0266). Each pass checks for a
    /// deferred batch <c>Reset</c> and, when none is pending, releases the
    /// transaction, both under one locked section (#2735). A batch that closes
    /// between two passes finds the transaction still open, so it parks its
    /// <c>Reset</c> for the next pass, which delivers it before the release.
    /// A deferred disposal then runs once the gate is free.
    /// </summary>
    internal void EndMembershipTransaction(bool propagateDisposeFailure = true)
    {
        ExceptionDispatchInfo? resetFailure = null;
        bool dispose;
        while (true)
        {
            EndTransactionProbeForTesting?.Invoke();
            var deliverReset = false;
            lock (_gate)
            {
                if (_batchResetPending)
                {
                    _batchResetPending = false;
                    deliverReset = CanPublishLocked();
                }
                else
                {
                    ReleaseMembershipTransactionLocked();
                    // The deferral stays set until Dispose admits it, so no other
                    // thread's structural change is admitted between this release
                    // and Dispose (#1064, #1153).
                    dispose = _disposeDeferred && (_canRunDeferredDispose?.Invoke() ?? true);
                    break;
                }
            }
            if (deliverReset)
                FirstFailure.Capture(ref resetFailure,
                    () => _deliver(new NotifyCollectionChangedEventArgs(NotifyCollectionChangedAction.Reset)));
        }
        // Closes the scope after the gate is released: a queued Select and
        // Deselect notification runs with no container lock held (ADR-0242).
        try { SelectionInputScope.Leave(); }
        finally
        {
            if (dispose)
            {
                try { _owner.Dispose(); }
                catch when (!propagateDisposeFailure) { }
            }
        }
        if (propagateDisposeFailure) resetFailure?.Throw();
    }

    // ── Deferred batch Reset ──────────────────────────────────────────────────

    /// <summary>
    /// Delivers the outermost batch close's <c>Reset</c> while the membership
    /// transaction is held through its publication (spec/07 §5, ADR-0266). With a
    /// transaction already open, the <c>Reset</c> waits: that transaction delivers
    /// it before it ends. An owner whose disposal is requested or deferred
    /// delivers nothing.
    /// </summary>
    internal void DeliverBatchReset(NotifyCollectionChangedEventArgs args)
    {
        lock (_gate)
        {
            if (!CanPublishLocked()) return;
            if (_active)
            {
                _batchResetPending = true;
                return;
            }
            BeginMembershipTransactionLocked();
        }
        try { _deliver(args); }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

    // ── Member index (#2503) ──────────────────────────────────────────────────
    // Every write to the children list calls one of these under the gate, in the
    // same locked section. An add indexes the child before the list changes, so
    // a refused duplicate key leaves the list unchanged. Each also commits the
    // membership node there (R15.2).

    internal void IndexAdd(VM child)
    {
        _memberIndex.Add(child.GetOwnershipIdentity(), child);
        CommitMembershipLocked();
    }

    // Removes only this child's own entry, never another member's.
    internal void IndexRemove(VM child)
    {
        var identity = child.GetOwnershipIdentity();
        if (_memberIndex.TryGetValue(identity, out var stored) && ReferenceEquals(stored, child))
            _memberIndex.Remove(identity);
        CommitMembershipLocked();
    }

    internal void IndexClear()
    {
        _memberIndex.Clear();
        CommitMembershipLocked();
    }

    /// <summary>
    /// R15.1, R15.2: commits the membership node (Count, enumeration, the
    /// indexer and Snapshot()) where the children list changes, under the
    /// gate, as a mark only. The mutation around it settles; every message it
    /// delivers, the selection and status messages included, reads it fresh.
    /// </summary>
    internal void CommitMembershipLocked()
    {
        if (ReactiveGraph.NativeTracking) _owner.CommitNative(nameof(ICollection<VM>.Count));
    }

    // Whether a member has this ownership identity.
    internal bool HasIdentityLocked(IComponentVM? identity)
        => identity is not null && _memberIndex.ContainsKey(identity);

    // Whether this exact VM is a member: its identity finds the entry, and the
    // entry is this VM (the reference check of the list scan it replaces).
    internal bool IsIndexedMemberLocked(IComponentVM? child)
    {
        if (child is null) return false;
        var identity = child.GetOwnershipIdentity();
        return _memberIndex.TryGetValue(identity, out var stored) && ReferenceEquals(stored, child);
    }

    // ── Lifecycle of an attached child ────────────────────────────────────────

    internal LateChildStarts.Record? AttachLateStartLocked(VM item)
        => ContainerMembership.AttachLateStartLocked(_owner, _lateStarts, _autoConstructOnAdd, item);

    internal void AutoConstructAttached(VM item, LateChildStarts.Record? record)
        => ContainerMembership.AutoConstructAttached(_owner, _lateStarts, _autoConstructOnAdd, item, record);

    internal void MaybeAutoConstruct(VM item)
        => ContainerMembership.MaybeAutoConstruct(_owner, _autoConstructOnAdd, item);

    /// <summary>
    /// The lifecycle compensation of a failed attempt for one child (spec/06 §4.2,
    /// ADR-0218). A population passes <paramref name="detachFromOwner"/>: it
    /// detaches a child that still names the owner first, because a deferred
    /// compensation destructs only a child with no parent (ADR-0218 rule 7). An
    /// add or a replacement does not detach: a refused add leaves the link of the
    /// child that already belongs to this owner in place (COMP-039).
    /// </summary>
    internal void CompensateAttempt(
        VM child, ConstructionStatus originalStatus, List<Exception> failures, bool detachFromOwner = false)
    {
        if (detachFromOwner && ReferenceEquals(child.GetParent(), _owner)) child.SetParent(null);
        ContainerMembership.Compensate(child, originalStatus, failures);
    }

    /// <summary>
    /// The one attach body of an add, an insert and a replacement (spec/06
    /// §4.2, §4.3; ADR-0218). <paramref name="placeLocked"/> runs under the
    /// gate: it places the child in the list and returns the index it now sits
    /// at. A composite passes its admission steps as callbacks:
    /// <paramref name="stageLocked"/> marks the attached child uncommitted,
    /// <paramref name="unstageLocked"/> clears that mark on rollback, and
    /// <paramref name="admitAfterCommit"/> admits the child once the old
    /// parent's detach commits. A group passes none of them.
    /// <paramref name="failureMessage"/> is the owner's rollback failure text.
    /// A replacement also passes <paramref name="undoLocked"/>, which the
    /// rollback runs under the gate in place of removing the attached child,
    /// and <paramref name="publish"/>, which runs with the index in place of
    /// the single <c>Add</c> raise.
    /// </summary>
    internal void Attach(
        VM item,
        Func<int> placeLocked,
        Action<VM>? stageLocked,
        Action? unstageLocked,
        Action? admitAfterCommit,
        string failureMessage,
        Action<VM>? undoLocked = null,
        Action<int>? publish = null)
    {
        ThrowHelper.ThrowIfNull(item, nameof(item));
        LateChildStarts.Record? record = null;
        try
        {
            BeginMembershipTransaction();
            ParentTransferToken? transfer = null;
            var attached = false;
            var originalStatus = item.Status;
            int index;
            try
            {
                transfer = ComponentOwnership.BeginTransfer(item, _owner);
                lock (_gate)
                {
                    EnsureTransactionCanContinueLocked();
                    index = placeLocked();
                    attached = true;
                    stageLocked?.Invoke(item);
                    record = AttachLateStartLocked(item);
                }
                AutoConstructAttached(item, record);
                lock (_gate) EnsureTransactionCanContinueLocked();
            }
            catch (Exception originalError)
            {
                var rollbackFailures = new List<Exception>();
                lock (_gate)
                {
                    if (undoLocked is not null)
                        undoLocked(item);
                    else
                    {
                        var attachedIndex = attached
                            ? _children.FindIndex(child => ReferenceEquals(child, item))
                            : -1;
                        if (attachedIndex >= 0)
                        {
                            _children.RemoveAt(attachedIndex);
                            IndexRemove(item);
                            item.SetParent(null);
                        }
                    }
                    unstageLocked?.Invoke();
                    _lateStarts.Remove(item, record);
                }
                CompensateAttempt(item, originalStatus, rollbackFailures);
                try { transfer?.Rollback(); }
                catch (Exception error) { rollbackFailures.Add(error); }
                EndMembershipTransaction(propagateDisposeFailure: false);
                if (rollbackFailures.Count > 0)
                    throw new AggregateException(
                        failureMessage,
                        new[] { originalError }.Concat(rollbackFailures));
                throw;
            }
            try
            {
                try
                {
                    ComponentOwnership.CommitThenPublish(transfer, () =>
                    {
                        // Admitted after the old parent's detach commit (COMP-006).
                        admitAfterCommit?.Invoke();
                        if (publish is not null)
                            publish(index);
                        else
                            _raise(new NotifyCollectionChangedEventArgs(
                                NotifyCollectionChangedAction.Add, item, index));
                    });
                }
                catch
                {
                    EndMembershipTransaction(propagateDisposeFailure: false);
                    throw;
                }
                EndMembershipTransaction();
            }
            // R4.2 (c): the committed child of an activated owner is activated
            // once the transaction ended, with no lock held.
            finally { _owner.ActivateAttachedChild(item); }
        }
        // The start record ends after the transaction, on success or failure (ADR-0218 rule 4).
        finally { LateChildStarts.Finish(record); }
    }

    /// <summary>
    /// The one factory-population body (spec/06 §4.2, §6; ADR-0218): one
    /// transaction, one parent transfer per candidate, one locked section that
    /// places them all, their constructions through
    /// <paramref name="constructChild"/>, and one compensation pass when a step
    /// fails. A composite passes its staging as callbacks:
    /// <paramref name="stageLocked"/> marks the population uncommitted,
    /// <paramref name="unstageLocked"/> clears that mark on rollback, and
    /// <paramref name="admitAfterCommit"/> admits it once the old parents'
    /// detaches commit. <paramref name="afterFailure"/> runs last on a failure,
    /// after the rollback or when the transaction cannot begin, with whether a
    /// child hook started. A group passes none of them.
    /// </summary>
    internal void AttachPopulation(
        VM[] candidates,
        Action<VM> constructChild,
        Action? stageLocked,
        Action? unstageLocked,
        Action? admitAfterCommit,
        Action? onCommitted,
        Func<VM, int> indexOf,
        Action<bool>? afterFailure,
        string failureMessage)
    {
        try { BeginMembershipTransaction(); }
        catch
        {
            afterFailure?.Invoke(false);
            throw;
        }
        var transfers = new List<ParentTransferToken?>();
        var originalStatuses = new List<ConstructionStatus>();
        var hooksStarted = false;
        try
        {
            using (ComponentOwnership.BeginReservationBatch(candidates))
            {
                foreach (var child in candidates)
                {
                    var transfer = ComponentOwnership.BeginTransfer(child, _owner);
                    transfers.Add(transfer);
                    originalStatuses.Add(child.Status);
                }
            }
            lock (_gate)
            {
                EnsureTransactionCanContinueLocked();
                foreach (var child in candidates)
                {
                    IndexAdd(child);
                    _children.Add(child);
                    child.SetParent(_owner);
                }
                stageLocked?.Invoke();
            }

            // Populate the complete snapshot before invoking hooks, but never
            // execute user lifecycle code while holding the membership gate.
            hooksStarted = true;
            foreach (var child in candidates) constructChild(child);
            lock (_gate) EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            var rollbackFailures = new List<Exception>();
            for (var candidateIndex = candidates.Length - 1; candidateIndex >= 0; candidateIndex--)
            {
                if (candidateIndex >= originalStatuses.Count) continue;
                var child = candidates[candidateIndex];
                lock (_gate)
                {
                    var attached = _children.FindIndex(item => ReferenceEquals(item, child));
                    if (attached >= 0)
                    {
                        _children.RemoveAt(attached);
                        IndexRemove(child);
                    }
                }
                var originalStatus = originalStatuses[candidateIndex];
                CompensateAttempt(child, originalStatus, rollbackFailures, detachFromOwner: true);
            }
            if (unstageLocked is not null)
                lock (_gate) unstageLocked();
            try
            {
                for (var index = transfers.Count - 1; index >= 0; index--)
                {
                    try { transfers[index]?.Rollback(); }
                    catch (Exception error) { rollbackFailures.Add(error); }
                }
            }
            finally { EndMembershipTransaction(propagateDisposeFailure: false); }
            afterFailure?.Invoke(hooksStarted);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    failureMessage,
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            try
            {
                ComponentOwnership.CommitThenPublish(transfers, () =>
                {
                    // Admitted after the old parents' detach commits (COMP-006).
                    admitAfterCommit?.Invoke();
                    onCommitted?.Invoke();
                    foreach (var child in candidates)
                    {
                        var index = indexOf(child);
                        if (index >= 0)
                            _raise(new NotifyCollectionChangedEventArgs(
                                NotifyCollectionChangedAction.Add, child, index));
                    }
                });
            }
            catch
            {
                EndMembershipTransaction(propagateDisposeFailure: false);
                throw;
            }
            EndMembershipTransaction();
        }
        // R4.2 (c): the committed population of an activated owner is
        // activated once the transaction ended, with no lock held.
        finally { _owner.ActivateAttached(candidates); }
    }
}
