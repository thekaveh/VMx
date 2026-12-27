using VMx.Internal;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Components;

// Members registered with an owner (proposal phase 5, internal): the Member
// helpers and their refusals (R11.1 to R11.4), the removal at disposal (R11.5)
// and the member walks of the construct and destruct sequences (R13.1 step 4,
// R13.2 step 4). OwnMember and Member share _members, the one dispose list, and
// the one owner link (ADR-0403). A view-model that registers no member with
// Member behaves as before.
public abstract partial class ComponentVMBase
{
    // The ownership identities of the entries of _members that Member
    // registered: the members that follow this view-model's lifecycle. Guarded
    // by _gate; null before the first one.
    private HashSet<IComponentVM>? _lifecycleMembers;

    // True once the member walk of the current construct found no unvisited
    // member: from there a new member is constructed at once (R11.4). Guarded by
    // _gate; a Constructing commit resets it.
    private bool _memberWalkOver;

    /// <summary>
    /// The parent of a hierarchical node, or null: a step of the owner-cycle
    /// walk, and a container parent of a member candidate (R11.3).
    /// </summary>
    internal virtual ComponentVMBase? HierarchicalParentNode => null;

    /// <summary>
    /// Registers <paramref name="vm"/> as a member of this view-model, its
    /// owner, and returns it (R11.1). A member follows its owner's construct
    /// (after <see cref="OnConstruct"/>, in registration order), destruct (before
    /// <see cref="OnDestruct"/>, in reverse order), disposal and activation, and
    /// the tree walks visit it (R11.6). It gets no parent link and no selection.
    /// Registering it again returns it unchanged, and a view-model that
    /// <see cref="OwnMember{T}"/> registered keeps its place in the list.
    /// </summary>
    /// <remarks>
    /// The owner's status decides what else the call does (R11.4). A Constructed
    /// owner constructs the member at once, and a failure propagates with the
    /// member still registered. A Constructing owner constructs it in its member
    /// walk, or at once when that walk is over. A Destructing or Destructed owner
    /// constructs it at its next construct. An owner whose disposal started
    /// disposes it at once. A view-model whose own disposal started registers
    /// nothing (R11.5). An activated owner activates it (R4.2 c). The call runs
    /// untracked.
    /// </remarks>
    /// <exception cref="ReactiveWriteException">The call is inside an evaluation frame (R5.7).</exception>
    /// <exception cref="InvalidOperationException">
    /// <paramref name="vm"/> is this view-model, has another owner or a container
    /// parent, or is an owner above this view-model (R11.3). Nothing is registered.
    /// </exception>
    internal TVM Member<TVM>(TVM vm) where TVM : ComponentVMBase
    {
        ReactiveGraph.AssertWritable("Member()");
        ThrowHelper.ThrowIfNull(vm, nameof(vm));
        ReactiveGraph.Untracked((Owner: this, Member: (ComponentVMBase)vm), static s => s.Owner.RegisterMember(s.Member));
        return vm;
    }

    /// <summary>
    /// Creates a member with this view-model's hub and dispatcher, then registers
    /// it (R11.2, ADR-0236 §2.3); see <see cref="Member{TVM}(TVM)"/>. A refused
    /// view-model is not disposed.
    /// </summary>
    internal TVM Member<TVM>(Func<IMessageHub, IDispatcher, TVM> create) where TVM : ComponentVMBase
    {
        ReactiveGraph.AssertWritable("Member()");
        ThrowHelper.ThrowIfNull(create, nameof(create));
        return Member(ReactiveGraph.Untracked((Owner: this, Create: create),
            static s => s.Create(s.Owner._hub, s.Owner._dispatcher)));
    }

    private void RegisterMember(ComponentVMBase member)
    {
        if (ReferenceEquals(member, this))
            throw new InvalidOperationException($"View-model '{Name}' cannot be its own member.");
        bool ownerDisposing;
        lock (_gate)
        {
            if (_lifecycleMembers is not null && _lifecycleMembers.Contains(member)) return;
            ownerDisposing = _membersTaken;
        }
        if (ownerDisposing || HasReactiveFlag(ReactiveDisposalStartedFlag))
        {
            member.Dispose();
            return;
        }
        if (member.HasReactiveFlag(ReactiveDisposalStartedFlag)) return;

        bool constructNow;
        // A container's add holds the same gate from its owner check to its commit (R11.3).
        using (ComponentOwnership.BeginReservationBatch([member]))
        {
            if (ComponentOwnership.IsInProgress(member)) throw RefuseMember(member, "an ownership transaction holds it");
            if (member.GetParent() is not null || member.HierarchicalParentNode is not null)
                throw RefuseMember(member, "it has a container parent");
            if (WouldCloseOwnerCycle(member)) throw RefuseMember(member, "ownership cycle");
            if (!TryAddMember(member, lifecycle: true, out ownerDisposing))
                throw RefuseMember(member, "it already has an owner");
            lock (_gate)
                constructNow = _status == ConstructionStatus.Constructed ||
                    (_status == ConstructionStatus.Constructing && _memberWalkOver);
        }
        // Everything below runs user code, with no lock held.
        if (ownerDisposing)
        {
            member.Dispose();
            return;
        }
        // A member that another thread disposed meanwhile saw no owner to leave.
        if (member.IsDisposed())
        {
            RemoveDisposedMember(member);
            return;
        }
        ActivateAttachedChild(member);
        if (!constructNow) return;
        try
        {
            member.Construct();
        }
        catch (StatusTransitionException) when (((IComponentVMInternals)member).ConstructInFlightOrConstructed())
        {
            // A member that is constructing already is joined, not started again (spec/02 §6.1).
        }
    }

