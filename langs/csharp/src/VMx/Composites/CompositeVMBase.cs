using System.Collections;
using System.Collections.Specialized;
using System.Runtime.ExceptionServices;
using VMx.Collections;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Composites;

/// <summary>
/// Abstract base for all CompositeVM variants.  Implements <see cref="ICompositeVM{VM}"/>
/// on top of <see cref="ComponentVMBase"/>: ordered child collection with
/// <see cref="INotifyCollectionChanged"/> events, <see cref="Current"/> selection,
/// and coordinated Construct / Destruct / Dispose for the child hierarchy.
///
/// See spec/06-composite-vm.md.
/// </summary>
/// <typeparam name="VM">The child viewmodel type.</typeparam>
public abstract class CompositeVMBase<VM> : ComponentVMBase, ICompositeVM<VM>,
    IParentCompositeVM, IObservableMembershipSource<VM>
    where VM : class, IComponentVM
{
    private readonly bool _asyncSelection;
    private readonly bool _autoConstructOnAdd;
    private readonly ChildOrder _destructOrder;
    private readonly Func<IEnumerable<VM>, VM?>? _currentSelector;
    private readonly Action<VM?>? _onCurrentChanged;

    // ── Children backing store ────────────────────────────────────────────────
    private readonly List<VM> _children = new();

    // ── Current selection ─────────────────────────────────────────────────────
    private VM? _current;

    // ── Batch-update state (spec/06-composite-vm.md §4.1) ──
    private readonly ContainerBatch _batch;

    // Collects the children population started constructing (see OnConstruct).
    private HashSet<IComponentVM>? _populationJoined;
    private int _activeCurrentPublications;
    // The threads that publish a current change under the lease above. A
    // Dispose from one of them defers to the lease: waiting there for another
    // thread's transaction could deadlock the selection (spec/06 §3.2, #1064).
    private readonly List<int> _currentPublicationThreads = new();
    // The child an in-flight Add, Insert or replacement attached and has not
    // admitted yet; its rollback may still remove it (#1064). Such a child is
    // not a member for selection (spec/06 §4.3 rule 2, ADR-0173).
    private VM? _pendingAdmission;
    // The children an in-flight AttachPopulation attached and has not
    // committed yet; like _pendingAdmission, not members for selection (#1148).
    private VM[]? _stagedPopulation;
    // Set while the open membership transaction is uncommitted: its rollback
    // could still undo a staged attach, population or transfer detach. The
    // owner thread's selection calls are refused in that window (spec/06 §4.3
    // rule 4, ADR-0173). Cleared at the commit and when the transaction ends.
    private bool _transactionStaged;
    private readonly object _membershipGate = new();
    // The membership transaction, the deferred batch Reset and the member index,
    // shared with GroupVM (MembershipTransaction).
    private readonly MembershipTransaction<CompositeVMBase<VM>, VM> _membership;
    // Start records of the children an auto-construct add attaches while
    // Constructing; the construct walk waits on them (spec/06 §5.1).
    private readonly LateChildStarts _lateStarts = new();

    /// <summary>Test-only access to the late-child start claims.</summary>
    internal LateChildStarts LateStartsForTesting => _lateStarts;

    /// <summary>Whether a thread holds this container's membership transaction.</summary>
    internal bool MembershipTransactionActiveForTesting
    {
        get { lock (_membershipGate) return _membership.ActiveLocked; }
    }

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

    // ── ICompositeVM: Current ─────────────────────────────────────────────────

    /// <inheritdoc/>
    public VM? Current
    {
        get
        {
            // A native node of registered reactive state (R15.1).
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Current));
            lock (_membershipGate) return _current;
        }
        set => ReactiveGraph.LibraryOperation("Current assignment", LibraryOperationKind.Call, (Self: this, Value: value),
            static s => s.Self.SetCurrent(s.Value, async: s.Self._asyncSelection));
    }

    bool IParentCompositeVM.SupportsChildSelection => true;
    IComponentVM IParentCompositeVM.Owner => this;
    IParentCompositeVM? IParentCompositeVM.OwnerParent => Parent;

    // ── IList<VM> ─────────────────────────────────────────────────────────────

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


    // The attach body is shared with Add, Insert and GroupVM (MembershipTransaction).
    private void Replace(int index, VM value)
    {
        ThrowHelper.ThrowIfNull(value, nameof(value));
        VM? old = null;
        _membership.Attach(
            value,
            placeLocked: () =>
            {
                // old keeps this composite as its parent until the commit,
                // which frees it and clears Current in one locked section.
                // No other container can adopt it while it is still
                // current here (COMP-006), and a rollback can always put
                // it back (#1219).
                old = _children[index];
                _membership.IndexAdd(value);
                _membership.IndexRemove(old);
                _children[index] = value;
                value.SetParent(this);
                return index;
            },
            stageLocked: StageAdmissionLocked,
            unstageLocked: () => _pendingAdmission = null,
            admitAfterCommit: AdmitAfterTransferCommit,
            failureMessage: "Container replacement failed and rollback could not restore lifecycle state.",
            undoLocked: _ =>
            {
                if (old is not null && _membership.IsIndexedMemberLocked(value))
                {
                    var actualIndex = _children.FindIndex(
                        child => ReferenceEquals(child, value));
                    _membership.IndexAdd(old);
                    _membership.IndexRemove(value);
                    _children[actualIndex] = old;
                    value.SetParent(null);
                }
            },
            publish: _ => PublishEvery(
                // Frees old, and clears Current only while it is still
                // the replaced child, in one locked section.
                () => DetachClearingCurrent(old!),
                () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Remove, old, index)),
                () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, value, index))));
    }

    // ── Constructor ───────────────────────────────────────────────────────────

    /// <summary>
    /// Initializes the composite base.
    /// </summary>
    protected CompositeVMBase(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool asyncSelection,
        bool autoConstructOnAdd,
        Action? onConstruct,
        Action? onDestruct,
        Func<IEnumerable<VM>, VM?>? currentSelector,
        Action<VM?>? onCurrentChanged)
        : this(name, hint, hub, dispatcher, asyncSelection, autoConstructOnAdd,
            onConstruct, onDestruct, currentSelector, onCurrentChanged, ChildOrder.Insertion)
    {
    }

    /// <summary>
    /// Initializes the composite base with an explicit child destruct order
    /// (ADR-0161). <paramref name="destructOrder"/> sets the order in which
    /// destruct and dispose walk the children; construct order is unchanged.
    /// </summary>
    protected CompositeVMBase(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool asyncSelection,
        bool autoConstructOnAdd,
        Action? onConstruct,
        Action? onDestruct,
        Func<IEnumerable<VM>, VM?>? currentSelector,
        Action<VM?>? onCurrentChanged,
        ChildOrder destructOrder)
        : base(name, hint, hub, dispatcher, onConstruct, onDestruct)
    {
        _asyncSelection = asyncSelection;
        _autoConstructOnAdd = autoConstructOnAdd;
        _destructOrder = destructOrder;
        _currentSelector = currentSelector;
        _onCurrentChanged = onCurrentChanged;
        _membership = new MembershipTransaction<CompositeVMBase<VM>, VM>(
            this, _membershipGate, _children, _lateStarts, autoConstructOnAdd,
            () => IsDisposed(), DeliverCollectionChanged, RaiseCollectionChanged,
            onRelease: () => _transactionStaged = false,
            canRunDeferredDispose: () => _activeCurrentPublications == 0);
        _batch = new ContainerBatch(DeliverCollectionChanged, _membership.DeliverBatchReset);
    }

    /// <summary>
    /// Initializes the composite base with an empty <c>Hint</c>, the default
    /// the builders use (spec/10 §4).
    /// </summary>
    protected CompositeVMBase(
        string name,
        IMessageHub hub,
        IDispatcher dispatcher,
        bool asyncSelection = false,
        bool autoConstructOnAdd = false,
        Action? onConstruct = null,
        Action? onDestruct = null,
        Func<IEnumerable<VM>, VM?>? currentSelector = null,
        Action<VM?>? onCurrentChanged = null)
        : this(
            name,
            string.Empty,
            hub,
            dispatcher,
            asyncSelection,
            autoConstructOnAdd,
            onConstruct,
            onDestruct,
            currentSelector,
            onCurrentChanged)
    {
    }

    /// <summary>
    /// Initializes the composite base from the builder state. Not public API: it
    /// forwards to the overload that takes the destruct order (ADR-0161).
    /// </summary>
    private protected CompositeVMBase(CompositeVMOptions<VM> state)
        : this(state.Name!, state.Hint, state.Hub!, state.Dispatcher!,
            state.AsyncSelection, state.AutoConstructOnAdd, state.OnConstruct, state.OnDestruct,
            state.Current, state.OnCurrentChanged, state.DestructOrder)
    {
    }

    // ── IParentCompositeVM (non-generic, used by ComponentVMBase for selection) ─

    IComponentVM? IParentCompositeVM.CurrentChild
    {
        get
        {
            // The Current native node, read through the parent interface (R15.1, R5.3).
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Current));
            lock (_membershipGate) return _current;
        }
    }

    // The child Select() and Deselect() paths run the checks of
    // SelectComponent and DeselectComponent, but a refusal changes nothing
    // and raises nothing (spec/05 §6, spec/06 §3.1, ADR-0188).
    void IParentCompositeVM.SelectChild(IComponentVM vm)
    {
        if (vm is not VM typed || !CanSelectComponentIgnoringDestructing(typed)) return;
        SetCurrent(typed, _asyncSelection, requireConstructed: true, silent: true);
    }

    void IParentCompositeVM.DeselectChild(IComponentVM vm)
    {
        if (vm is not VM typed) return;
        lock (_membershipGate)
        {
            if (CallerOwnsUncommittedTransactionLocked() || !ReferenceEquals(_current, typed)) return;
        }
        SetCurrent(null, _asyncSelection, silent: true);
    }

    // The dispose clear (spec/06 §4.3 rule 9, ADR-0189): a child that
    // published Disposed from its own disposal is cleared as Current, only
    // while it is still current. The composite's own dispose cascade skips it.
    void IParentCompositeVM.ChildDisposed(IComponentVM vm)
    {
        var identity = vm.GetOwnershipIdentity();
        VM? current;
        lock (_membershipGate)
        {
            if (DisposalPendingLocked()) return;
            current = _current;
        }
        if (current is null || !ReferenceEquals(current.GetOwnershipIdentity(), identity)) return;
        ApplyCurrentChange(null, CurrentChange.DisposeClear, onlyReplacing: current);
    }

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
        bool wasCurrent;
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
            wasCurrent = ReferenceEquals(_current, child);
            _children.RemoveAt(index);
            _membership.IndexRemove(child);
            // The detach is staged until the transfer commits or rolls back
            // (spec/06 §4.3 rule 4).
            _transactionStaged = true;
        }
        return new ParentTransferToken(
            commit: () =>
            {
                ExceptionDispatchInfo? firstError = null;
                lock (_membershipGate)
                {
                    _transactionStaged = false;
                    OnMemberLeftLocked(child);
                }
                if (wasCurrent)
                {
                    FirstFailure.Capture(ref firstError, () =>
                        ApplyCurrentChange(null, CurrentChange.Clear, onlyReplacing: child));
                }
                FirstFailure.Capture(ref firstError, () =>
                    RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Remove, child, index)));
                // Read after the first two steps ran.
                var propagateDisposeFailure = firstError is null;
                FirstFailure.Capture(ref firstError, () =>
                    EndMembershipTransaction(propagateDisposeFailure));
                firstError?.Throw();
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

    // ── ICompositeVM: selection ───────────────────────────────────────────────

    /// <inheritdoc/>
    public void SelectComponent(VM vm) => ReactiveGraph.LibraryOperation("SelectComponent()", LibraryOperationKind.Call,
        (Self: this, Vm: vm), static s =>
    {
        // A call that only the Destructing rule refuses changes nothing and
        // raises nothing; the commit drops it (spec/06 §3.1, ADR-0188).
        if (!s.Self.CanSelectComponentIgnoringDestructing(s.Vm)) throw CannotSelect(s.Vm);
        // The commit checks Constructed again under its locks, so a destruct
        // on another thread after this check cannot pass it (#1220).
        s.Self.SetCurrent(s.Vm, s.Self._asyncSelection, requireConstructed: true);
    });

    // A null vm reaches here from code that suppresses the nullable warning
    // (#1467): it is never a child, so it gets the documented error.
    private static InvalidOperationException CannotSelect(VM vm)
        => new($"Cannot select '{vm?.Name ?? "null"}': can_select_component returned false.");

    /// <inheritdoc/>
    public void DeselectComponent(VM vm) => ReactiveGraph.LibraryOperation("DeselectComponent()", LibraryOperationKind.Call,
        (Self: this, Vm: vm), static s =>
    {
        lock (s.Self._membershipGate)
        {
            // Every selection call fails inside the caller's own uncommitted
            // transaction (spec/06 §4.3 rule 4).
            if (s.Self.CallerOwnsUncommittedTransactionLocked()) throw TransactionInProgress();
            if (!ReferenceEquals(s.Self._current, s.Vm))
                throw new InvalidOperationException(
                    $"Cannot deselect '{s.Vm?.Name ?? "null"}': it is not the current selection.");
        }
        s.Self.Current = null;
    });

    /// <summary>
    /// Returns whether <see cref="SelectComponent"/> would succeed now:
    /// <paramref name="vm"/> is an admitted member and Constructed, no disposal
    /// of this composite is pending, this composite is not Destructing, and
    /// the caller is not inside its own uncommitted membership transaction
    /// (spec/06 §3.1, ADR-0173, ADR-0188).
    /// </summary>
    public bool CanSelectComponent(VM vm)
    {
        // A query over the membership is transparent (R5.3): it reads the membership node.
        if (ReactiveGraph.NativeTracking) TrackNative(nameof(Count));
        if (!CanSelectComponentIgnoringDestructing(vm)) return false;
        lock (_membershipGate) return !DestructingLocked();
    }

    /// <summary>The <see cref="CanSelectComponent"/> checks except the Destructing rule.</summary>
    private bool CanSelectComponentIgnoringDestructing(VM vm)
    {
        // A null vm is never a child (spec/06 §3.1, #1467).
        if (vm is null || vm.Status != ConstructionStatus.Constructed) return false;
        lock (_membershipGate)
            return !CallerOwnsUncommittedTransactionLocked() &&
                !DisposalPendingLocked() &&
                IsCommittedMemberLocked(vm);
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

    // The attach body of Add and Insert is shared with GroupVM (MembershipTransaction).
    // The composite's admission steps are its callbacks.
    private void Attach(VM item, Func<int> placeLocked) => _membership.Attach(
        item,
        placeLocked,
        stageLocked: StageAdmissionLocked,
        unstageLocked: () => _pendingAdmission = null,
        admitAfterCommit: AdmitAfterTransferCommit,
        failureMessage: "Container attachment failed and rollback could not restore lifecycle state.");

    /// <inheritdoc/>
    public bool Remove(VM item)
    {
        if (!ReactiveGraph.NativeTracking) return RemoveChild(item);
        return ReactiveGraph.RunOperation("Remove()", _batch.MutationKind, (Self: this, Item: item),
            static s => s.Self.RemoveChild(s.Item));
    }

    private bool RemoveChild(VM item)
    {
        BeginMembershipTransaction();
        bool found;
        try
        {
            int idx;
            VM removed = default!;
            var wasCurrent = false;
            var previousFlagChanged = false;
            lock (CompositeCurrentChangeCoordinator.Gate)
            {
                lock (_membershipGate)
                {
                    idx = _children.FindIndex(candidate => ReferenceEquals(candidate, item));
                    found = idx >= 0 && !LostKeyLocked(item);
                    if (found) (removed, wasCurrent) = RemoveAtLocked(idx);
                }
                if (wasCurrent) previousFlagChanged = removed.CommitIsCurrent(false);
            }
            // A non-child ends the transaction below, after the lane is
            // released: ending it can run a deferred disposal, whose cascade
            // must not hold the shared lane (spec/06 §4.2, #1147).
            if (found)
                PublishEvery(
                    () =>
                    {
                        if (wasCurrent)
                            FinishCurrentChange(removed, null, previousFlagChanged, false);
                    },
                    () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Remove, removed, idx)));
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
        // Holds the transaction through publication (spec/06 §4.2, ADR-0264).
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

    /// <summary>
    /// Publishes a committed membership change. Every step runs even when an
    /// earlier one throws (for example a throwing <c>OnCurrentChanged</c>), so
    /// the collection event is never lost; the first failure is rethrown.
    /// </summary>
    private static void PublishEvery(params Action[] steps)
    {
        ExceptionDispatchInfo? firstError = null;
        foreach (var step in steps)
            FirstFailure.Capture(ref firstError, step);
        firstError?.Throw();
    }

    /// <inheritdoc/>
    public void RemoveAt(int index)
        => Mutate("RemoveAt()", (Self: this, Index: index), static s => s.Self.RemoveChildAt(s.Index));

    private void RemoveChildAt(int index)
    {
        BeginMembershipTransaction();
        try
        {
            VM item;
            bool wasCurrent;
            var previousFlagChanged = false;
            lock (CompositeCurrentChangeCoordinator.Gate)
            {
                lock (_membershipGate)
                    (item, wasCurrent) = RemoveAtLocked(index);
                if (wasCurrent) previousFlagChanged = item.CommitIsCurrent(false);
            }
            PublishEvery(
                () =>
                {
                    if (wasCurrent)
                        FinishCurrentChange(item, null, previousFlagChanged, false);
                },
                () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Remove, item, index)));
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
        BeginMembershipTransaction();
        try
        {
            VM? previous;
            var previousFlagChanged = false;
            var removedAny = false;
            lock (CompositeCurrentChangeCoordinator.Gate)
            {
                lock (_membershipGate)
                {
                    previous = _current;
                    _current = null;
                    removedAny = _children.Count > 0;
                    foreach (var child in _children)
                    {
                        if (ReferenceEquals(child.GetParent(), this))
                            child.SetParent(null);
                        OnMemberLeftLocked(child);
                    }
                    _children.Clear();
                    _membership.IndexClear();
                }
                if (previous is not null)
                    previousFlagChanged = previous.CommitIsCurrent(false);
            }
            if (removedAny)
                PublishEvery(
                    () =>
                    {
                        if (previous is not null)
                            FinishCurrentChange(previous, null, previousFlagChanged, false);
                    },
                    () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Reset)));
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
    /// <see cref="CollectionChangedMessage{T}"/> sent by this composite through the
    /// hub's ordinary <c>Send</c> (spec/01 §1.4, ADR-0142). Callers run outside
    /// the membership gate and the shared coordination lane, so hub subscribers
    /// hold neither. A composite whose disposal is requested or deferred
    /// publishes nothing (spec/01 §1.4, ADR-0190).
    /// </summary>
    private void DeliverCollectionChanged(NotifyCollectionChangedEventArgs args)
        => ContainerMembership.DeliverCollectionChanged<CompositeVMBase<VM>, VM>(
            this, CollectionChanged, args,
            static composite => composite.CanPublishCollectionChange());

    /// <summary>
    /// Read after the local handlers return, so a handler that requests or
    /// defers this composite's disposal suppresses the hub message (#1351).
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

    // ── Lifecycle overrides ───────────────────────────────────────────────────

    /// <summary>
    /// Overrides Construct to populate + construct every child sequentially
    /// (see spec/06 §5 and ADR-0020). Called by the base Construct() between
    /// Constructing → Constructed transitions.
    /// </summary>
    protected override void OnConstruct()
    {
        base.OnConstruct(); // invoke user's onConstruct callback if any
        // Population and the walk are post-hook container actions: a foreign
        // dispose that superseded this hook stops them, and Construct()
        // returns without an error (spec/02 §2.4, ADR-0218 rule 5).
        if (DisposalStarted()) return;
        // Populate children from factory (lazy: only on first construct).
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
            after: () =>
            {
                // The selector runs only after every child settles Constructed.
                if (_currentSelector is null) return;
                var initial = _currentSelector(this);
                if (initial is not null) ApplySelectorResult(initial);
            },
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

    /// <summary>Constructs all current children sequentially.</summary>
    protected void ConstructChildren()
    {
        CompleteLifecycleHookAfter(TransitionChildrenAsync(
            Snapshot().ToArray(),
            construct: true));
    }

    /// <summary>
    /// Called once per Construct() to populate the children collection from
    /// the configured factory.  Default: no-op (children were added manually).
    /// Sealed subclasses override to evaluate their factory and Add children.
    /// </summary>
    protected virtual void PopulateChildren() { }

    /// <summary>
    /// Attaches one factory population as an all-or-nothing transaction. A
    /// subclass may call it from <see cref="PopulateChildren"/> or at any other
    /// time. Until the population commits, its candidates are not members for
    /// selection: the <c>Current</c> setter raises the non-member error and the
    /// construct walk's assignment ignores them (spec/06 §4.3, ADR-0173).
    /// </summary>
    protected void AttachPopulation(IEnumerable<VM> children, Action? onCommitted = null) =>
        AttachPopulation(children, onCommitted, disposeRefused: false);

    // With disposeRefused, a refusal before the first candidate's construct starts
    // disposes the candidates nobody owns. A failure after a construct starts rolls
    // back and disposes nothing, so the population stays retryable (spec/06 §6,
    // ADR-0224, COMP-040).
    // R15.2: a population is one write.
    internal void AttachPopulation(IEnumerable<VM> children, Action? onCommitted, bool disposeRefused)
        => ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Mutation,
            (Self: this, Children: children, OnCommitted: onCommitted, DisposeRefused: disposeRefused),
            static s => s.Self.AttachPopulationNow(s.Children, s.OnCommitted, s.DisposeRefused));

    private void AttachPopulationNow(IEnumerable<VM> children, Action? onCommitted, bool disposeRefused)
    {
        var candidates = children.ToArray();
        try
        {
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
        }
        catch
        {
            if (disposeRefused) UnownedCandidates.Dispose(this, candidates);
            throw;
        }
        // The population body is shared with GroupVM (MembershipTransaction).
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
            stageLocked: () =>
            {
                _stagedPopulation = candidates;
                _transactionStaged = true;
            },
            // Every candidate is detached: none is left to select (spec/06 §4.3 rule 2).
            unstageLocked: () => _stagedPopulation = null,
            admitAfterCommit: AdmitAfterTransferCommit,
            onCommitted: onCommitted,
            indexOf: IndexOfIdentity,
            afterFailure: hooksStarted =>
            {
                if (disposeRefused && !hooksStarted) UnownedCandidates.Dispose(this, candidates);
            },
            failureMessage: "Container population failed and rollback could not restore lifecycle state.");
    }

    /// <summary>
    /// Overrides Destruct: sets Current = null first, then waits for every child,
    /// walking the children in the configured destruct order (ADR-0161). The
    /// clear opens no membership transaction and is never refused, so it also
    /// runs while another thread holds a transaction, inside this composite's
    /// own transaction and while disposal is deferred (spec/06 §5, ADR-0173).
    /// </summary>
    protected override void OnDestruct()
    {
        ApplyCurrentChange(null, CurrentChange.Clear);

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
            if (_currentPublicationThreads.Contains(Environment.CurrentManagedThreadId))
            {
                _membership.DeferDisposeLocked();
                return;
            }
            if (!_membership.WaitForForeignTransactionLocked()) return;
            if (_membership.ActiveLocked || _activeCurrentPublications > 0)
            {
                _membership.DeferDisposeLocked();
                return;
            }
            _membership.RequestDisposeLocked();
            // Depth-first, in the configured destruct order (ADR-0161).
            snapshot = _children.ToArray().InDestructOrder(_destructOrder);
        }
        // The cascade runs at the base's admitted-hook boundary (LIFE-015): a
        // foreign disposal cleans no child while this container's hook runs.
        // No lock is held here, so the hook can finish while this call waits.
        DisposeWithChildren(snapshot);
    }

    // ── IComponentVM.Type ─────────────────────────────────────────────────────

    /// <inheritdoc/>
    public override ViewModelType Type => ViewModelType.Composite;

    private void BeginMembershipTransaction() => _membership.BeginMembershipTransaction();

    /// <summary>The children that the activation of this container cascades to, in container order (R4.1 step 2).</summary>
    private protected override IEnumerable<IComponentVM> ReactiveChildren() => Snapshot();

    /// <summary>The native nodes of this class (R15.1).</summary>
    private protected override string? NativeNodeOf(string name)
        => name is nameof(Current) or nameof(Count) ? name : base.NativeNodeOf(name);

    private void EndMembershipTransaction(bool propagateDisposeFailure = true) =>
        _membership.EndMembershipTransaction(propagateDisposeFailure);

    private void EndCurrentPublication(bool propagateDisposeFailure)
    {
        bool dispose;
        lock (_membershipGate)
        {
            _activeCurrentPublications--;
            _currentPublicationThreads.Remove(Environment.CurrentManagedThreadId);
            // The deferral stays set until Dispose admits it (#1064).
            dispose = _activeCurrentPublications == 0 &&
                !_membership.ActiveLocked && _membership.DisposeDeferredLocked;
            Monitor.PulseAll(_membershipGate);
        }
        if (dispose)
        {
            try { Dispose(); }
            catch when (!propagateDisposeFailure) { }
        }
    }

    // ── Private helpers ───────────────────────────────────────────────────────

    /// <summary>The kinds of <see cref="ApplyCurrentChange"/> (spec/06 §4.3).</summary>
    private enum CurrentChange
    {
        /// <summary>A selection call: a refusal raises.</summary>
        Call,

        /// <summary>
        /// An asynchronous delivery, the construct walk's assignment or a
        /// child Select() or Deselect(): the same checks as a call, but a
        /// refusal is a silent no-op (ADR-0188).
        /// </summary>
        Delivery,

        /// <summary>
        /// The destruct clear (§5) or a detach clear (rule 6): never refused.
        /// </summary>
        Clear,

        /// <summary>
        /// The clear that a child's own dispose commits (rule 9): like
        /// <see cref="Clear"/>, but skipped while disposal of this composite is
        /// requested or deferred, or after it is Disposed.
        /// </summary>
        DisposeClear,
    }

    private static InvalidOperationException TransactionInProgress()
        => new("A container membership transaction is already in progress.");

    /// <summary>Marks <paramref name="item"/> attached but not admitted (rules 2 and 4).</summary>
    private void StageAdmissionLocked(VM item)
    {
        _pendingAdmission = item;
        _transactionStaged = true;
    }

    /// <summary>
    /// The admission: the staged child or population becomes a member for
    /// selection, before CollectionChanged publishes, and the owner thread may
    /// select again (spec/06 §4.3 rules 2 and 4).
    /// </summary>
    private void AdmitLocked()
    {
        var admitted = _pendingAdmission;
        var population = _stagedPopulation;
        _pendingAdmission = null;
        _stagedPopulation = null;
        _transactionStaged = false;
        if (admitted is not null) OnMemberAdmittedLocked(admitted);
        if (population is not null)
            foreach (var child in population) OnMemberAdmittedLocked(child);
    }

    // ── Member hooks of KeyedCompositeVM ──────────────────────────────────────
    //
    // Each one runs under the membership gate, in the section that commits the
    // change and before anything publishes it. It must not call back.

    /// <summary>The gate that guards the members and <c>Current</c>, and that the member hooks run under.</summary>
    private protected object MembershipGate => _membershipGate;

    /// <summary>An add, insert, replacement or population admitted <paramref name="child"/>.</summary>
    private protected virtual void OnMemberAdmittedLocked(VM child) { }

    /// <summary><paramref name="child"/> left for good. The rollback of a failed change is no leave.</summary>
    private protected virtual void OnMemberLeftLocked(VM child) { }

    /// <summary>
    /// A selection or a clear made <paramref name="value"/> current. The leave of a child reports itself.
    /// </summary>
    private protected virtual void OnCurrentCommittedLocked(VM? value) { }

    /// <summary>
    /// Whether the running call of a <see cref="KeyedCompositeVM{TKey, VM}"/> must not select or remove
    /// <paramref name="child"/>, because the child lost its key after the call found it. The section that
    /// commits the change asks first.
    /// </summary>
    private protected virtual bool LostKeyLocked(VM child) => false;

    /// <summary>
    /// Admits the staged child or population after the old parents' detach
    /// commits and before CollectionChanged (spec/06 §4.3 rule 2). An earlier
    /// admission would let another thread select a moved child here while the
    /// old parent's detach clear can still reset its IsCurrent flag (COMP-006).
    /// </summary>
    private void AdmitAfterTransferCommit()
    {
        lock (_membershipGate) AdmitLocked();
    }

    private bool DisposalPendingLocked()
        => _membership.DisposalPendingLocked;

    /// <summary>Whether this composite's disposal started or ended.</summary>
    private bool DisposalStarted() => _membership.DisposeRequested || IsDisposed();

    /// <summary>
    /// Contained, not Disposed, and not staged by an add or population
    /// (rule 2, ADR-0189).
    /// </summary>
    private bool IsCommittedMemberLocked(VM value)
        => value.Status != ConstructionStatus.Disposed &&
            !ReferenceEquals(value, _pendingAdmission) &&
            (_stagedPopulation is not { } staged || !Array.Exists(staged, child => ReferenceEquals(child, value))) &&
            _membership.IsIndexedMemberLocked(value);

    /// <summary>The caller owns this composite's uncommitted transaction (rule 4).</summary>
    private bool CallerOwnsUncommittedTransactionLocked()
        => _transactionStaged && _membership.ActiveLocked &&
            _membership.OwnerThreadIdLocked == Environment.CurrentManagedThreadId;

    /// <summary>
    /// The refusal of a selection of <paramref name="value"/>, or null
    /// (spec/06 §4.3 rules 2-4). <paramref name="disposed"/> keeps the
    /// post-dispose behavior: a null clear that would change a disposed
    /// composite raises, as it always has (chapter 01 §4). After Disposed,
    /// re-assigning the child that is already current changes nothing and
    /// stays the no-op it always was; while disposal is only requested or
    /// deferred, it is refused like any non-null selection (rule 3).
    /// </summary>
    /// <remarks>
    /// <paramref name="requireConstructed"/> (<see cref="SelectComponent"/>)
    /// also refuses a child that is not Constructed now, with the predicate
    /// error (spec/06 §3.1). The check runs at the commit, so a destruct after
    /// the entry check cannot pass it (#1220).
    /// </remarks>
    private Exception? SelectionRefusalLocked(VM? value, bool disposed, bool requireConstructed = false)
    {
        if (CallerOwnsUncommittedTransactionLocked()) return TransactionInProgress();
        if (value is null)
            return disposed && _current is not null ? SelectionWhileDisposing() : null;
        if (DisposalPendingLocked())
            return disposed && ReferenceEquals(value, _current) ? null : SelectionWhileDisposing();
        if (!IsCommittedMemberLocked(value))
            return new InvalidOperationException(
                $"Cannot set Current to '{value.Name}': it is not a member of this composite.");
        if (requireConstructed && value.Status != ConstructionStatus.Constructed) return CannotSelect(value);
        return null;
    }

    /// <summary>
    /// This composite is Destructing (spec/06 §4.3 rule 8, ADR-0188). The
    /// status is Destructing before the destruct clear takes the membership
    /// gate, so a commit that reads it under the gate cannot follow the clear.
    /// </summary>
    private bool DestructingLocked() => Status == ConstructionStatus.Destructing;

    private ObjectDisposedException SelectionWhileDisposing()
        => new(GetType().Name, "Cannot select a child while the container is disposing.");

    /// <param name="value">The new Current.</param>
    /// <param name="async">Schedules the commit on the foreground dispatcher.</param>
    /// <param name="requireConstructed">Refuses a child that is not Constructed (spec/06 §3.1).</param>
    /// <param name="silent">
    /// A child Select() or Deselect(): a refusal changes nothing and raises
    /// nothing (ADR-0188).
    /// </param>
    private void SetCurrent(VM? value, bool async, bool requireConstructed = false, bool silent = false)
    {
        if (!async)
        {
            ApplyCurrentChange(
                value, silent ? CurrentChange.Delivery : CurrentChange.Call,
                requireConstructed: requireConstructed);
            return;
        }
        // The call validates now and raises as the synchronous setter does;
        // the delivery validates again (spec/06 §4.3 rule 7). A selection that
        // only the Destructing rule refuses schedules nothing (rule 8).
        var disposed = IsDisposed();
        lock (_membershipGate)
        {
            if (SelectionRefusalLocked(value, disposed, requireConstructed) is { } refusal)
            {
                if (silent) return;
                throw refusal;
            }
            if (value is not null && DestructingLocked()) return;
        }
        _dispatcher.Foreground.Schedule(value, (sched, v) =>
        {
            ApplyCurrentChange(v, CurrentChange.Delivery, requireConstructed: requireConstructed);
            return System.Reactive.Disposables.Disposable.Empty;
        });
    }

    /// <summary>
    /// Changes <c>Current</c> without a membership transaction (spec/06 §4.3,
    /// ADR-0173). Validation and the commit of <c>Current</c> and both
    /// <c>IsCurrent</c> flags run under the coordination lane and the
    /// membership gate; another thread's transaction neither fails nor delays
    /// it. The publication runs after both are released, under the
    /// current-publication lease, so a disposal from the callbacks is deferred
    /// until they return. With <paramref name="onlyReplacing"/>, the change
    /// applies only while that child is still current: a transaction clears
    /// the child it detached, never a selection made after the detach (#1064).
    /// </summary>
    private void ApplyCurrentChange(
        VM? value, CurrentChange kind, VM? onlyReplacing = null, bool requireConstructed = false)
    {
        var clear = kind is CurrentChange.Clear or CurrentChange.DisposeClear;
        if (clear)
        {
            // A clear with nothing to clear skips the global lane.
            lock (_membershipGate)
                if (_current is null) return;
        }
        var disposed = !clear && IsDisposed();
        VM? previous;
        bool previousFlagChanged;
        bool valueFlagChanged;
        lock (CompositeCurrentChangeCoordinator.Gate)
        {
            lock (_membershipGate)
            {
                if (!clear && value is not null && LostKeyLocked(value)) return;
                if (!clear &&
                    SelectionRefusalLocked(value, disposed, requireConstructed) is { } refusal)
                {
                    if (kind == CurrentChange.Call) throw refusal;
                    return;
                }
                // Rule 8: while Destructing, a non-null selection that rules
                // 2-4 admit changes nothing and raises nothing (ADR-0188).
                if (!clear && value is not null && DestructingLocked()) return;
                // Rule 9: the dispose clear is skipped while disposal of this
                // composite is requested or deferred, or after Disposed.
                if (kind == CurrentChange.DisposeClear && DisposalPendingLocked()) return;
                previous = _current;
                if (ReferenceEquals(previous, value) ||
                    (onlyReplacing is not null && !ReferenceEquals(previous, onlyReplacing)))
                    return;
                _current = value;
                OnCurrentCommittedLocked(value);
                previousFlagChanged = previous?.CommitIsCurrent(false) ?? false;
                valueFlagChanged = value?.CommitIsCurrent(true) ?? false;
                _activeCurrentPublications++;
                _currentPublicationThreads.Add(Environment.CurrentManagedThreadId);
            }
        }
        try
        {
            FinishCurrentChange(previous, value, previousFlagChanged, valueFlagChanged);
        }
        catch
        {
            EndCurrentPublication(propagateDisposeFailure: false);
            throw;
        }
        EndCurrentPublication(propagateDisposeFailure: true);
    }

    /// <summary>
    /// Assigns the <c>Current(selector)</c> result of a construct walk: the
    /// non-raising validated assignment of spec/06 §3.2 (ADR-0165, ADR-0173).
    /// It is a silent no-op while this composite is disposing, when
    /// <paramref name="value"/> is not a committed member (not contained, or
    /// staged by an add or population whose rollback could still remove it),
    /// and on a thread that owns this composite's uncommitted transaction.
    /// </summary>
    private void ApplySelectorResult(VM value) => ApplyCurrentChange(value, CurrentChange.Delivery);

    /// <summary>
    /// Test-only seam: runs at the entry of <see cref="DetachClearingCurrent"/>,
    /// before the coordination lane (#1406). Production code never sets it.
    /// </summary>
    internal Action<VM>? DetachProbeForTesting { get; set; }

    /// <summary>
    /// Frees <paramref name="detached"/> and clears it as Current in one locked
    /// section (#1219). Under the coordination lane and the membership gate,
    /// the child loses this composite as its parent and, while it is still
    /// current, the same section clears Current and its flag (spec/06 §4.3
    /// rule 6). No other composite can adopt and select the child in between,
    /// so the clear never resets the flag of a selection elsewhere (COMP-006).
    /// The publication runs after both locks are released, under the
    /// current-publication lease, as in <see cref="ApplyCurrentChange"/>.
    /// </summary>
    private void DetachClearingCurrent(VM detached)
    {
        DetachProbeForTesting?.Invoke(detached);
        bool previousFlagChanged;
        lock (CompositeCurrentChangeCoordinator.Gate)
        {
            lock (_membershipGate)
            {
                if (ReferenceEquals(detached.GetParent(), this)) detached.SetParent(null);
                OnMemberLeftLocked(detached);
                if (!ReferenceEquals(_current, detached)) return;
                _current = null;
                previousFlagChanged = detached.CommitIsCurrent(false);
                _activeCurrentPublications++;
                _currentPublicationThreads.Add(Environment.CurrentManagedThreadId);
            }
        }
        try
        {
            FinishCurrentChange(detached, null, previousFlagChanged, false);
        }
        catch
        {
            EndCurrentPublication(propagateDisposeFailure: false);
            throw;
        }
        EndCurrentPublication(propagateDisposeFailure: true);
    }

    private void FinishCurrentChange(
        VM? previous,
        VM? value,
        bool previousFlagChanged,
        bool valueFlagChanged)
    {
        // R15.2: a selection move is one write. Current and both IsCurrent
        // flags, stored under the locks, commit before the first delivery.
        ReactiveGraph.LibraryOperation(null, LibraryOperationKind.Mutation,
            (Self: this, Previous: previous, Value: value, PreviousChanged: previousFlagChanged, ValueChanged: valueFlagChanged),
            static s =>
            {
                if (ReactiveGraph.NativeTracking)
                {
                    s.Self.CommitNative(nameof(Current));
                    if (s.PreviousChanged) CommitIsCurrentNode(s.Previous);
                    if (s.ValueChanged) CommitIsCurrentNode(s.Value);
                }
                s.Self.PublishCurrentChange(s.Previous, s.Value, s.PreviousChanged, s.ValueChanged);
            });
    }

    /// <summary>Commits the <c>IsCurrent</c> node of <paramref name="child"/>, on its ownership identity (R15.2).</summary>
    private static void CommitIsCurrentNode(VM? child)
    {
        if (child?.GetOwnershipIdentity() is ComponentVMBase identity) identity.CommitNative(nameof(IsCurrent));
    }

    private void PublishCurrentChange(
        VM? previous,
        VM? value,
        bool previousFlagChanged,
        bool valueFlagChanged)
    {
        // Update IsCurrent on affected children.
        if (previous is not null && previousFlagChanged)
            previous.PublishIsCurrent();
        if (value is not null && valueFlagChanged)
            value.PublishIsCurrent();

        // Emit PropertyChangedMessage for "Current" on the hub; the change
        // committed its native node (R15.2).
        NotifyCommitted(nameof(Current));

        // Invoke the optional builder-registered OnCurrentChanged callback
        // AFTER state update + hub publish + PropertyChanged so all observers
        // see the new value consistently (spec/06 §3.2, ADR-0042 §5.2).
        _onCurrentChanged?.Invoke(value);
    }

    private int IndexOfIdentity(VM item)
    {
        lock (_membershipGate)
            return _children.FindIndex(candidate => ReferenceEquals(candidate, item));
    }

    private (VM Item, bool WasCurrent) RemoveAtLocked(int index)
    {
        var item = _children[index];
        _children.RemoveAt(index);
        _membership.IndexRemove(item);
        if (ReferenceEquals(item.GetParent(), this)) item.SetParent(null);
        OnMemberLeftLocked(item);
        var wasCurrent = ReferenceEquals(_current, item);
        if (wasCurrent) _current = null;
        return (item, wasCurrent);
    }
}
