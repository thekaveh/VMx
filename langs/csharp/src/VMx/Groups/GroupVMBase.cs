using System.Collections;
using System.Collections.Specialized;
using VMx.Collections;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Services;

namespace VMx.Groups;

/// <summary>
/// Abstract base for all GroupVM variants. Implements <see cref="IGroupVM{VM}"/>
/// on top of <see cref="ComponentVMBase"/>: ordered peer-child collection with
/// <see cref="INotifyCollectionChanged"/> events, and coordinated Construct /
/// Destruct / Dispose for the child hierarchy.
///
/// GroupVM differs from CompositeVMBase by having no <c>Current</c> selection slot
/// and no child-navigation commands. Children are peers, not navigable.
///
/// See spec/07-group-vm.md.
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public abstract class GroupVMBase<VM> : ComponentVMBase, IGroupVM<VM>,
    IParentCompositeVM, IObservableMembershipSource<VM>
    where VM : class, IComponentVM
{
    private readonly bool _autoConstructOnAdd;
    private readonly ChildOrder _destructOrder;

    // ── Children backing store ────────────────────────────────────────────────
    private readonly List<VM> _children = new();

    // ── Batch-update state (spec/07-group-vm.md §5) ──
    private readonly ContainerBatch _batch;

    // Collects the children population started constructing (see OnConstruct).
    private HashSet<IComponentVM>? _populationJoined;
    private readonly object _membershipGate = new();
    // The membership transaction, the deferred batch Reset and the member index,
    // shared with CompositeVM (MembershipTransaction).
    private readonly MembershipTransaction<GroupVMBase<VM>, VM> _membership;
    // Start records of the children an auto-construct add attaches while
    // Constructing; the construct walk waits on them (spec/06 §5.1).
    private readonly LateChildStarts _lateStarts = new();

    /// <summary>Test-only access to the late-child start claims.</summary>
    internal LateChildStarts LateStartsForTesting => _lateStarts;

    /// <summary>
    /// Test-only seam: runs in EndMembershipTransaction before each locked step
    /// that can release the transaction. Production code never sets it.
    /// </summary>
    internal Action? EndTransactionProbeForTesting
    {
        get => _membership.EndTransactionProbeForTesting;
        set => _membership.EndTransactionProbeForTesting = value;
    }

    // ── INotifyCollectionChanged ──────────────────────────────────────────────
    /// <inheritdoc/>
    public event NotifyCollectionChangedEventHandler? CollectionChanged;

    /// <inheritdoc/>
    public IReadOnlyList<VM> Snapshot()
    {
        lock (_membershipGate) return _children.ToArray();
    }

    /// <inheritdoc/>
    public IDisposable SubscribeMembership(Action callback) =>
        MembershipSubscription.Subscribe(this, callback);

    // ── Constructor ───────────────────────────────────────────────────────────

    /// <summary>
    /// Initializes the group base.
    /// </summary>
    protected GroupVMBase(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool autoConstructOnAdd,
        Action? onConstruct,
        Action? onDestruct)
        : this(name, hint, hub, dispatcher, autoConstructOnAdd, onConstruct, onDestruct,
            ChildOrder.Insertion)
    {
    }

    /// <summary>
    /// Initializes the group base with an explicit child destruct order
    /// (ADR-0161). <paramref name="destructOrder"/> sets the order in which
    /// destruct and dispose walk the children; construct order is unchanged.
    /// </summary>
    protected GroupVMBase(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool autoConstructOnAdd,
        Action? onConstruct,
        Action? onDestruct,
        ChildOrder destructOrder)
        : base(name, hint, hub, dispatcher, onConstruct, onDestruct)
    {
        _autoConstructOnAdd = autoConstructOnAdd;
        _destructOrder = destructOrder;
        _membership = new MembershipTransaction<GroupVMBase<VM>, VM>(
            this, _membershipGate, _children, _lateStarts, autoConstructOnAdd,
            () => IsDisposed(), DeliverCollectionChanged, RaiseCollectionChanged);
        _batch = new ContainerBatch(DeliverCollectionChanged, _membership.DeliverBatchReset);
    }

    /// <summary>
    /// Initializes the group base with an empty <c>Hint</c>, the default the
    /// builders use (spec/10 §4).
    /// </summary>
    protected GroupVMBase(
        string name,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool autoConstructOnAdd = false,
        Action? onConstruct = null,
        Action? onDestruct = null)
        : this(name, string.Empty, hub, dispatcher, autoConstructOnAdd, onConstruct, onDestruct)
    {
    }

    /// <summary>
    /// Initializes the group base from the builder state. Not public API: it
    /// forwards to the overload that takes the destruct order (ADR-0161).
    /// </summary>
    private protected GroupVMBase(GroupVMOptions<VM> state)
        : this(state.Name!, state.Hint, state.Hub!, state.Dispatcher!,
            state.AutoConstructOnAdd, state.OnConstruct, state.OnDestruct, state.DestructOrder)
    {
    }

    // ── IParentCompositeVM (non-generic; children may call Select/Deselect) ────
    // GroupVM has no selection concept; these are deliberate no-ops.

    bool IParentCompositeVM.SupportsChildSelection => false;
    IComponentVM IParentCompositeVM.Owner => this;
    IParentCompositeVM? IParentCompositeVM.OwnerParent => Parent;
    IComponentVM? IParentCompositeVM.CurrentChild => null;
    void IParentCompositeVM.SelectChild(IComponentVM vm) { /* no-op: GroupVM has no selection */ }
    void IParentCompositeVM.DeselectChild(IComponentVM vm) { /* no-op: GroupVM has no selection */ }
    void IParentCompositeVM.ChildDisposed(IComponentVM vm) { /* no-op: GroupVM has no selection */ }
    bool IParentCompositeVM.ContainsChild(IComponentVM vm)
    {
        var identity = vm.GetOwnershipIdentity();
        lock (_membershipGate)
            return _membership.HasIdentityLocked(identity);
    }

    ParentTransferToken IParentCompositeVM.DetachForTransfer(IComponentVM vm)
    {
        int index;
        VM child;
        lock (_membershipGate)
        {
            _membership.BeginMembershipTransactionLocked();
            index = _children.FindIndex(candidate => ReferenceEquals(candidate, vm));
            if (index < 0 || vm is not VM typed)
            {
                _membership.ReleaseMembershipTransactionLocked();
                // No link was written, so this close queues nothing (ADR-0242).
                SelectionInputScope.Leave();
                throw new InvalidOperationException("The recorded parent does not contain the child identity.");
            }
            child = typed;
            _children.RemoveAt(index);
            _membership.IndexRemove(child);
        }
        return new ParentTransferToken(
            commit: () =>
            {
                try
                {
                    RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Remove, child, index));
                }
                catch
                {
                    EndMembershipTransaction(propagateDisposeFailure: false);
                    throw;
                }
                EndMembershipTransaction();
            },
            rollback: () =>
            {
                try
                {
                    lock (_membershipGate)
                    {
                        if (_membership.DisposeRequested)
                        {
                            child.SetParent(null);
                            return;
                        }
                        _membership.IndexAdd(child);
                        _children.Insert(Math.Min(index, _children.Count), child);
                        child.SetParent(this);
                    }
                }
                finally { EndMembershipTransaction(propagateDisposeFailure: false); }
            });
    }

    // ── IList<VM>: count / indexer ────────────────────────────────────────────

    /// <inheritdoc/>
    public int Count { get { lock (_membershipGate) return _children.Count; } }

    /// <inheritdoc/>
    public bool IsReadOnly => false;

    /// <inheritdoc/>
    public VM this[int index]
    {
        get { lock (_membershipGate) return _children[index]; }
        set
        {
            // The start record ends after the transaction (ADR-0218 rule 4).
            LateChildStarts.Record? record = null;
            try { Replace(index, value, ref record); }
            finally { LateChildStarts.Finish(record); }
        }
    }

    private void Replace(int index, VM value, ref LateChildStarts.Record? record)
    {
        ThrowHelper.ThrowIfNull(value, nameof(value));
        BeginMembershipTransaction();
        ParentTransferToken? transfer = null;
        VM? old = null;
        var propagateDisposeFailure = true;
        var originalStatus = value.Status;
        try
        {
            transfer = ComponentOwnership.BeginTransfer(value, this);
            lock (_membershipGate)
            {
                _membership.EnsureTransactionCanContinueLocked();
                old = _children[index];
                _membership.IndexAdd(value);
                _membership.IndexRemove(old);
                _children[index] = value;
                old.SetParent(null);
                value.SetParent(this);
                record = _membership.AttachLateStartLocked(value);
            }
            _membership.AutoConstructAttached(value, record);
            lock (_membershipGate) _membership.EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            propagateDisposeFailure = false;
            var rollbackFailures = new List<Exception>();
            lock (_membershipGate)
            {
                if (old is not null && _membership.IsIndexedMemberLocked(value))
                {
                    var actualIndex = _children.FindIndex(
                        child => ReferenceEquals(child, value));
                    _membership.IndexAdd(old);
                    _membership.IndexRemove(value);
                    _children[actualIndex] = old;
                    old.SetParent(this);
                    value.SetParent(null);
                }
                _lateStarts.Remove(value, record);
            }
            _membership.CompensateAttempt(value, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            // A failed or refused replacement must end its transaction, or
            // later changes fail and a disposal waits forever (#718).
            EndMembershipTransaction(propagateDisposeFailure: false);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Group replacement failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfer, () =>
            {
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Remove, old, index));
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, value, index));
            });
        }
        catch
        {
            propagateDisposeFailure = false;
            throw;
        }
        finally { EndMembershipTransaction(propagateDisposeFailure); }
    }

    // ── IList<VM>: mutation ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public void Add(VM item) => Attach(item, () =>
    {
        _membership.IndexAdd(item);
        _children.Add(item);
        item.SetParent(this);
        return _children.Count - 1;
    });

    // The attach body of Add and Insert is shared with CompositeVM (MembershipTransaction).
    private void Attach(VM item, Func<int> placeLocked) => _membership.Attach(
        item,
        placeLocked,
        stageLocked: null,
        unstageLocked: null,
        admitAfterCommit: null,
        failureMessage: "Group attachment failed and rollback could not restore lifecycle state.");

    /// <inheritdoc/>
    public bool Remove(VM item)
    {
        // Holds the transaction through publication (spec/07 §1.1, ADR-0264).
        BeginMembershipTransaction();
        bool found = false;
        try
        {
            int idx;
            VM? removed = null;
            lock (_membershipGate)
            {
                idx = _children.FindIndex(candidate => ReferenceEquals(candidate, item));
                if (idx >= 0) removed = RemoveAtLocked(idx);
            }
            if (removed is not null)
            {
                found = true;
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Remove, removed, idx));
            }
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
        return found;
    }

    /// <inheritdoc/>
    public void Insert(int index, VM item) => Attach(item, () =>
    {
        if (index < 0 || index > _children.Count)
            throw new ArgumentOutOfRangeException(nameof(index));
        _membership.IndexAdd(item);
        _children.Insert(index, item);
        item.SetParent(this);
        return index;
    });

    /// <inheritdoc/>
    public void Move(int fromIndex, int toIndex)
    {
        // Holds the transaction through publication (spec/07 §1.1, ADR-0264).
        BeginMembershipTransaction();
        try
        {
            VM? moved = null;
            lock (_membershipGate)
            {
                ValidateMoveIndex(fromIndex, nameof(fromIndex));
                ValidateMoveIndex(toIndex, nameof(toIndex));
                if (fromIndex != toIndex)
                {
                    moved = _children[fromIndex];
                    _children.RemoveAt(fromIndex);
                    _children.Insert(toIndex, moved);
                }
            }
            if (moved is not null)
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Move, moved, toIndex, fromIndex));
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

    /// <inheritdoc/>
    public void RemoveAt(int index)
    {
        // Holds the transaction through publication (spec/07 §1.1, ADR-0264).
        BeginMembershipTransaction();
        try
        {
            VM item;
            lock (_membershipGate) item = RemoveAtLocked(index);
            RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                NotifyCollectionChangedAction.Remove, item, index));
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

    /// <inheritdoc/>
    public void Clear()
    {
        // Holds the transaction through publication (spec/07 §1.1, ADR-0264).
        var removedAny = false;
        BeginMembershipTransaction();
        try
        {
            lock (_membershipGate)
            {
                removedAny = _children.Count > 0;
                foreach (var child in _children)
                    if (ReferenceEquals(child.GetParent(), this))
                        child.SetParent(null);
                _children.Clear();
                _membership.IndexClear();
            }
            if (removedAny)
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Reset));
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

    /// <summary>
    /// Opens a ref-counted batch window. Mutations inside suppress individual
    /// <see cref="CollectionChanged"/> events and hub messages. The outermost
    /// dispose fires a single <c>Reset</c> event, followed by one hub
    /// <see cref="CollectionChangedMessage{T}"/> Reset, iff any mutation
    /// occurred during the batch.
    /// </summary>
    public IDisposable BatchUpdate() => _batch.Enter();

    private void RaiseCollectionChanged(NotifyCollectionChangedEventArgs args) => _batch.Raise(args);

    /// <summary>
    /// Raises the local event, then publishes one equivalent
    /// <see cref="CollectionChangedMessage{T}"/> sent by this group through the
    /// hub's ordinary <c>Send</c> (spec/01 §1.4, ADR-0142). Callers run outside
    /// the membership gate, so hub subscribers never hold it. A group whose
    /// disposal is requested or deferred publishes nothing (spec/01 §1.4,
    /// ADR-0190).
    /// </summary>
    private void DeliverCollectionChanged(NotifyCollectionChangedEventArgs args)
        => ContainerMembership.DeliverCollectionChanged<GroupVMBase<VM>, VM>(
            this, CollectionChanged, args,
            static group => group.CanPublishCollectionChange());

    /// <summary>
    /// Read after the local handlers return, so a handler that requests or
    /// defers this group's disposal suppresses the hub message (#1351).
    /// </summary>
    private bool CanPublishCollectionChange()
    {
        lock (_membershipGate) return _membership.CanPublishLocked();
    }

    private void ValidateMoveIndex(int index, string parameterName)
    {
        if (index < 0 || index >= _children.Count)
            throw new ArgumentOutOfRangeException(parameterName, index,
                $"Move index must be in [0, {_children.Count}).");
    }

    // ── IList<VM>: query ──────────────────────────────────────────────────────

    /// <inheritdoc/>
    public bool Contains(VM item) => IsMember(item);

    /// <inheritdoc/>
    public int IndexOf(VM item) => IndexOfIdentity(item);

    /// <inheritdoc/>
    public void CopyTo(VM[] array, int arrayIndex)
    {
        lock (_membershipGate) _children.CopyTo(array, arrayIndex);
    }

    /// <inheritdoc/>
    public IEnumerator<VM> GetEnumerator() => Snapshot().GetEnumerator();

    /// <inheritdoc/>
    IEnumerator IEnumerable.GetEnumerator() => Snapshot().GetEnumerator();

    private int IndexOfIdentity(VM item)
    {
        lock (_membershipGate)
            return _children.FindIndex(candidate => ReferenceEquals(candidate, item));
    }

    // ── Lifecycle overrides ───────────────────────────────────────────────────

    /// <summary>
    /// Overrides Construct to populate + construct every child.
    /// Called by the base Construct() between Constructing → Constructed transitions.
    /// </summary>
    protected override void OnConstruct()
    {
        base.OnConstruct(); // invoke user's onConstruct callback if any
        // Population and the walk are post-hook container actions: a foreign
        // dispose that superseded this hook stops them, and Construct()
        // returns without an error (spec/02 §2.4, ADR-0218 rule 5).
        if (_membership.DisposeRequested || IsDisposed()) return;
        // Children whose construct population started are joined, not restarted.
        var joined = new HashSet<IComponentVM>(ComponentVMBase.ChildReferenceComparer.Instance);
        _populationJoined = joined;

        try { PopulateChildren(); }
        finally { _populationJoined = null; }
        // This walk's scope of start records; begun before its snapshot. It
        // stays open until the commit step, which ends it.
        var lateWalk = _lateStarts.BeginWalk(this);
        var visited = new HashSet<IComponentVM>(ComponentVMBase.ChildReferenceComparer.Instance);
        var commit = ConstructCommitForRunningHook();
        var walk = TransitionChildrenAsync(
            ContainerConstructWalk.Enumerate(
                () => Snapshot().ToArray(), _autoConstructOnAdd, joined, visited, lateWalk),
            construct: true,
            after: null,
            joined: joined,
            join: child => lateWalk.Join(child, IsMember),
            seal: _autoConstructOnAdd ? () => SealOrNextLate(joined, visited, lateWalk, commit) : null,
            isMember: IsMember);
        // A failed or abandoned walk ends its own scope; a committed one already did.
        _ = walk.ContinueWith(
            _ => lateWalk.End(),
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
        CompleteLifecycleHookAfter(walk);
    }

    private IComponentVM? SealOrNextLate(
        ISet<IComponentVM> joined, ISet<IComponentVM> visited, LateChildStarts.Walk lateWalk, Action commit)
        => ContainerConstructWalk.SealOrNextLate(
            _membershipGate, _children, joined, visited, lateWalk, commit);

    /// <summary>Whether <paramref name="child"/> is a member now (the construct walk's check).</summary>
    private bool IsMember(IComponentVM child)
    {
        lock (_membershipGate) return _membership.IsIndexedMemberLocked(child);
    }

    /// <summary>
    /// Called once per Construct() to populate the children collection from
    /// the configured factory. Default: no-op (children were added manually).
    /// Sealed subclasses override to evaluate their factory and Add children.
    /// </summary>
    protected virtual void PopulateChildren() { }

    /// <summary>Attaches one factory population as an all-or-nothing transaction.</summary>
    protected void AttachPopulation(IEnumerable<VM> children, Action? onCommitted = null)
    {
        var candidates = children.ToArray();
        // One identity set keeps the duplicate check linear (#2743).
        var seen = new HashSet<IComponentVM>(ChildReferenceComparer.Instance);
        foreach (var candidate in candidates)
        {
            if (!seen.Add(candidate.GetOwnershipIdentity()))
                throw new InvalidOperationException(
                    "Factory population contains a duplicate child identity " +
                    "(duplicate canonical child identity).");
        }
        BeginMembershipTransaction();
        var transfers = new List<ParentTransferToken?>();
        var originalStatuses = new List<ConstructionStatus>();
        try
        {
            using (ComponentOwnership.BeginReservationBatch(candidates))
            {
                foreach (var child in candidates)
                {
                    var transfer = ComponentOwnership.BeginTransfer(child, this);
                    transfers.Add(transfer);
                    originalStatuses.Add(child.Status);
                }
            }
            lock (_membershipGate)
            {
                _membership.EnsureTransactionCanContinueLocked();
                foreach (var child in candidates)
                {
                    _membership.IndexAdd(child);
                    _children.Add(child);
                    child.SetParent(this);
                }

            }

            foreach (var child in candidates)
            {
                if (Status == ConstructionStatus.Constructing)
                {
                    child.Construct();
                    // A child population left pending is joined, never restarted.
                    if (child.Status is not ConstructionStatus.Constructed
                        and not ConstructionStatus.Disposed)
                        _populationJoined?.Add(child);
                }
                else
                    _membership.MaybeAutoConstruct(child);
            }
            lock (_membershipGate) _membership.EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            var rollbackFailures = new List<Exception>();
            for (var candidateIndex = candidates.Length - 1; candidateIndex >= 0; candidateIndex--)
            {
                if (candidateIndex >= originalStatuses.Count) continue;
                var child = candidates[candidateIndex];
                lock (_membershipGate)
                {
                    var attached = _children.FindIndex(item => ReferenceEquals(item, child));
                    if (attached >= 0)
                    {
                        _children.RemoveAt(attached);
                        _membership.IndexRemove(child);
                    }
                }
                var originalStatus = originalStatuses[candidateIndex];
                _membership.CompensateAttempt(child, originalStatus, rollbackFailures, detachFromOwner: true);
            }
            try
            {
                for (var index = transfers.Count - 1; index >= 0; index--)
                {
                    try { transfers[index]?.Rollback(); }
                    catch (Exception error) { rollbackFailures.Add(error); }
                }
            }
            finally { EndMembershipTransaction(propagateDisposeFailure: false); }
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Group population failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfers, () =>
            {
                onCommitted?.Invoke();
                foreach (var child in candidates)
                {
                    var index = IndexOfIdentity(child);
                    if (index >= 0)
                        RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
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

    /// <summary>
    /// Overrides Destruct: destructs all children in the configured destruct
    /// order (ADR-0161).
    /// </summary>
    protected override void OnDestruct()
    {
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            Snapshot().ToArray().InDestructOrder(_destructOrder),
            construct: false,
            after: () => base.OnDestruct()));
    }

    /// <summary>
    /// Dispose cascade (LIFE-013): recursively dispose each child depth-first, then self.
    /// </summary>
#pragma warning disable CA2215 // DisposeWithChildren runs the base disposal at its hook-lease boundary (LIFE-015).
    public override void Dispose()
#pragma warning restore CA2215
    {
        VM[] snapshot;
        lock (_membershipGate)
        {
            if (_membership.DisposeRequested) return;
            if (!_membership.WaitForForeignTransactionLocked()) return;
            if (_membership.ActiveLocked)
            {
                _membership.DeferDisposeLocked();
                return;
            }
            _membership.RequestDisposeLocked();
            snapshot = _children.ToArray().InDestructOrder(_destructOrder);
        }
        // Depth-first: dispose each child before self, in the configured
        // destruct order (ADR-0161). Snapshot with ToArray so a
        // child whose Dispose() reentrantly removes a sibling cannot invalidate the
        // enumerator (parity with OnConstruct/OnDestruct and CompositeVMBase.Dispose).
        // The cascade runs at the base's admitted-hook boundary (LIFE-015): a
        // foreign disposal cleans no child while this container's hook runs.
        // No lock is held here, so the hook can finish while this call waits.
        DisposeWithChildren(snapshot);
    }

    // ── IComponentVM.Type ─────────────────────────────────────────────────────

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Group;

    private void BeginMembershipTransaction() => _membership.BeginMembershipTransaction();

    private void EndMembershipTransaction(bool propagateDisposeFailure = true) =>
        _membership.EndMembershipTransaction(propagateDisposeFailure);

    private VM RemoveAtLocked(int index)
    {
        var item = _children[index];
        _children.RemoveAt(index);
        _membership.IndexRemove(item);
        if (ReferenceEquals(item.GetParent(), this)) item.SetParent(null);
        return item;
    }
}