    private InvalidOperationException RefuseMember(ComponentVMBase member, string reason)
        => new($"Cannot register '{member.Name}' as a member of '{Name}': {reason}.");

    /// <summary>
    /// Makes this view-model the owner of <paramref name="member"/> and adds it
    /// to the dispose list, unless it is listed; with <paramref name="lifecycle"/>
    /// it also follows the lifecycle. Returns false when another view-model owns
    /// it. Sets <paramref name="disposeNow"/>, and adds nothing, once a disposal
    /// took the list.
    /// </summary>
    private bool TryAddMember(IComponentVM member, bool lifecycle, out bool disposeNow)
    {
        lock (_gate)
        {
            lock (MemberOwnerGate)
            {
                disposeNow = false;
                var registeredBy = member.GetMemberOwner();
                if (registeredBy is not null && !ReferenceEquals(registeredBy, this)) return false;
                if (_membersTaken)
                {
                    disposeNow = true;
                    return true;
                }
                if (registeredBy is null)
                {
                    _members.Add(member);
                    member.SetMemberOwner(this);
                }
                if (lifecycle)
                    (_lifecycleMembers ??= new(ChildReferenceComparer.Instance)).Add(member.GetOwnershipIdentity());
                return true;
            }
        }
    }

    /// <summary>
    /// Whether registering <paramref name="identity"/>, an ownership identity, as
    /// a member of this view-model would close an owner cycle (R11.3, spec/02
    /// §7.1): it is this view-model or an owner above it. The walk goes from each
    /// view-model to the owner of its container, else to its hierarchical parent,
    /// else to its member owner, and stops at a view-model that it visited.
    /// </summary>
    private bool WouldCloseOwnerCycle(IComponentVM identity)
    {
        var visited = new HashSet<IComponentVM>(ChildReferenceComparer.Instance);
        IComponentVM? cursor = this;
        while (cursor is not null && visited.Add(cursor))
        {
            if (ReferenceEquals(cursor, identity)) return true;
            cursor = cursor.GetParent() is { } parent
                ? parent.Owner?.GetOwnershipIdentity()
                : (cursor as ComponentVMBase)?.HierarchicalParentNode ?? cursor.GetMemberOwner();
        }
        return false;
    }

    /// <summary>
    /// R11.5: <paramref name="member"/>, an ownership identity that this
    /// view-model owns, reached Disposed. It leaves the list, and its owner link
    /// is cleared, so this view-model keeps no reference to it.
    /// </summary>
    private void RemoveDisposedMember(ComponentVMBase member)
    {
        lock (_gate)
        {
            if (!ReferenceEquals(member._memberOwner, this)) return;
            member._memberOwner = null;
            _lifecycleMembers?.Remove(member);
            _members.RemoveAll(entry => ReferenceEquals(entry.GetOwnershipIdentity(), member));
        }
    }

    /// <summary>
    /// A snapshot of the members that <see cref="Member{TVM}(TVM)"/> registered,
    /// in registration order: for the destruct walk, the activation cascade and
    /// the tree walks. A view-model registered only with
    /// <see cref="OwnMember{T}"/> is not among them.
    /// </summary>
    internal IComponentVM[] LifecycleMembers()
    {
        lock (_gate)
        {
            if (_lifecycleMembers is not { Count: > 0 } lifecycle) return [];
            return _members.Where(entry => lifecycle.Contains(entry.GetOwnershipIdentity())).ToArray();
        }
    }

    // ── The construct walk (R13.1 step 4) ───────────────────────────────────

