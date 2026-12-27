using System.Collections;
using System.Collections.Specialized;
using VMx.Collections;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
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

    // The membership is one native node of registered reactive state (R15.1):
    // Count, enumeration, the indexer, Snapshot() and the IList queries read it.
    // It commits where the children list changes (MembershipTransaction), and
    // the local collection-change emission publishes it.

    /// <inheritdoc/>
    public IReadOnlyList<VM> Snapshot()
    {
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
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
    public int Count
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
            lock (_membershipGate) return _children.Count;
        }
    }

    /// <inheritdoc/>
    public bool IsReadOnly => false;

    /// <inheritdoc/>
    public VM this[int index]
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
            lock (_membershipGate) return _children[index];
        }
        set => Mutate("Indexer assignment", (Self: this, Index: index, Value: value),
            static s => s.Self.Replace(s.Index, s.Value));
    }

    /// <summary>
    /// Runs a structural change. While native tracking is on, it is one
    /// library mutation (R5.7, R15.2): refused inside an evaluation frame and
    /// run untracked. Inside an open batch, its commits keep reads fresh and
    /// settle when the batch closes.
    /// </summary>
    private void Mutate<TState>(string operation, TState state, Action<TState> change)
    {
        if (ReactiveGraph.NativeTracking) ReactiveGraph.RunOperation(operation, _batch.MutationKind, state, change);
        else change(state);
    }

    // The attach body is shared with Add, Insert and CompositeVM (MembershipTransaction).
    private void Replace(int index, VM value)
    {
        ThrowHelper.ThrowIfNull(value, nameof(value));
        VM? old = null;
        _membership.Attach(
            value,
            placeLocked: () =>
            {
                old = _children[index];
                _membership.IndexAdd(value);
                _membership.IndexRemove(old);
                _children[index] = value;
                old.SetParent(null);
                value.SetParent(this);
                return index;
            },
            stageLocked: null,
            unstageLocked: null,
            admitAfterCommit: null,
            failureMessage: "Group replacement failed and rollback could not restore lifecycle state.",
            undoLocked: _ =>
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
            },
            publish: _ =>
            {
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Remove, old, index));
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, value, index));
            });
    }

    // ── IList<VM>: mutation ───────────────────────────────────────────────────

    /// <inheritdoc/>
    public void Add(VM item) => Mutate("Add()", (Self: this, Item: item), static s => s.Self.AddChild(s.Item));

    private void AddChild(VM item) => Attach(item, () =>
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
        if (!ReactiveGraph.NativeTracking) return RemoveChild(item);
        return ReactiveGraph.RunOperation("Remove()", _batch.MutationKind, (Self: this, Item: item),
            static s => s.Self.RemoveChild(s.Item));
    }

    private bool RemoveChild(VM item)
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
        => Mutate("Insert()", (Self: this, Index: index, Item: item), static s => s.Self.InsertChild(s.Index, s.Item));

    private void InsertChild(int index, VM item) => Attach(item, () =>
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
        => Mutate("Move()", (Self: this, From: fromIndex, To: toIndex), static s => s.Self.MoveChild(s.From, s.To));

    private void MoveChild(int fromIndex, int toIndex)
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
                    _membership.CommitMembershipLocked();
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
        => Mutate("RemoveAt()", (Self: this, Index: index), static s => s.Self.RemoveChildAt(s.Index));

    private void RemoveChildAt(int index)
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
    public void Clear() => Mutate("Clear()", this, static self => self.ClearChildren());

    private void ClearChildren()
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
    public bool Contains(VM item)
    {
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
        return IsMember(item);
    }

    /// <inheritdoc/>
    public int IndexOf(VM item)
    {
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
        return IndexOfIdentity(item);
    }

    /// <inheritdoc/>
    public void CopyTo(VM[] array, int arrayIndex)
    {
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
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
        // R15.2: a population is one write.
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Mutation,
            (Self: this, Children: children, OnCommitted: onCommitted),
            static s => s.Self.AttachPopulationNow(s.Children, s.OnCommitted));

    private void AttachPopulationNow(IEnumerable<VM> children, Action? onCommitted)
    {
        var candidates = children.ToArray();
        foreach (var candidate in candidates) ThrowHelper.ThrowIfNull(candidate, nameof(children));
        // One identity set keeps the duplicate check linear (#2743).
        var seen = new HashSet<IComponentVM>(ChildReferenceComparer.Instance);
        foreach (var candidate in candidates)
        {
            if (!seen.Add(candidate.GetOwnershipIdentity()))
                throw new InvalidOperationException(
                    "Factory population contains a duplicate child identity " +
                    "(duplicate canonical child identity).");
        }
        // The population body is shared with CompositeVM (MembershipTransaction).
        _membership.AttachPopulation(
            candidates,
            constructChild: child =>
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
            },
            stageLocked: null,
            unstageLocked: null,
            admitAfterCommit: null,
            onCommitted: onCommitted,
            indexOf: IndexOfIdentity,
            afterFailure: null,
            failureMessage: "Group population failed and rollback could not restore lifecycle state.");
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
        ReactiveGraph.RefuseInFrame("Dispose()");
        // The disposal starts here, also when a membership transaction
        // defers the rest of it (R3.4, R4.3, R13.3 steps 1 and 2).
        if (!BeginDisposal()) return;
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

    /// <summary>The children that the activation of this container cascades to, in container order (R4.1 step 2).</summary>
    private protected override IEnumerable<IComponentVM> ReactiveChildren() => Snapshot();

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => name is nameof(Count) ? name : base.NativeNodeOf(name);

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
