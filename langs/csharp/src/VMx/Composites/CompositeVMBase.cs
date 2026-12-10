using System.Collections;
using System.Collections.Specialized;
using System.Runtime.ExceptionServices;
using VMx.Collections;
using VMx.Components;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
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
    // Membership index (#2503): one entry per child, keyed by its ownership
    // identity. Written only with _children, under _membershipGate.
    private readonly Dictionary<IComponentVM, VM> _memberIndex =
        new(ComponentVMBase.ChildReferenceComparer.Instance);

    // ── Current selection ─────────────────────────────────────────────────────
    private VM? _current;

    // ── Batch-update state (spec/06-composite-vm.md §4.1) ──
    private readonly ContainerBatch _batch;

    // Collects the children population started constructing (see OnConstruct).
    private HashSet<IComponentVM>? _populationJoined;
    private int _disposeRequested;
    private bool _disposeDeferred;
    // A batch close's Reset that found the transaction open (ADR-0266).
    private bool _batchResetPending;
    private int _activeCurrentPublications;
    // The threads that publish a current change under the lease above. A
    // Dispose from one of them defers to the lease: waiting there for another
    // thread's transaction could deadlock the selection (spec/06 §3.2, #1064).
    private readonly List<int> _currentPublicationThreads = new();
    private bool _membershipTransactionActive;
    private int _membershipTransactionOwnerThreadId;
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
    // Start records of the children an auto-construct add attaches while
    // Constructing; the construct walk waits on them (spec/06 §5.1).
    private readonly LateChildStarts _lateStarts = new();

    /// <summary>Test-only access to the late-child start claims.</summary>
    internal LateChildStarts LateStartsForTesting => _lateStarts;

    /// <summary>Whether a thread holds this container's membership transaction.</summary>
    internal bool MembershipTransactionActiveForTesting
    {
        get { lock (_membershipGate) return _membershipTransactionActive; }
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

    // ── ICompositeVM: Current ─────────────────────────────────────────────────

    /// <inheritdoc/>
    public VM? Current
    {
        get { lock (_membershipGate) return _current; }
        set => SetCurrent(value, async: _asyncSelection);
    }

    bool IParentCompositeVM.SupportsChildSelection => true;
    IComponentVM IParentCompositeVM.Owner => this;
    IParentCompositeVM? IParentCompositeVM.OwnerParent => Parent;

    // ── IList<VM> ─────────────────────────────────────────────────────────────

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
        var admissionComplete = false;
        var propagateDisposeFailure = true;
        var originalStatus = value.Status;
        try
        {
            transfer = ComponentOwnership.BeginTransfer(value, this);
            lock (_membershipGate)
            {
                EnsureTransactionCanContinueLocked();
                // old keeps this composite as its parent until the commit,
                // which frees it and clears Current in one locked section.
                // No other container can adopt it while it is still
                // current here (COMP-006), and a rollback can always put
                // it back (#1219).
                old = _children[index];
                IndexAdd(value);
                IndexRemove(old);
                _children[index] = value;
                value.SetParent(this);
                StageAdmissionLocked(value);
                record = AttachLateStartLocked(value);
            }
            AutoConstructAttached(value, record);
            lock (_membershipGate) EnsureTransactionCanContinueLocked();
            admissionComplete = true;
            ComponentOwnership.CommitThenPublish(transfer, () =>
            {
                // Admitted after the old parent's detach commit (COMP-006).
                AdmitAfterTransferCommit();
                PublishEvery(
                    // Frees old, and clears Current only while it is still
                    // the replaced child, in one locked section.
                    () => DetachClearingCurrent(old),
                    () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Remove, old, index)),
                    () => RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                        NotifyCollectionChangedAction.Add, value, index)));
            });
        }
        catch (Exception originalError) when (!admissionComplete)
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
                    value.SetParent(null);
                }
                _pendingAdmission = null;
                _lateStarts.Remove(value, record);
            }
            ContainerMembership.Compensate(value, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Container replacement failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        catch
        {
            propagateDisposeFailure = false;
            throw;
        }
        finally { EndMembershipTransaction(propagateDisposeFailure); }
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
        _batch = new ContainerBatch(DeliverCollectionChanged, DeliverBatchReset);
        _asyncSelection = asyncSelection;
        _autoConstructOnAdd = autoConstructOnAdd;
        _destructOrder = destructOrder;
        _currentSelector = currentSelector;
        _onCurrentChanged = onCurrentChanged;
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
        get { lock (_membershipGate) return _current; }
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
            return HasIdentityLocked(identity);
    }

    ParentTransferToken IParentCompositeVM.DetachForTransfer(IComponentVM vm)
    {
        int index;
        VM child;
        bool wasCurrent;
        lock (_membershipGate)
        {
            BeginMembershipTransactionLocked();
            index = _children.FindIndex(candidate => ReferenceEquals(candidate, vm));
            if (index < 0 || vm is not VM typed)
            {
                _membershipTransactionActive = false;
                _membershipTransactionOwnerThreadId = 0;
                WaitForGraph.Shared.Release(_membershipGate);
                Monitor.PulseAll(_membershipGate);
                // No link was written, so this close queues nothing (ADR-0242).
                SelectionInputScope.Leave();
                throw new InvalidOperationException("The recorded parent does not contain the child identity.");
            }
            child = typed;
            wasCurrent = ReferenceEquals(_current, child);
            _children.RemoveAt(index);
            IndexRemove(child);
            // The detach is staged until the transfer commits or rolls back
            // (spec/06 §4.3 rule 4).
            _transactionStaged = true;
        }
        return new ParentTransferToken(
            commit: () =>
            {
                ExceptionDispatchInfo? firstError = null;
                lock (_membershipGate) _transactionStaged = false;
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

    // ── ICompositeVM: selection ───────────────────────────────────────────────

    /// <inheritdoc/>
    public void SelectComponent(VM vm)
    {
        // A call that only the Destructing rule refuses changes nothing and
        // raises nothing; the commit drops it (spec/06 §3.1, ADR-0188).
        if (!CanSelectComponentIgnoringDestructing(vm)) throw CannotSelect(vm);
        // The commit checks Constructed again under its locks, so a destruct
        // on another thread after this check cannot pass it (#1220).
        SetCurrent(vm, _asyncSelection, requireConstructed: true);
    }

    // A null vm reaches here from code that suppresses the nullable warning
    // (#1467): it is never a child, so it gets the documented error.
    private static InvalidOperationException CannotSelect(VM vm)
        => new($"Cannot select '{vm?.Name ?? "null"}': can_select_component returned false.");

    /// <inheritdoc/>
    public void DeselectComponent(VM vm)
    {
        lock (_membershipGate)
        {
            // Every selection call fails inside the caller's own uncommitted
            // transaction (spec/06 §4.3 rule 4).
            if (CallerOwnsUncommittedTransactionLocked()) throw TransactionInProgress();
            if (!ReferenceEquals(_current, vm))
                throw new InvalidOperationException(
                    $"Cannot deselect '{vm?.Name ?? "null"}': it is not the current selection.");
        }
        Current = null;
    }

    /// <summary>
    /// Returns whether <see cref="SelectComponent"/> would succeed now:
    /// <paramref name="vm"/> is an admitted member and Constructed, no disposal
    /// of this composite is pending, this composite is not Destructing, and
    /// the caller is not inside its own uncommitted membership transaction
    /// (spec/06 §3.1, ADR-0173, ADR-0188).
    /// </summary>
    public bool CanSelectComponent(VM vm)
    {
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
                StageAdmissionLocked(item);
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
                _pendingAdmission = null;
                _lateStarts.Remove(item, record);
            }
            ContainerMembership.Compensate(item, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            EndMembershipTransaction(propagateDisposeFailure: false);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Container attachment failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfer, () =>
            {
                // Admitted after the old parent's detach commit (COMP-006).
                AdmitAfterTransferCommit();
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
                    NotifyCollectionChangedAction.Add, item, idx));
            });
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
                    found = idx >= 0;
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
                StageAdmissionLocked(item);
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
                _pendingAdmission = null;
                _lateStarts.Remove(item, record);
            }
            ContainerMembership.Compensate(item, originalStatus, rollbackFailures);
            try { transfer?.Rollback(); }
            catch (Exception error) { rollbackFailures.Add(error); }
            EndMembershipTransaction(propagateDisposeFailure: false);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Container attachment failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfer, () =>
            {
                // Admitted after the old parent's detach commit (COMP-006).
                AdmitAfterTransferCommit();
                RaiseCollectionChanged(new NotifyCollectionChangedEventArgs(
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

    /// <inheritdoc/>
    public void Move(int fromIndex, int toIndex)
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
    public void Clear()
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
                        if (ReferenceEquals(child.GetParent(), this))
                            child.SetParent(null);
                    _children.Clear();
                    IndexClear();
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
        lock (_membershipGate) return CanPublishCollectionChangeLocked();
    }

    private bool CanPublishCollectionChangeLocked() => !DisposalPendingLocked() && !IsDisposed();

    /// <summary>
    /// Delivers the outermost batch close's <c>Reset</c> while the membership
    /// transaction is held through its publication (spec/06 §4.1, ADR-0266). With a
    /// transaction already open, the <c>Reset</c> waits: that transaction delivers
    /// it before it ends. A composite whose disposal is requested or deferred
    /// delivers nothing.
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
        lock (_membershipGate) return IsIndexedMemberLocked(child);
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
    internal void AttachPopulation(IEnumerable<VM> children, Action? onCommitted, bool disposeRefused)
    {
        var candidates = children.ToArray();
        try
        {
            foreach (var candidate in candidates) ThrowHelper.ThrowIfNull(candidate, nameof(children));
            if (candidates.Where((candidate, index) =>
                    candidates.Take(index).Any(previous => ReferenceEquals(
                        previous.GetOwnershipIdentity(), candidate.GetOwnershipIdentity()))).Any())
                throw new InvalidOperationException(
                    "Factory population contains a duplicate child identity " +
                    "(duplicate canonical child identity).");
            BeginMembershipTransaction();
        }
        catch
        {
            if (disposeRefused) UnownedCandidates.Dispose(this, candidates);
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
                _stagedPopulation = candidates;
                _transactionStaged = true;
            }

            // Populate the complete snapshot before invoking hooks, but never
            // execute user lifecycle code while holding the membership gate.
            hooksStarted = true;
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
            // Every candidate is detached: none is left to select (spec/06 §4.3 rule 2).
            lock (_membershipGate) _stagedPopulation = null;
            try
            {
                for (var index = transfers.Count - 1; index >= 0; index--)
                {
                    try { transfers[index]?.Rollback(); }
                    catch (Exception error) { rollbackFailures.Add(error); }
                }
            }
            finally { EndMembershipTransaction(propagateDisposeFailure: false); }
            if (disposeRefused && !hooksStarted) UnownedCandidates.Dispose(this, candidates);
            if (rollbackFailures.Count > 0)
                throw new AggregateException(
                    "Container population failed and rollback could not restore lifecycle state.",
                    new[] { originalError }.Concat(rollbackFailures));
            throw;
        }
        try
        {
            ComponentOwnership.CommitThenPublish(transfers, () =>
            {
                // Admitted after the old parents' detach commits (COMP-006).
                AdmitAfterTransferCommit();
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
        VM[] snapshot;
        lock (_membershipGate)
        {
            if (_disposeRequested != 0) return;
            if (_currentPublicationThreads.Contains(Environment.CurrentManagedThreadId))
            {
                _disposeDeferred = true;
                return;
            }
            if (!WaitForForeignTransactionLocked()) return;
            if (_membershipTransactionActive || _activeCurrentPublications > 0)
            {
                _disposeDeferred = true;
                return;
            }
            _disposeRequested = 1;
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
        EnsureChildAdmission();
        _membershipTransactionActive = true;
        _membershipTransactionOwnerThreadId = Environment.CurrentManagedThreadId;
        // Recorded so a group transfer or a disposal that waits for this
        // transaction can see a wait-for cycle (#717).
        WaitForGraph.Shared.Acquire(_membershipGate, _membershipTransactionOwnerThreadId);
        // The transaction is a selection-input scope (ADR-0242). Its end closes it.
        SelectionInputScope.Enter();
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
            _membershipTransactionActive = false;
            _membershipTransactionOwnerThreadId = 0;
            _transactionStaged = false;
            WaitForGraph.Shared.Release(_membershipGate);
            // The deferral stays set until Dispose admits it, so no transaction
            // or selection starts between this release and Dispose (#1064).
            dispose = _disposeDeferred && _activeCurrentPublications == 0;
            Monitor.PulseAll(_membershipGate);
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

    private void EndCurrentPublication(bool propagateDisposeFailure)
    {
        bool dispose;
        lock (_membershipGate)
        {
            _activeCurrentPublications--;
            _currentPublicationThreads.Remove(Environment.CurrentManagedThreadId);
            // The deferral stays set until Dispose admits it (#1064).
            dispose = _activeCurrentPublications == 0 &&
                !_membershipTransactionActive && _disposeDeferred;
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
        _pendingAdmission = null;
        _stagedPopulation = null;
        _transactionStaged = false;
    }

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
        => Volatile.Read(ref _disposeRequested) != 0 || _disposeDeferred;

    /// <summary>Whether this composite's disposal started or ended.</summary>
    private bool DisposalStarted() => Volatile.Read(ref _disposeRequested) != 0 || IsDisposed();

    /// <summary>
    /// Contained, not Disposed, and not staged by an add or population
    /// (rule 2, ADR-0189).
    /// </summary>
    private bool IsCommittedMemberLocked(VM value)
        => value.Status != ConstructionStatus.Disposed &&
            !ReferenceEquals(value, _pendingAdmission) &&
            (_stagedPopulation is not { } staged || !Array.Exists(staged, child => ReferenceEquals(child, value))) &&
            IsIndexedMemberLocked(value);

    /// <summary>The caller owns this composite's uncommitted transaction (rule 4).</summary>
    private bool CallerOwnsUncommittedTransactionLocked()
        => _transactionStaged && _membershipTransactionActive &&
            _membershipTransactionOwnerThreadId == Environment.CurrentManagedThreadId;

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

        // Update IsCurrent on affected children.
        if (previous is not null && previousFlagChanged)
            previous.PublishIsCurrent();
        if (value is not null && valueFlagChanged)
            value.PublishIsCurrent();

        // Emit PropertyChangedMessage for "Current" on the hub.
        NotifyPropertyChanged(nameof(Current));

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

    private (VM Item, bool WasCurrent) RemoveAtLocked(int index)
    {
        var item = _children[index];
        _children.RemoveAt(index);
        IndexRemove(item);
        if (ReferenceEquals(item.GetParent(), this)) item.SetParent(null);
        var wasCurrent = ReferenceEquals(_current, item);
        if (wasCurrent) _current = null;
        return (item, wasCurrent);
    }
}