    /// <summary>
    /// The construct hook with its member walk. The walk comes after
    /// <see cref="OnConstruct"/> and after the task that it deferred to, unless
    /// the container's own walk ran it before its commit step (ADR-0484).
    /// </summary>
    private void RunConstructHook()
    {
        OnConstruct();
        var scope = t_lifecycleHookScope!;
        if (TakeDeferredLifecycleTask() is not { } deferred)
        {
            if (!EndMemberWalk()) CompleteLifecycleHookAfter(ConstructMembersAsync(scope));
            return;
        }
        // A continuation that runs inline, so a construct with no member to walk
        // completes as soon as its task does.
        CompleteLifecycleHookAfter(deferred.ContinueWith(
            completed => completed.Status != TaskStatus.RanToCompletion || WalkStopped(scope) || EndMemberWalk()
                ? completed
                : ConstructMembersOnForegroundAsync(scope),
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default).Unwrap());
    }

    private Task ConstructMembersAsync(LifecycleHookScope scope)
        => WalkChildrenAsync(scope, UnvisitedMembers(scope), construct: true);

    // The task that a hook deferred to can complete on any thread. The members construct on the
    // foreground, as the rest of a container walk does (spec/11 §3).
    private async Task ConstructMembersOnForegroundAsync(LifecycleHookScope scope)
    {
        await new ForegroundResumption(this);
        await ConstructMembersAsync(scope).ConfigureAwait(false);
    }

    private IEnumerable<IComponentVM> UnvisitedMembers(LifecycleHookScope scope)
    {
        while (NextMember(scope) is { } member) yield return member;
    }

    /// <summary>
    /// The next member that the construct walk of <paramref name="scope"/> did not
    /// visit, in registration order, or null when the walk is over (R11.4): it
    /// repeats until none remains, so it visits a member that another member's
    /// construct registers. A member that was disposed meanwhile left the list.
    /// </summary>
    private IComponentVM? NextMember(LifecycleHookScope scope)
    {
        lock (_gate)
        {
            if (scope.Abandoned || _memberWalkOver) return null;
            foreach (var entry in _members)
            {
                var identity = entry.GetOwnershipIdentity();
                if (_lifecycleMembers?.Contains(identity) == true && scope.VisitedMembers.Add(identity)) return entry;
            }
            _memberWalkOver = true;
            return null;
        }
    }

    /// <summary>Ends the member walk of a construct with no member to walk. Returns true when it is over.</summary>
    private bool EndMemberWalk()
    {
        lock (_gate)
        {
            if (_lifecycleMembers is not { Count: > 0 }) _memberWalkOver = true;
            return _memberWalkOver;
        }
    }

    // ── The destruct walk (R13.2 steps 4 and 5) ─────────────────────────────

    /// <summary>
    /// The destruct hook behind its member walk: the members destruct in reverse
    /// registration order, then <see cref="OnDestruct"/> runs. A walk that a
    /// disposal stopped runs no hook after it (LIFE-015).
    /// </summary>
    private void RunDestructHook()
    {
        var members = LifecycleMembers();
        if (members.Length == 0)
        {
            OnDestruct();
            return;
        }
        Array.Reverse(members);
        CompleteLifecycleHookAfter(DestructMembersAsync(t_lifecycleHookScope!, members));
    }

    private async Task DestructMembersAsync(LifecycleHookScope scope, IComponentVM[] members)
    {
        Task? hook = null;
        await WalkChildrenAsync(scope, members, construct: false, after: () => hook = DestructAfterMembers(scope))
            .ConfigureAwait(false);
        if (hook is not null) await hook.ConfigureAwait(false);
    }

    /// <summary>
    /// Runs <see cref="OnDestruct"/> once every member settled, and returns the
    /// task that it deferred to. Inside the running hook it is a plain call. After
    /// a background member settled, that hook has returned, so it runs in a hook
    /// of its own, on the scheduler of this view-model's hooks.
    /// </summary>
    private Task DestructAfterMembers(LifecycleHookScope scope)
    {
        if (ReferenceEquals(t_lifecycleHookScope, scope))
        {
            OnDestruct();
            return TakeDeferredLifecycleTask() ?? Task.CompletedTask;
        }
        if (!_background) return RunDestructHookOfItsOwn();
        var started = new TaskCompletionSource<Task>();
        _dispatcher.Background.Schedule((Self: this, Started: started), static (_, s) =>
        {
            try
            {
                s.Started.SetResult(s.Self.RunDestructHookOfItsOwn());
            }
            catch (Exception error)
            {
                s.Started.SetException(error);
            }
            return System.Reactive.Disposables.Disposable.Empty;
        });
        return started.Task.Unwrap();
    }

    private Task RunDestructHookOfItsOwn()
    {
        // A disposal admits no further hook.
        if (TryClaimLifecycleHook(ConstructionStatus.Destructing) is not { } lease) return Task.CompletedTask;
        RunLifecycleHook(OnDestruct, lease);
        return TakeDeferredLifecycleTask() ?? Task.CompletedTask;
    }
}
