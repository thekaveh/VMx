using System.Collections;
using System.Collections.Specialized;
using System.Runtime.ExceptionServices;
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
    // Membership index (#2503): one entry per child, keyed by its ownership
    // identity. Written only with _children, under _membershipGate.
    private readonly Dictionary<IComponentVM, VM> _memberIndex =
        new(ComponentVMBase.ChildReferenceComparer.Instance);

    // ── Batch-update state (spec/07-group-vm.md §5) ──
    private readonly ContainerBatch _batch;

    // Collects the children population started constructing (see OnConstruct).
    private HashSet<IComponentVM>? _populationJoined;
    private int _disposeRequested;
    private bool _disposeDeferred;
    // A batch close's Reset that found the transaction open (ADR-0266).
    private bool _batchResetPending;
    private bool _membershipTransactionActive;
    private int _membershipTransactionOwnerThreadId;
    private readonly object _membershipGate = new();
    // Start records of the children an auto-construct add attaches while
    // Constructing; the construct walk waits on them (spec/06 §5.1).
    private readonly LateChildStarts _lateStarts = new();

    /// <summary>Test-only access to the late-child start claims.</summary>
    internal LateChildStarts LateStartsForTesting => _lateStarts;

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
        _batch = new ContainerBatch(DeliverCollectionChanged, DeliverBatchReset);
        _autoConstructOnAdd = autoConstructOnAdd;
        _destructOrder = destructOrder;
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
            return HasIdentityLocked(identity);
    }

    ParentTransferToken IParentCompositeVM.DetachForTransfer(IComponentVM vm)
    {
        int index;
        VM child;
        lock (_membershipGate)
        {
            BeginMembershipTransactionLocked();
            index = _children.FindIndex(candidate => ReferenceEquals(candidate, vm));
            if (index < 0 || vm is not VM typed)
            {
                ReleaseMembershipTransactionLocked();
                // No link was written, so this close queues nothing (ADR-0242).
                SelectionInputScope.Leave();
                throw new InvalidOperationException("The recorded parent does not contain the child identity.");
            }
            child = typed;
            _children.RemoveAt(index);
            IndexRemove(child);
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
                        if (_disposeRequested != 0)
                        {
                            child.SetParent(null);
                            return;
                        }
                        IndexAdd(child);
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
                EnsureTransactionCanContinueLocked();
                old = _children[index];
                IndexAdd(value);
                IndexRemove(old);
                _children[index] = value;
                old.SetParent(null);
                value.SetParent(this);
                record = AttachLateStartLocked(value);
            }
            AutoConstructAttached(value, record);
            lock (_membershipGate) EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            propagateDisposeFailure = false;
            var rollbackFailures = new List<Exception>();
            lock (_membershipGate)
            {
                if (old is not null && IsIndexedMemberLocked(value))
                {
                    var actualIndex = _children.FindIndex(
                        child => ReferenceEquals(child, value));
                    IndexAdd(old);
                    IndexRemove(value);
                    _children[actualIndex] = old;
                    old.SetParent(this);
                    value.SetParent(null);
                }
                _lateStarts.Remove(value, record);
            }
            ContainerMembership.Compensate(value, originalStatus, rollbackFailures);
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
    public void Add(VM item)
    {
        // The start record ends after the transaction (ADR-0218 rule 4).
        LateChildStarts.Record? record = null;
        try { AddItem(item, ref record); }
        finally { LateChildStarts.Finish(record); }
    }

    private void AddItem(VM item, ref LateChildStarts.Record? record)
    {
        ThrowHelper.ThrowIfNull(item, nameof(item));
        BeginMembershipTransaction();
        ParentTransferToken? transfer = null;
        var attached = false;
        var originalStatus = item.Status;
        int idx;
        try
        {
            transfer = ComponentOwnership.BeginTransfer(item, this);
            lock (_membershipGate)
            {
                EnsureTransactionCanContinueLocked();
                IndexAdd(item);
                _children.Add(item);
                item.SetParent(this);
                idx = _children.Count - 1;
                attached = true;
                record = AttachLateStartLocked(item);
            }
            AutoConstructAttached(item, record);
            lock (_membershipGate) EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            var rollbackFailures = new List<Exception>();
            lock (_membershipGate)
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
                _lateStarts.Remove(item, record);
            }
            ContainerMembership.Compensate(item, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            EndMembershipTransaction(propagateDisposeFailure: false);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Group attachment failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfer, () =>
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, item, idx)));
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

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
    public void Insert(int index, VM item)
    {
        // The start record ends after the transaction (ADR-0218 rule 4).
        LateChildStarts.Record? record = null;
        try { InsertItem(index, item, ref record); }
        finally { LateChildStarts.Finish(record); }
    }

    private void InsertItem(int index, VM item, ref LateChildStarts.Record? record)
    {
        ThrowHelper.ThrowIfNull(item, nameof(item));
        BeginMembershipTransaction();
        ParentTransferToken? transfer = null;
        var attached = false;
        var originalStatus = item.Status;
        try
        {
            transfer = ComponentOwnership.BeginTransfer(item, this);
            lock (_membershipGate)
            {
                EnsureTransactionCanContinueLocked();
                if (index < 0 || index > _children.Count)
                    throw new ArgumentOutOfRangeException(nameof(index));
                IndexAdd(item);
                _children.Insert(index, item);
                item.SetParent(this);
                attached = true;
                record = AttachLateStartLocked(item);
            }
            AutoConstructAttached(item, record);
            lock (_membershipGate) EnsureTransactionCanContinueLocked();
        }
        catch (Exception originalError)
        {
            var rollbackFailures = new List<Exception>();
            lock (_membershipGate)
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
                _lateStarts.Remove(item, record);
            }
            ContainerMembership.Compensate(item, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            EndMembershipTransaction(propagateDisposeFailure: false);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Group attachment failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfer, () =>
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, item, index)));
        }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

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
                IndexClear();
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
        lock (_membershipGate) return CanPublishCollectionChangeLocked();
    }

    private bool CanPublishCollectionChangeLocked()
        => Volatile.Read(ref _disposeRequested) == 0 && !_disposeDeferred && !IsDisposed();

    /// <summary>
    /// Delivers the outermost batch close's <c>Reset</c> while the membership
    /// transaction is held through its publication (spec/07 §5, ADR-0266). With a
    /// transaction already open, the <c>Reset</c> waits: that transaction delivers
    /// it before it ends. A group whose disposal is requested or deferred delivers
    /// nothing.
    /// </summary>
    private void DeliverBatchReset(NotifyCollectionChangedEventArgs args)
    {
        lock (_membershipGate)
        {
            if (!CanPublishCollectionChangeLocked()) return;
            if (_membershipTransactionActive)
            {
                _batchResetPending = true;
                return;
            }
            BeginMembershipTransactionLocked();
        }
        try { DeliverCollectionChanged(args); }
        catch
        {
            EndMembershipTransaction(propagateDisposeFailure: false);
            throw;
        }
        EndMembershipTransaction();
    }

    /// <summary>Takes a deferred batch <c>Reset</c>; false when none remains to deliver.</summary>
    private bool TakeDeferredBatchReset()
    {
        lock (_membershipGate)
        {
            if (!_batchResetPending) return false;
            _batchResetPending = false;
            return CanPublishCollectionChangeLocked();
        }
    }

    private LateChildStarts.Record? AttachLateStartLocked(VM item)
        => ContainerMembership.AttachLateStartLocked(this, _lateStarts, _autoConstructOnAdd, item);

    private void AutoConstructAttached(VM item, LateChildStarts.Record? record)
        => ContainerMembership.AutoConstructAttached(this, _lateStarts, _autoConstructOnAdd, item, record);

    private void MaybeAutoConstruct(VM item)
        => ContainerMembership.MaybeAutoConstruct(this, _autoConstructOnAdd, item);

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
        if (Volatile.Read(ref _disposeRequested) != 0 || IsDisposed()) return;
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
        lock (_membershipGate) return IsIndexedMemberLocked(child);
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
        if (candidates.Where((candidate, index) =>
                candidates.Take(index).Any(previous => ReferenceEquals(
                    previous.GetOwnershipIdentity(), candidate.GetOwnershipIdentity()))).Any())
            throw new InvalidOperationException(
                "Factory population contains a duplicate child identity " +
                "(duplicate canonical child identity).");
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
                EnsureTransactionCanContinueLocked();
                foreach (var child in candidates)
                {
                    IndexAdd(child);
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
                    MaybeAutoConstruct(child);
            }
            lock (_membershipGate) EnsureTransactionCanContinueLocked();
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
                        IndexRemove(child);
                    }
                }
                var originalStatus = originalStatuses[candidateIndex];
                // Detached first: a deferred compensation destructs only a
                // child with no parent (ADR-0218 rule 7).
                if (ReferenceEquals(child.GetParent(), this)) child.SetParent(null);
                ContainerMembership.Compensate(child, originalStatus, rollbackFailures);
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
            if (_disposeRequested != 0) return;
            if (!WaitForForeignTransactionLocked()) return;
            if (_membershipTransactionActive)
            {
                _disposeDeferred = true;
                return;
            }
            _disposeRequested = 1;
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

    private void EnsureChildAdmission()
    {
        if (Volatile.Read(ref _disposeRequested) != 0 || _disposeDeferred)
            throw new ObjectDisposedException(GetType().Name,
                "Cannot attach a child while the container is disposing.");
        if (_membershipTransactionActive)
            throw new InvalidOperationException(
                "A container membership transaction is already in progress.");
    }

    /// <summary>
    /// Waits, under <c>_membershipGate</c>, until no other thread holds this
    /// container's membership transaction (ADR-0122). A wait that would close a
    /// wait-for cycle records the disposal for the transaction owner instead,
    /// which disposes this container when its transaction ends (#717). Returns
    /// <c>false</c> when the caller has nothing left to do.
    /// </summary>
    private bool WaitForForeignTransactionLocked()
    {
        var caller = Environment.CurrentManagedThreadId;
        var waits = WaitForGraph.Shared;
        while (_membershipTransactionActive && _membershipTransactionOwnerThreadId != caller)
        {
            if (!waits.TryBeginWait(_membershipGate, caller))
            {
                _disposeDeferred = true;
                return false;
            }
            try { Monitor.Wait(_membershipGate); }
            finally { waits.EndWait(caller); }
            if (_disposeRequested != 0) return false;
        }
        return true;
    }

    private void BeginMembershipTransactionLocked()
    {
        // A membership change never waits for another thread's transaction:
        // it fails at once, like a re-entrant change (spec/07 §1.1, ADR-0187).
        // Only disposal waits (WaitForForeignTransactionLocked).
        EnsureChildAdmission();
        _membershipTransactionActive = true;
        _membershipTransactionOwnerThreadId = Environment.CurrentManagedThreadId;
        // Recorded so a disposal that waits for this transaction can see a
        // wait-for cycle (#717).
        WaitForGraph.Shared.Acquire(_membershipGate, _membershipTransactionOwnerThreadId);
        // The transaction is a selection-input scope (ADR-0242). Its end closes it.
        SelectionInputScope.Enter();
    }

    private void ReleaseMembershipTransactionLocked()
    {
        _membershipTransactionActive = false;
        _membershipTransactionOwnerThreadId = 0;
        WaitForGraph.Shared.Release(_membershipGate);
        Monitor.PulseAll(_membershipGate);
    }

    private void BeginMembershipTransaction()
    {
        lock (_membershipGate) BeginMembershipTransactionLocked();
    }

    private void EnsureTransactionCanContinueLocked()
    {
        if (_disposeRequested != 0 || _disposeDeferred)
            throw new ObjectDisposedException(GetType().Name,
                "Cannot attach a child while the container is disposing.");
    }

    private void EndMembershipTransaction(bool propagateDisposeFailure = true)
    {
        // A batch Reset that completed while this transaction was open is
        // published before the transaction is released (ADR-0266).
        ExceptionDispatchInfo? resetFailure = null;
        while (TakeDeferredBatchReset())
            FirstFailure.Capture(ref resetFailure,
                () => DeliverCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Reset)));
        bool dispose;
        lock (_membershipGate)
        {
            ReleaseMembershipTransactionLocked();
            // The deferral stays set until Dispose admits it, so no other
            // thread's structural change is admitted between this release and
            // Dispose (#1153, the CompositeVM twin of #1064).
            dispose = _disposeDeferred;
        }
        // Closes the scope after the gate is released: a queued Select and
        // Deselect notification runs with no container lock held (ADR-0242).
        try { SelectionInputScope.Leave(); }
        finally
        {
            if (dispose)
            {
                try { Dispose(); }
                catch when (!propagateDisposeFailure) { }
            }
        }
        if (propagateDisposeFailure) resetFailure?.Throw();
    }

    // ── Membership index (#2503) ──────────────────────────────────────────────
    // Every write to _children calls one of these under _membershipGate, in the
    // same locked section. An add indexes the child before the list changes, so
    // a refused duplicate key leaves the list unchanged.

    private void IndexAdd(VM child) => _memberIndex.Add(child.GetOwnershipIdentity(), child);

    // Removes only this child's own entry, never another member's.
    private void IndexRemove(VM child)
    {
        var identity = child.GetOwnershipIdentity();
        if (_memberIndex.TryGetValue(identity, out var stored) && ReferenceEquals(stored, child))
            _memberIndex.Remove(identity);
    }

    private void IndexClear() => _memberIndex.Clear();

    // Whether a member has this ownership identity.
    private bool HasIdentityLocked(IComponentVM? identity)
        => identity is not null && _memberIndex.ContainsKey(identity);

    // Whether this exact VM is a member: its identity finds the entry, and the
    // entry is this VM (the reference check of the list scan it replaces).
    private bool IsIndexedMemberLocked(IComponentVM? child)
    {
        if (child is null) return false;
        var identity = child.GetOwnershipIdentity();
        return _memberIndex.TryGetValue(identity, out var stored) && ReferenceEquals(stored, child);
    }

    private VM RemoveAtLocked(int index)
    {
        var item = _children[index];
        _children.RemoveAt(index);
        IndexRemove(item);
        if (ReferenceEquals(item.GetParent(), this)) item.SetParent(null);
        return item;
    }
}
