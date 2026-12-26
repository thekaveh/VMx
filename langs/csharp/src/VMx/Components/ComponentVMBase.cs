using System.ComponentModel;
using System.Reactive;
using System.Reactive.Disposables;
using System.Reactive.Subjects;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Commands;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Messages;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Components;

/// <summary>
/// Abstract base class for all ComponentVM variants. Implements <see cref="IComponentVM"/>:
/// lifecycle state machine (Construct/Destruct/Reconstruct/Dispose), hub messaging,
/// INPC events, built-in commands, and selection predicates.
///
/// See spec/05-component-vm.md and spec/02-lifecycle.md.
/// </summary>
public abstract partial class ComponentVMBase : IComponentVM, IComponentVMInternals
{
    private readonly IMessageHub _hub;
    private readonly List<IDisposable> _ownedResources = [];

    // Member VMs registered through OwnMember or Member, disposed in registration order.
    // With no foreign hook running, they reach Disposed before this VM
    // publishes Disposed; a foreign disposal publishes Disposed first and
    // disposes them after the hook releases its lease (spec/02 §7.1,
    // LIFE-015). Guarded by _gate.
    private readonly List<IComponentVM> _members = [];
    // Set under _gate when disposal takes the member list; a later
    // registration disposes its member at once.
    private bool _membersTaken;
    // Set under _gate when a disposal with registered members starts. Until
    // that disposal publishes Disposed, any further Dispose() on any thread
    // returns at once and does nothing (spec/02 §7.1).
    private bool _memberCascadeRunning;
    // The VM that registered this one with OwnMember or Member, until that VM
    // takes its members for disposal or this one reaches Disposed (spec/02 §7.1,
    // ADR-0403).
    private volatile IComponentVM? _memberOwner;

    /// <summary>
    /// The dispatcher supplied at construction. <c>private protected</c> so
    /// same-assembly container subclasses can schedule on it without re-storing
    /// their own copy.
    /// </summary>
    private protected readonly IDispatcher _dispatcher;
    private readonly bool _background;

    /// <summary>
    /// The dispatcher supplied at construction, read-only and <c>protected</c>
    /// so subclasses in any assembly can schedule on it (ADR-0229).
    /// </summary>
    /// <remarks>
    /// Inside a subclass, an unqualified <c>Dispatcher</c> type name, such as
    /// Avalonia's <c>Dispatcher.UIThread</c> or WPF's <c>Dispatcher.CurrentDispatcher</c>,
    /// binds to this property. Write the namespace-qualified type, or add a
    /// <c>using</c> alias.
    /// </remarks>
    protected IDispatcher Dispatcher => _dispatcher;

    // ── Lifecycle state ─────────────────────────────────────────────────────
    // _gate atomically admits lifecycle state transitions and orders their
    // externally observable delivery against Dispose(). Observer callbacks are
    // drained outside the gate so two VMs can safely react to each other's
    // lifecycle messages without acquiring their gates in opposing order.
    private readonly object _gate = new();

    // Makes the owner check and the registration of a member one step, so two
    // owners on two threads never both register one member (ADR-0403). It is a
    // leaf lock, taken inside the registering owner's _gate.
    private static readonly object MemberOwnerGate = new();

    // The lock that guards every walk target (ADR-0255). It is a leaf lock: it is
    // held only to read or write _walkTarget, and no lifecycle gate is taken while
    // it is held, so the two cannot deadlock.
    private static readonly object WalkTargetLock = new();

    // The view-model that this VM's child-transition walk is starting or joining
    // (ADR-0255). Read and written under WalkTargetLock only.
    private IComponentVM? _walkTarget;

    /// <summary>
    /// One lifecycle resource that a foreign thread can wait for: a lifecycle
    /// delivery, an admitted hook lease or a settlement. Its waits are edges of
    /// the shared <see cref="WaitForGraph"/>, keyed by this instance and never by the VM
    /// (spec/03 §4.1, ADR-0172, #1156). A waiter records its edge only while
    /// the resource is unfinished, and the owner removes every edge on it
    /// before it sets <see cref="Completed"/>. Both steps run under this
    /// resource's own lock, so no edge outlives the owner's release (#1183).
    /// A resource that no foreign thread waits for never touches the graph.
    /// </summary>
    private abstract class LifecycleWaitResource
    {
        private readonly object _sync = new();
        private bool _watched;

        internal ManualResetEventSlim Completed { get; } = new(false);

        /// <summary>
        /// Waits on <paramref name="caller"/>'s thread until <paramref name="owner"/>
        /// finishes this resource. Returns <see langword="false"/>, without
        /// waiting, when that wait would close a live wait-for cycle.
        /// <paramref name="wokenForTesting"/> runs after the wait ends and
        /// before the caller removes its own edge.
        /// </summary>
        internal bool WaitUnlessCyclic(int owner, int caller, Action? wokenForTesting)
        {
            var recorded = false;
            lock (_sync)
            {
                if (!Completed.IsSet)
                {
                    if (!WaitForGraph.Shared.TryBeginWait(this, owner, caller)) return false;
                    _watched = true;
                    recorded = true;
                }
            }
            try
            {
                Completed.Wait();
                if (recorded) wokenForTesting?.Invoke();
            }
            finally
            {
                if (recorded) WaitForGraph.Shared.EndWait(caller);
            }
            return true;
        }

        /// <summary>
        /// Removes the waits on this resource, then wakes its waiters.
        /// </summary>
        internal void Finish()
        {
            lock (_sync)
            {
                if (_watched) WaitForGraph.Shared.ReleaseWaiters(this);
                Completed.Set();
            }
        }
    }

    private sealed class LifecycleDelivery(Action action) : LifecycleWaitResource
    {
        internal Action Action { get; } = action;
        internal ExceptionDispatchInfo? Failure { get; set; }
    }

    private sealed class LifecycleHookLease : LifecycleWaitResource
    {
        internal int OwnerThreadId { get; } = Environment.CurrentManagedThreadId;
        internal Action? DeferredDisposal { get; set; }
    }

    /// <summary>
    /// The end of a transition that publishes its settled status. The thread
    /// that committed the status owns it, and finishes it when the transition
    /// ends (see <see cref="AdmitTransition"/>).
    /// </summary>
    private sealed class LifecycleSettlement : LifecycleWaitResource
    {
        internal int OwnerThreadId { get; } = Environment.CurrentManagedThreadId;
    }

    private readonly Queue<LifecycleDelivery> _lifecycleDeliveries = [];
    private bool _lifecycleDeliveryDraining;
    private int _lifecycleDeliveryDrainerThreadId;

    // volatile so the unlocked fast-path reads (Status, IsConstructed, the Can*
    // predicates, the idempotent lifecycle guards) never observe a stale value
    // written by a transition completing on the background scheduler.
    private volatile ConstructionStatus _status = ConstructionStatus.Destructed;

    // Set only by a container's commit step: its Constructed state is
    // committed, but the Constructed status is not yet published (spec/06
    // §5.1). Cleared under _gate when any status publication starts.
    private volatile bool _constructPublicationPending;
    private volatile bool _inFlight;
    // The number of transitions admitted so far: it identifies the one in flight.
    private int _transitionCount;
    // Present while the in-flight transition publishes its settled status.
    // Another thread's lifecycle call waits for it (spec/02 §2.4).
    private LifecycleSettlement? _settlement;
    // Each is completed with the status that the transition settled at.
    private readonly List<TaskCompletionSource<ConstructionStatus>> _lifecycleWaiters = [];
    private Task? _deferredLifecycleTask;
    private LifecycleHookLease? _activeHookLease;
    // Set when the inline dispose cascade starts: disposal disposes the
    // children and members ahead of its own terminal transition (spec/02
    // §7.2). No lifecycle hook is admitted from then on, and a lifecycle call
    // that starts fails as it would on a Disposed VM (ADR-0175). Never cleared.
    private bool _hookAdmissionClosed;
    // Set under _gate when disposal starts, before a container disposes its
    // children. Never cleared. From then on, no status other than Disposed
    // commits (TrySetStatus): a deferred child walk drives no further child
    // and publishes neither its success nor its rollback status (#755), and a
    // transition that started before an inline dispose cascade publishes
    // nothing more (spec/02 §7.2, ADR-0175).
    private bool _childTransitionAbandoned;
    // The hook scope of the walk that the last lifecycle hook deferred to.
    private LifecycleHookScope? _deferredWalkScope;

    // ── Selection state ─────────────────────────────────────────────────────
    private bool _isCurrent;

    // ── Status-change trigger (drives command CanExecute re-evaluation) ─────
    private readonly Subject<Unit> _statusTrigger = new();
    private bool _triggerDisposed;

    // ── Selection-input trigger (ADR-0242) ──────────────────────────────────
    // Fires when IsCurrent or the Parent link changes. Only SelectCommand and
    // DeselectCommand subscribe to it, next to the status trigger.
    private readonly Subject<Unit> _selectionTrigger = new();

    // ── Commands (lazily built on first access — VMX-018) ───────────────────
    private ICommand? _selectCommand;
    private ICommand? _deselectCommand;
    private ICommand? _selectNextCommand;
    private ICommand? _selectPreviousCommand;
    private ICommand? _reconstructCommand;

    // ── Lifecycle callbacks ─────────────────────────────────────────────────
    private readonly Action? _onConstruct;
    private readonly Action? _onDestruct;

    // ── Virtual lifecycle hooks for subclasses (e.g. CompositeVMBase) ────────
    /// <summary>
    /// Called between the Constructing and Constructed status transitions.
    /// Override to perform additional setup (e.g. construct children).
    /// Base implementation invokes the <c>onConstruct</c> delegate.
    /// </summary>
    protected virtual void OnConstruct() => _onConstruct?.Invoke();

    /// <summary>
    /// Called between the Destructing and Destructed status transitions.
    /// Override to perform additional teardown (e.g. destruct children).
    /// Base implementation invokes the <c>onDestruct</c> delegate.
    /// </summary>
    protected virtual void OnDestruct() => _onDestruct?.Invoke();

    /// <summary>
    /// Defers this VM's terminal lifecycle status until <paramref name="task"/>
    /// settles. Call it from this VM's own <see cref="OnConstruct"/> or
    /// <see cref="OnDestruct"/> override, including the two phases of
    /// <see cref="Reconstruct"/>, with the task that
    /// <see cref="TransitionChildrenAsync(IEnumerable{IComponentVM}, bool, Action?)"/>
    /// returns (spec/02 §6.1, ADR-0162):
    /// <code>
    /// protected override void OnConstruct()
    ///     =&gt; CompleteLifecycleHookAfter(TransitionChildrenAsync([_chart, _table], construct: true));
    ///
    /// protected override void OnDestruct()
    ///     =&gt; CompleteLifecycleHookAfter(TransitionChildrenAsync([_table, _chart], construct: false));
    /// </code>
    /// While the task is pending, this VM stays <see cref="ConstructionStatus.Constructing"/>
    /// or <see cref="ConstructionStatus.Destructing"/>. When the task completes, this VM
    /// publishes its terminal status. When the task faults, this VM rolls back to its
    /// prior settled status, and the fault reaches the caller of the asynchronous
    /// lifecycle method or the background-failure path. A task that already
    /// completed is observed at once, so a synchronous failure throws from the hook.
    /// </summary>
    /// <param name="task">The work that this VM's transition waits for.</param>
    /// <exception cref="InvalidOperationException">
    /// This VM's own construct or destruct hook is not running on the calling
    /// thread, or the running hook already deferred its completion.
    /// </exception>
    protected void CompleteLifecycleHookAfter(Task task)
    {
        ThrowHelper.ThrowIfNull(task, nameof(task));
        if (!ReferenceEquals(t_lifecycleHookScope?.Owner, this))
            throw new InvalidOperationException(
                $"CompleteLifecycleHookAfter can be called only from the construct or destruct hook of '{Name}'.");

        if (task.IsCompleted)
        {
            task.GetAwaiter().GetResult();
            return;
        }

        lock (_gate)
        {
            if (_deferredLifecycleTask is not null)
                throw new InvalidOperationException("A lifecycle hook already deferred completion.");
            _deferredLifecycleTask = task;
        }
    }

    internal sealed class ChildReferenceComparer : IEqualityComparer<IComponentVM>
    {
        internal static ChildReferenceComparer Instance { get; } = new();

        public bool Equals(IComponentVM? x, IComponentVM? y) => ReferenceEquals(x, y);

        public int GetHashCode(IComponentVM obj) => RuntimeHelpers.GetHashCode(obj);
    }

    /// <summary>
    /// Constructs or destructs member view-models as part of this VM's own
    /// transition (spec/02 §6.1, ADR-0162). Pass the returned task to
    /// <see cref="CompleteLifecycleHookAfter"/> from the same hook:
    /// <code>
    /// protected override void OnConstruct()
    ///     =&gt; CompleteLifecycleHookAfter(TransitionChildrenAsync([_chart, _table], construct: true));
    /// </code>
    /// <list type="bullet">
    /// <item>The walk takes <paramref name="children"/> in the given order and
    /// starts a child only after the previous child settled. To destruct in
    /// reverse, pass the reversed list.</item>
    /// <item>A child already at the target status (<see cref="ConstructionStatus.Constructed"/>
    /// or <see cref="ConstructionStatus.Destructed"/>) is skipped. A child already
    /// <see cref="ConstructionStatus.Constructing"/> or <see cref="ConstructionStatus.Destructing"/>
    /// is joined and is not started again. A <see cref="ConstructionStatus.Disposed"/>
    /// child is skipped.</item>
    /// <item>A background child keeps this VM in its transient status until the
    /// child settles. The rest of the walk then continues on this VM's
    /// foreground dispatcher.</item>
    /// <item>A child that reaches <see cref="ConstructionStatus.Disposed"/> while the
    /// walk waits for it ends the wait as a success.</item>
    /// <item>A child that settles at another status faults the task with an
    /// <see cref="InvalidOperationException"/>, and later children do not start.
    /// This VM then rolls back to its prior settled status. Siblings that already
    /// reached the target are not undone.</item>
    /// <item><paramref name="after"/> runs exactly once, after every child settled at
    /// the target and before this VM publishes its terminal status. A throwing
    /// <paramref name="after"/> faults the task like a failing child.</item>
    /// </list>
    /// Members are not container children: the walk sets no parent link and no
    /// selection. Register them with <see cref="OwnMember{T}"/> for disposal.
    /// </summary>
    /// <param name="children">The member view-models, in walk order.</param>
    /// <param name="construct"><see langword="true"/> to construct; <see langword="false"/> to destruct.</param>
    /// <param name="after">Optional work that runs once every child settled at the target.</param>
    /// <returns>A task that completes when the walk and <paramref name="after"/> finished.</returns>
    /// <exception cref="InvalidOperationException">
    /// No construct or destruct hook is running on the calling thread. The
    /// exception is thrown synchronously, and no child starts.
    /// </exception>
    protected static Task TransitionChildrenAsync(
        IEnumerable<IComponentVM> children,
        bool construct,
        Action? after = null)
    {
        ThrowHelper.ThrowIfNull(children, nameof(children));
        if (t_lifecycleHookScope is null)
            throw new InvalidOperationException(
                "TransitionChildrenAsync can be called only from a construct or destruct hook.");
        return TransitionChildrenAsync(children, construct, after, joined: null);
    }

    /// <summary>
    /// Transitions children sequentially. A child in <paramref name="joined"/>
    /// already started this transition (factory population) or is a late
    /// child whose auto-construct add started it: it is joined through
    /// <paramref name="join"/> (default: join only) and its settled status is
    /// final, so it is never restarted. The set is read live, so a lazy
    /// <paramref name="children"/> walk may add to it.
    /// <para>
    /// A container's construct walk passes <paramref name="isMember"/>: it
    /// counts members only (spec/06 §5.1, ADR-0186). The walk skips a child
    /// that is no longer a member before it starts or joins it, and ignores
    /// the result of a child that is no longer a member when it settles.
    /// </para>
    /// </summary>
    private protected static Task TransitionChildrenAsync(
        IEnumerable<IComponentVM> children,
        bool construct,
        Action? after,
        ISet<IComponentVM>? joined,
        Func<IComponentVM, Task>? join = null,
        Func<IComponentVM?>? seal = null,
        Func<IComponentVM, bool>? isMember = null)
        => WalkChildrenAsync(t_lifecycleHookScope, children, construct, after, joined, join, seal, isMember);

    /// <summary>
    /// The walk of <see cref="TransitionChildrenAsync(IEnumerable{IComponentVM}, bool, Action?, ISet{IComponentVM}?, Func{IComponentVM, Task}?, Func{IComponentVM?}?, Func{IComponentVM, bool}?)"/>
    /// for the hook of <paramref name="scope"/>, through which it returns to the
    /// owner's foreground.
    /// </summary>
    private static async Task WalkChildrenAsync(
        LifecycleHookScope? scope,
        IEnumerable<IComponentVM> children,
        bool construct,
        Action? after = null,
        ISet<IComponentVM>? joined = null,
        Func<IComponentVM, Task>? join = null,
        Func<IComponentVM?>? seal = null,
        Func<IComponentVM, bool>? isMember = null)
    {
        // The child is a member registered with Member, which the container does not hold.
        var registered = false;
        bool Removed(IComponentVM child) => construct && !registered && isMember is not null && !isMember(child);

        using var walk = children.GetEnumerator();
        var walkedAll = false;
        try
        {
            while (true)
            {
                IComponentVM child;
                if (!walkedAll && walk.MoveNext())
                {
                    child = walk.Current;
                }
                else
                {
                    if (!walkedAll)
                    {
                        walkedAll = true;
                        // Inline: either still inside the hook (no child yielded) or
                        // already on the owner's foreground. An abandoned walk, or one
                        // whose owner was disposed while it waited to resume, never
                        // runs its continuation: the user onDestruct or the Current
                        // selector would run after Dispose() (#735).
                        if (WalkStopped(scope)) return;
                        after?.Invoke();
                    }
                    // A container's commit step (spec/06 §5.1): `seal` returns a
                    // child added after the walk's last scan, which the walk then
                    // joins, or commits the Constructed state and returns null.
                    // `after` runs once, never again. The registered members and the
                    // starts of the reactions come before the commit step (R13.1
                    // steps 4 and 5, ADR-0484).
                    if (seal is null || WalkStopped(scope)) return;
                    var next = scope?.Owner.NextMember(scope);
                    registered = next is not null;
                    if (next is null)
                    {
                        scope?.Owner.StartReactionsBeforeCommit();
                        next = seal();
                    }
                    if (next is null) return;
                    child = next;
                }

                // An abandoned walk (its hook threw after deferring) drives no
                // further children, matching Python and TypeScript; nor does a walk
                // whose owner was disposed, as TypeScript abandons it on dispose.
                if (WalkStopped(scope)) return;
                // A child removed before the walk reaches it is never started.
                if (Removed(child)) continue;
                // A Disposed child is skipped: the walk calls no lifecycle
                // operation on it and does not fail (spec/02 §6, ADR-0189).
                if (child.Status == ConstructionStatus.Disposed) continue;
                // Refuse a self-walk or a walk cycle before the walk starts or joins
                // the child (ADR-0255). The throw faults the walk, which rolls back.
                if (scope is not null) ClaimWalkTarget(scope.Owner, child);
                Task pending;
                try
                {
                    if (construct)
                    {
                        var isJoined = joined is not null && joined.Contains(child);
                        pending = !isJoined
                            ? child.ConstructOrJoinAsync()
                            : join is not null ? join(child) : child.JoinConstructAsync();
                    }
                    else
                    {
                        // A child already Destructing is joined, never destructed a
                        // second time (spec/02 §6, #754).
                        pending = child.DestructOrJoinAsync();
                    }
                }
                catch when (Removed(child))
                {
                    pending = Task.CompletedTask;
                }
                var resumes = !pending.IsCompleted;
                // The walk keeps waiting on a child removed meanwhile, and ignores
                // its result (ADR-0186).
                var removed = false;
                try { await pending.ConfigureAwait(false); }
                catch when (Removed(child)) { removed = true; }
                removed = removed || Removed(child);
                // The walk no longer waits on this child (ADR-0255).
                if (scope is not null) ReleaseWalkTarget(scope.Owner);
                // A child that reached Disposed while the walk waited settles the
                // wait as a success (spec/02 §6, ADR-0189).
                var settled = SettledStatus(child, pending);
                if (!removed && construct && settled is not ConstructionStatus.Constructed and not ConstructionStatus.Disposed)
                    throw new InvalidOperationException(
                        $"Child '{child.Name}' did not reach Constructed.");
                if (!construct && settled is not ConstructionStatus.Destructed and not ConstructionStatus.Disposed)
                    throw new InvalidOperationException(
                        $"Child '{child.Name}' did not reach Destructed.");

                // spec/11 §3: a child that settled asynchronously resumes the walk on a
                // pool thread. Later siblings raise CollectionChanged / IsCurrent and run
                // user hooks, so the rest of the walk, and `after`, continue on the
                // owner's foreground dispatcher, like the terminal status. A walk whose
                // children all settle synchronously never hops: it stays on the caller.
                if (resumes && scope is not null)
                    await new ForegroundResumption(scope.Owner);
            }
        }
        finally
        {
            // The walk waits on no child once it ends, by success or failure (ADR-0255).
            if (scope is not null) ReleaseWalkTarget(scope.Owner);
        }
    }

    /// <summary>
    /// The status at which <paramref name="child"/> settled the transition that a
    /// walk waited for. A lifecycle call that waited for the same transition can
    /// change <c>Status</c> before the walk resumes (spec/02 §2.4).
    /// </summary>
    internal static ConstructionStatus SettledStatus(IComponentVM child, Task transition)
        => transition is Task<ConstructionStatus> { Status: TaskStatus.RanToCompletion } settled
            ? settled.Result
            : child.Status;

    /// <summary>
    /// The container commit step: flips a construct still in flight to
    /// Constructed without publishing it. The caller holds its membership gate,
    /// so an add reads either Constructing (before the flip, and its child is
    /// joined) or Constructed (and follows the add-after-Constructed rule). The
    /// base still publishes the single Constructed status when the transition
    /// completes (spec/06 §5.1).
    /// <para>
    /// If an inline dispose cascade starts on another thread after the flip,
    /// that Constructed publication is dropped (spec/02 §7.2 Rule 3), and
    /// Status reads the committed Constructed until the cascade publishes
    /// Disposed. The superseded call's waiters then complete without error,
    /// as Rule 4 describes for a call superseded by Disposed.
    /// </para>
    /// </summary>
    private void MarkConstructedBeforePublication(LifecycleHookScope? scope)
    {
        lock (_gate)
        {
            // Once disposal has started, nothing but Disposed commits (ADR-0175).
            // A walk that disposal stopped, or that its raising hook abandoned,
            // commits nothing; the hook marks it under this lock (ADR-0186).
            if (_status != ConstructionStatus.Constructing || !_inFlight || _childTransitionAbandoned ||
                scope?.Abandoned == true) return;
            // R15.2: a computed over IsConstructed read before the publication is fresh.
            if (ReactiveGraph.NativeTracking) CommitStatusLocked(ConstructionStatus.Constructed);
            _status = ConstructionStatus.Constructed;
            _constructPublicationPending = true;
        }
    }

    /// <summary>
    /// The container commit step of the construct walk that the running
    /// lifecycle hook starts (see MarkConstructedBeforePublication). Call it
    /// from that hook, so the step knows the walk's scope.
    /// </summary>
    private protected Action ConstructCommitForRunningHook()
    {
        var scope = t_lifecycleHookScope;
        return () => MarkConstructedBeforePublication(scope);
    }

    private static bool WalkStopped(LifecycleHookScope? scope)
        => scope is not null && (scope.Abandoned || scope.Owner.IsDisposed());

    /// <summary>
    /// Records that the walk of <paramref name="owner"/> starts or joins
    /// <paramref name="child"/> (ADR-0255). A walk cannot wait on itself: when the
    /// child is the owner, or the walk targets reached from the child lead back to
    /// the owner, this throws and leaves the owner without a target, so the walk
    /// starts or joins no child.
    /// </summary>
    private static void ClaimWalkTarget(ComponentVMBase owner, IComponentVM child)
    {
        var target = child.GetOwnershipIdentity();
        if (ReferenceEquals(target, owner))
            throw new InvalidOperationException(
                $"a walk cannot transition its own view-model '{owner.Name}'");
        lock (WalkTargetLock)
        {
            owner._walkTarget = target;
            IComponentVM? current = target;
            while (current is not null)
            {
                if (ReferenceEquals(current, owner))
                {
                    owner._walkTarget = null;
                    throw new InvalidOperationException(
                        $"joining '{child.Name}' would close a walk cycle through '{owner.Name}'");
                }
                current = current is ComponentVMBase walking ? walking._walkTarget : null;
            }
        }
    }

    /// <summary>Clears the walk target of <paramref name="owner"/> (ADR-0255).</summary>
    private static void ReleaseWalkTarget(ComponentVMBase owner)
    {
        lock (WalkTargetLock) owner._walkTarget = null;
    }

    /// <summary>
    /// Stops waiting for a pending child transition without settling this VM.
    /// Disposal calls this under <c>_gate</c> before it disposes any child, so
    /// a child reaching Disposed does not roll this VM back before its own
    /// Disposed (#755).
    /// </summary>
    private void AbandonChildTransitionLocked()
    {
        _childTransitionAbandoned = true;
        // Only a walk whose hook already returned with a deferral is stopped;
        // a hook still running keeps its synchronous walk intact.
        if (_deferredWalkScope is { } scope)
            scope.Abandoned = true;
    }

    /// <summary>The lifecycle hook currently running on this thread, if any.</summary>
    [ThreadStatic]
    private static LifecycleHookScope? t_lifecycleHookScope;

    private sealed class LifecycleHookScope(ComponentVMBase owner)
    {
        internal ComponentVMBase Owner { get; } = owner;
        internal volatile bool Abandoned;

        // The identities of the members that the construct walk visited (R11.4). Guarded by the owner's _gate.
        internal HashSet<IComponentVM> VisitedMembers => _visitedMembers ??= new(ChildReferenceComparer.Instance);
        private HashSet<IComponentVM>? _visitedMembers;
    }

    /// <summary>
    /// Awaitable that resumes the awaiting walk on the owner's foreground
    /// dispatcher. A rejected schedule never escapes the awaiter: the walk resumes
    /// on the pool and faults with the scheduling error.
    /// </summary>
    private sealed class ForegroundResumption(ComponentVMBase owner) : INotifyCompletion
    {
        private ExceptionDispatchInfo? _failure;

        public ForegroundResumption GetAwaiter() => this;

        public bool IsCompleted => false;

        public void OnCompleted(Action continuation)
        {
            try
            {
                owner._dispatcher.Foreground.Schedule(continuation, static (_, resume) =>
                {
                    resume();
                    return Disposable.Empty;
                });
            }
            catch (Exception error)
            {
                _failure = ExceptionDispatchInfo.Capture(error);
                ThreadPool.QueueUserWorkItem(static resume => ((Action)resume!)(), continuation);
            }
        }

        public void GetResult() => _failure?.Throw();
    }

    /// <summary>
    /// Runs one lifecycle hook with a fresh deferral slot. A hook that throws
    /// after deferring completion abandons that deferral: its continuation never
    /// runs and its eventual fault is observed (ADR-0109), so the next transition
    /// starts clean. When the hook returns and a terminal cleanup that a wait
    /// cycle deferred to it fails, the hook's lifecycle call throws that
    /// failure after the lease is released, as for a hook failure (ADR-0200).
    /// </summary>
    private void RunLifecycleHook(Action hook, LifecycleHookLease lease)
    {
        var scope = new LifecycleHookScope(this);
        lock (_gate)
        {
            _deferredLifecycleTask = null;
        }
        var previous = t_lifecycleHookScope;
        t_lifecycleHookScope = scope;
        var hookFailed = false;
        ExceptionDispatchInfo? cleanupFailure = null;
        try
        {
            hook();
        }
        catch
        {
            hookFailed = true;
            // Mark the walk abandoned before the hook's lease is released, so a
            // child settling on another thread drives no further child. The
            // mark is taken under _gate, so the commit step, which checks it
            // under _gate, commits nothing after it (ADR-0186).
            AbandonHookDeferral(scope);
            throw;
        }
        finally
        {
            t_lifecycleHookScope = previous;
            var deferredFailure = FinishLifecycleHook(lease);
            // A hook failure stays first: a deferred cleanup failure never
            // replaces it (ADR-0126).
            if (!hookFailed) cleanupFailure = deferredFailure;
            _lifecycleProbes?.AfterHookLeaseReleased?.Invoke();
        }

        if (cleanupFailure is not null)
        {
            // The call that runs a deferred terminal cleanup reports its first
            // failure (ADR-0200). Disposed has superseded this call, so it
            // abandons its deferral and propagates the failure.
            AbandonHookDeferral(scope);
            cleanupFailure.Throw();
        }

        lock (_gate)
        {
            // The hook returned. A walk it deferred to stops once disposal
            // starts, including a disposal that started while it ran.
            _deferredWalkScope = _deferredLifecycleTask is null ? null : scope;
            if (_deferredWalkScope is not null && _childTransitionAbandoned)
                scope.Abandoned = true;
        }
    }

    /// <summary>
    /// Stops the walk that the hook deferred to and observes the abandoned
    /// deferral's eventual fault (ADR-0109).
    /// </summary>
    private void AbandonHookDeferral(LifecycleHookScope scope)
    {
        lock (_gate) scope.Abandoned = true;
        var abandoned = TakeDeferredLifecycleTask();
        _ = abandoned?.ContinueWith(
            static completed => _ = completed.Exception,
            CancellationToken.None,
            TaskContinuationOptions.OnlyOnFaulted | TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
    }

    /// <summary>
    /// Called by <see cref="Dispose()"/> after the status reaches Disposed,
    /// before command disposal. Override for additional cleanup.
    /// Base implementation is empty.
    /// </summary>
    protected virtual void OnDispose() { }

    // ── Parent (set by CompositeVM when a child is added) ───────────────────
    private IParentCompositeVM? _parent;

    /// <summary>
    /// Written by the container. A link that changes re-raises
    /// <c>CanExecuteChanged</c> of Select and Deselect (ADR-0242). The link
    /// emits no <c>PropertyChangedMessage</c> (spec/05 §6.1).
    /// </summary>
    internal IParentCompositeVM? Parent
    {
        get => _parent;
        set
        {
            if (ReferenceEquals(_parent, value)) return;
            _parent = value;
            RaiseSelectionInputsChanged();
        }
    }

    // ── IComponentVMInternals explicit implementation ─────────────────────────
    IParentCompositeVM? IComponentVMInternals.Parent => Parent;
    IComponentVM IComponentVMInternals.OwnershipIdentity => this;
    IComponentVM? IComponentVMInternals.MemberOwner { get => _memberOwner; set => _memberOwner = value; }
    void IComponentVMInternals.SetParent(IParentCompositeVM? parent) => Parent = parent;
    bool IComponentVMInternals.CommitIsCurrent(bool value) => CommitIsCurrent(value);
    void IComponentVMInternals.PublishIsCurrent() => PublishIsCurrentFlag();
    Task IComponentVMInternals.ConstructOrJoinAsync() => ConstructOrJoinAsync();
    Task IComponentVMInternals.JoinConstructAsync() => JoinConstructAsync();

    // ── IComponentVM: identity ──────────────────────────────────────────────
    /// <inheritdoc/>
    public string Name { get; }

    /// <inheritdoc/>
    public string Hint { get; }

    /// <inheritdoc/>
    public IMessageHub Hub => _hub;

    /// <inheritdoc/>
    public virtual ViewModelType Type => ViewModelType.Component;

    // ── IComponentVM: status ────────────────────────────────────────────────
    // Status, IsConstructed and IsCurrent are native nodes of registered
    // reactive state (R15.1): a read inside a frame is tracked.

    /// <inheritdoc/>
    public ConstructionStatus Status
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(Status));
            return _status;
        }
    }

    /// <inheritdoc/>
    public bool IsConstructed
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(IsConstructed));
            return _status == ConstructionStatus.Constructed;
        }
    }

    /// <inheritdoc/>
    public bool IsCurrent
    {
        get
        {
            if (ReactiveGraph.NativeTracking) TrackNative(nameof(IsCurrent));
            return _isCurrent;
        }
        internal set
        {
            if (!CommitIsCurrent(value)) return;
            if (!ReactiveGraph.NativeTracking)
            {
                PublishIsCurrentFlag();
                return;
            }
            // R15.2: one write, committed before the helper delivers.
            ReactiveGraph.RunOperation(null, LibraryOperationKind.Mutation, this, static vm =>
            {
                vm.CommitNative(nameof(IsCurrent));
                vm.PublishIsCurrentFlag();
            });
        }
    }

    private bool CommitIsCurrent(bool value)
    {
        // Post-dispose guard: spec/02 invariant 3 — Disposed is terminal.
        // A selection change on an already-disposed VM publishes nothing (no
        // INPC raise, no hub PropertyChangedMessage), mirroring Swift
        // (VMX-006). One change still applies: when its composite stops
        // making it Current, the flag becomes false (ADR-0189). Reads the
        // terminal state under the same _gate the lifecycle-race guards use.
        if (IsDisposed())
        {
            if (!value) _isCurrent = false;
            return false;
        }

        // Idempotent-set guard: spec/03-messages.md mandates that a property
        // assignment to the same value MUST NOT emit a PropertyChanged hub
        // message (PROP-002). The guard also avoids redundant INPC raises.
        if (_isCurrent == value) return false;
        _isCurrent = value;
        return true;
    }

    /// <summary>
    /// Publishes a committed <c>IsCurrent</c> change, then re-raises the
    /// selection commands (ADR-0242). Runs after the state guard is released.
    /// </summary>
    private void PublishIsCurrentFlag()
    {
        try
        {
            // The caller committed the native node (R15.2).
            NotifyCommitted(nameof(IsCurrent));
        }
        finally
        {
            RaiseSelectionInputsChanged();
        }
    }

    /// <summary>
    /// Queues the Select and Deselect notification (ADR-0242). It is emitted
    /// when the outermost <see cref="SelectionInputScope"/> on this thread
    /// closes, after every container lock is released, or at once when no
    /// scope is open.
    /// </summary>
    private void RaiseSelectionInputsChanged() => SelectionInputScope.Queue(this);

    /// <summary>
    /// Emits the Select and Deselect notification (ADR-0242). The check runs
    /// under <c>_gate</c>. The emission runs outside it, so no consumer callback
    /// runs under the state guard. After teardown the selection subject is
    /// completed and never disposed, so an emission that races teardown is a
    /// silent no-op rather than a disposed-subject fault.
    /// </summary>
    internal void EmitSelectionInputs()
    {
        bool live;
        lock (_gate) live = !_triggerDisposed;
        if (live) _selectionTrigger.OnNext(Unit.Default);
    }

    // ── IComponentVM: commands (lazily built + cached — VMX-018) ────────────
    /// <inheritdoc/>
    public ICommand SelectCommand =>
        _selectCommand ??= BuildCommand(CanSelect, Select, selectionInputs: true);

    /// <inheritdoc/>
    public ICommand DeselectCommand =>
        _deselectCommand ??= BuildCommand(CanDeselect, Deselect, selectionInputs: true);

    /// <inheritdoc/>
    public ICommand SelectNextCommand =>
        _selectNextCommand ??= BuildCommand(CanSelectNext, SelectNext);

    /// <inheritdoc/>
    public ICommand SelectPreviousCommand =>
        _selectPreviousCommand ??= BuildCommand(CanSelectPrevious, SelectPrevious);

    /// <inheritdoc/>
    public ICommand ReconstructCommand =>
        _reconstructCommand ??= BuildCommand(CanReconstruct, Reconstruct);

    // ── INotifyPropertyChanged ──────────────────────────────────────────────
    private PropertyChangedEventHandler? _propertyChanged;

    // The accessors combine and remove handlers as a field-like event does.
    // The first handler activates this view-model (R4.2 b).
    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged
    {
        add
        {
            var current = _propertyChanged;
            while (true)
            {
                var combined = (PropertyChangedEventHandler?)Delegate.Combine(current, value);
                var seen = Interlocked.CompareExchange(ref _propertyChanged, combined, current);
                if (ReferenceEquals(seen, current)) break;
                current = seen;
            }
            if (value is not null) ActivateReactive();
        }
        remove
        {
            var current = _propertyChanged;
            while (true)
            {
                var remaining = (PropertyChangedEventHandler?)Delegate.Remove(current, value);
                var seen = Interlocked.CompareExchange(ref _propertyChanged, remaining, current);
                if (ReferenceEquals(seen, current)) break;
                current = seen;
            }
        }
    }

    // ── Constructor ─────────────────────────────────────────────────────────
    /// <summary>
    /// Called from the concrete builder's Build() method.
    /// </summary>
    protected ComponentVMBase(
        string name,
        string hint,
        IMessageHub hub,
        IDispatcher dispatcher,
        Action? onConstruct,
        Action? onDestruct,
        bool background = false)
    {
        Name = name;
        Hint = hint;
        _hub = hub;
        _dispatcher = dispatcher;
        _background = background;
        _onConstruct = onConstruct;
        _onDestruct = onDestruct;

        // Built-in commands are built lazily on first access (VMX-018) — see
        // BuildCommand. Eager construction allocated five RelayCommands plus
        // five status-trigger subscriptions per VM, four of which are
        // permanently inert on a leaf VM.
    }

    /// <summary>
    /// Initializes the base with an empty <see cref="Hint"/>, the default the
    /// builders use (spec/10 §4).
    /// </summary>
    protected ComponentVMBase(
        string name,
        IMessageHub hub,
        IDispatcher dispatcher,
        Action? onConstruct = null,
        Action? onDestruct = null,
        bool background = false)
        : this(name, string.Empty, hub, dispatcher, onConstruct, onDestruct, background)
    {
    }

    /// <summary>
    /// Builds a built-in command, wiring the status trigger so its
    /// <c>CanExecuteChanged</c> re-fires on every lifecycle transition.
    /// After disposal the trigger Subject is completed/disposed, so a command
    /// built post-dispose is built without it rather than subscribing to a
    /// disposed Subject. <paramref name="selectionInputs"/> adds the selection
    /// trigger for Select and Deselect (ADR-0242).
    /// </summary>
    private RelayCommand BuildCommand(Func<bool> predicate, Action task, bool selectionInputs = false)
    {
        var builder = RelayCommand.Builder().UntrackedPredicate().Predicate(predicate).Task(task);
        if (!_triggerDisposed)
        {
            builder = builder.Triggers(_statusTrigger);
            if (selectionInputs)
                builder = builder.Triggers(_selectionTrigger);
        }
        return builder.Build();
    }

    // ── Lifecycle: CanXxx predicates ────────────────────────────────────────
    /// <inheritdoc/>
    public bool CanConstruct() =>
        !_constructPublicationPending &&
        (_status == ConstructionStatus.Destructed || _status == ConstructionStatus.Constructed);

    /// <inheritdoc/>
    public bool CanDestruct() =>
        !_constructPublicationPending &&
        (_status == ConstructionStatus.Constructed || _status == ConstructionStatus.Destructed);

    /// <inheritdoc/>
    public bool CanReconstruct() =>
        !_constructPublicationPending && _status == ConstructionStatus.Constructed;

    // ── Lifecycle: Construct and Destruct ───────────────────────────────────
    /// <summary>
    /// The statuses of one lifecycle direction (spec/02 §2.4, §2.5). Rollback is
    /// the status a failed transition returns to.
    /// </summary>
    private readonly record struct LifecycleTransition(
        string Operation,
        ConstructionStatus Transient,
        ConstructionStatus Settled,
        ConstructionStatus Rollback);

    /// <summary>An admitted transition: its queued transient publication.</summary>
    private readonly record struct Admission(LifecycleDelivery Delivery, bool ShouldDrain);

    private static readonly LifecycleTransition ConstructTransition = new(
        "construct",
        ConstructionStatus.Constructing,
        ConstructionStatus.Constructed,
        ConstructionStatus.Destructed);

    private static readonly LifecycleTransition DestructTransition = new(
        "destruct",
        ConstructionStatus.Destructing,
        ConstructionStatus.Destructed,
        ConstructionStatus.Constructed);

    // The lifecycle and selection calls are library operations while native
    // tracking is on (R5.7): refused inside an evaluation frame before they
    // change anything (R16.7), and run untracked.

    /// <inheritdoc/>
    public void Construct() => ReactiveGraph.LibraryOperation("Construct()", LibraryOperationKind.Call, this,
        static vm => vm.RunTransition(ConstructTransition, vm.RunConstructHook));

    /// <inheritdoc/>
    public void Destruct() => ReactiveGraph.LibraryOperation("Destruct()", LibraryOperationKind.Call, this,
        static vm => vm.RunTransition(DestructTransition, vm.RunDestructHook));

    /// <summary>
    /// The one body of construct and destruct, run for one direction value.
    /// Returns false for an idempotent no-op, which leaves <paramref name="waiter"/>
    /// unregistered.
    /// </summary>
    private bool RunTransition(
        LifecycleTransition transition, Action hook, TaskCompletionSource<ConstructionStatus>? waiter = null)
    {
        var construct = transition.Settled == ConstructionStatus.Constructed;
        if (AdmitTransition(transition.Operation, transition.Transient, transition.Settled, waiter) is not { } admitted)
        {
            // A construct of a constructed VM still reaches activation, which
            // activates a forwarding decorator made since (R3.8, R4.3).
            if (construct) ActivateReactive();
            return false;
        }

        PublishTransient(admitted, transition.Rollback);
        // R4.2 (a): a construct activates this VM after Constructing is
        // published and before OnConstruct, inline and in the background.
        // Activation is idempotent. A destruct stops the reactions while every
        // member is still Constructed, on this thread also for a background
        // hook (R13.2 step 3).
        if (construct) ActivateReactive();
        else StopReactions();
        if (_background)
            ScheduleBackgroundTransition(transition, hook);
        else
            RunTransitionInline(transition, hook);
        return true;
    }

    /// <summary>
    /// Admits a lifecycle call, after a transition that only publishes has
    /// ended. A transition keeps the in-flight guard while it publishes its
    /// settled status. Another thread's call waits until that transition ends,
    /// and the state it then finds decides it (spec/02 §2.4). The thread that
    /// delivers the publication never waits, nor does a call whose wait would
    /// close a wait-for cycle: the guard decides those at once.
    /// <paramref name="waiter"/> is registered with the admission, so the end
    /// of the earlier transition does not complete it.
    /// </summary>
    private Admission? AdmitTransition(
        string operation,
        ConstructionStatus transient,
        ConstructionStatus? idempotent,
        TaskCompletionSource<ConstructionStatus>? waiter)
    {
        var caller = Environment.CurrentManagedThreadId;
        var mayWait = true;
        while (true)
        {
            LifecycleSettlement settlement;
            // R9.8, R13.1 step 1: this VM's queued announcements go before its status.
            if (ReactiveGraph.NativeTracking) FlushAnnouncements();
            lock (_gate)
            {
                if (!mayWait || _settlement is null || _lifecycleDeliveryDrainerThreadId == caller ||
                    _hookAdmissionClosed || _status == ConstructionStatus.Disposed)
                {
                    var admission = AdmitTransitionLocked(operation, transient, idempotent);
                    if (admission is not null && waiter is not null) _lifecycleWaiters.Add(waiter);
                    return admission;
                }
                settlement = _settlement;
            }
            mayWait = settlement.WaitUnlessCyclic(
                settlement.OwnerThreadId, caller, _lifecycleProbes?.AfterLifecycleWaitWoken);
        }
    }

    /// <summary>
    /// Admits one lifecycle transition and queues its transient status. Caller
    /// holds <c>_gate</c>. Returns <c>null</c> for an idempotent no-op, when the VM
    /// already has the status the transition settles at. Construct and destruct
    /// pass that status; reconstruct passes <c>null</c>.
    /// </summary>
    private Admission? AdmitTransitionLocked(
        string operation,
        ConstructionStatus transient,
        ConstructionStatus? idempotent)
    {
        ThrowIfInlineDisposeCascadeLocked(operation);

        // Idempotent: already settled emits no message. A committed Constructed
        // whose publication is pending is still in flight.
        if (idempotent is { } settled && _status == settled)
        {
            if (settled == ConstructionStatus.Constructed && _constructPublicationPending)
                throw new StatusTransitionException(_status, operation);
            return null;
        }

        // Validate the transition (will throw for illegal states like Disposed).
        LifecycleTransitionValidator.Require(_status, operation);

        // Concurrency guard: cannot re-enter while in-flight.
        if (_inFlight)
            throw new StatusTransitionException(_status, operation);
        _inFlight = true;
        _transitionCount++;
        // R13.2 step 2: the publication of Destructing runs no effect.
        if (transient == ConstructionStatus.Destructing) PauseReactionsLocked();

        // Emit the transient status synchronously so subscribers observe the
        // transition starting; the hook runs on the selected scheduler.
        var delivery = QueueStatusDeliveryLocked(transient, out var shouldDrain);
        return new Admission(delivery, shouldDrain);
    }

    private void PublishTransient(Admission admission, ConstructionStatus rollback)
    {
        try
        {
            DrainAndThrow(admission.Delivery, admission.ShouldDrain);
        }
        catch (Exception error)
        {
            RestoreStatusAfterPublicationFailure(rollback);
            FailInFlight(error);
            throw;
        }
    }

    private void ScheduleBackgroundTransition(LifecycleTransition transition, Action hook)
    {
        var current = CurrentTransition();
        try
        {
            _dispatcher.Background.Schedule(Unit.Default, (_, _) =>
            {
                // Dispose() may have run between scheduling and execution.
                // Re-check the terminal state under _gate and abort if disposed
                // (spec/02 invariant 3): no hook, no marshalled emission.
                var hookLease = TryClaimLifecycleHook(transition.Transient);
                if (hookLease is null)
                {
                    ClearInFlight();
                    return Disposable.Empty;
                }

                try
                {
                    RunLifecycleHook(hook, hookLease);
                }
                catch (Exception error)
                {
                    // VMX-007: roll _status back to the prior settled state
                    // (marshalled onto the foreground per VMX-025; SetStatus
                    // re-checks Disposed under _gate) and clear the in-flight guard
                    // so a throwing background hook leaves the VM recoverable, then
                    // re-throw. C# async lifecycle waiters receive the same error
                    // only after the foreground rollback has been published (ADR-0109).
                    ScheduleForegroundLifecycle(() =>
                    {
                        try
                        {
                            SetStatus(transition.Rollback);
                        }
                        finally
                        {
                            FailInFlight(error);
                        }
                    }, transition.Rollback, error);
                    throw;
                }

                var deferred = TakeDeferredLifecycleTask();
                if (deferred is not null)
                {
                    CompleteDeferredLifecycle(deferred, transition.Settled, transition.Rollback);
                    return Disposable.Empty;
                }

                // VMX-025: marshal the terminal emission onto the foreground scheduler
                // so subscribers observe the status change on the foreground (UI)
                // thread. SetStatus re-checks Disposed under _gate, so a Dispose()
                // landing before this marshalled emission runs still aborts the
                // transition (VMX-001/054).
                // The reactions start there too, before the publication (R13.1 step 5).
                ScheduleForegroundLifecycle(() =>
                {
                    if (StartReactionsOrRollBack(transition.Settled) is { } startFailure)
                    {
                        FailInFlight(startFailure.SourceException);
                        startFailure.Throw();
                    }
                    try
                    {
                        SetStatus(transition.Settled);
                    }
                    finally
                    {
                        ClearInFlight();
                    }
                }, transition.Rollback);
                return Disposable.Empty;
            });
        }
        catch (Exception error)
        {
            if (IsInFlight(current))
            {
                RestoreStatusAfterPublicationFailure(transition.Rollback);
                FailInFlight(error);
            }
            throw;
        }
    }

    private void RunTransitionInline(LifecycleTransition transition, Action hook)
    {
        var completionDeferred = false;
        try
        {
            var hookLease = TryClaimLifecycleHook(transition.Transient);
            if (hookLease is null)
                return;
            try
            {
                RunLifecycleHook(hook, hookLease);
            }
            catch
            {
                // VMX-007: roll _status back to the prior settled state under _gate,
                // then re-throw. The VM is left recoverable instead of wedged in the
                // transient status.
                SetStatus(transition.Rollback);
                throw;
            }
            var deferred = TakeDeferredLifecycleTask();
            if (deferred is not null)
            {
                completionDeferred = true;
                CompleteDeferredLifecycle(deferred, transition.Settled, transition.Rollback);
                return;
            }
            StartReactionsOrRollBack(transition.Settled)?.Throw();
            SetStatus(transition.Settled);
        }
        finally
        {
            if (!completionDeferred)
                ClearInFlight();
        }
    }

    /// <inheritdoc/>
    public Task ConstructAsync() => ReactiveGraph.LibraryOperation("ConstructAsync()", LibraryOperationKind.Call, this,
        static vm => RunLifecycleAsync(waiter => vm.RunTransition(ConstructTransition, vm.RunConstructHook, waiter)));

    /// <summary>
    /// Runs one lifecycle operation for its async caller. The end of the
    /// transition that the operation admits completes the waiter. An operation
    /// that admits none is an idempotent no-op.
    /// </summary>
    private static Task RunLifecycleAsync(Func<TaskCompletionSource<ConstructionStatus>, bool> operation)
    {
        var waiter = NewLifecycleWaiter();
        return operation(waiter) ? waiter.Task : Task.CompletedTask;
    }

    /// <summary>Waits for an in-flight construct without ever starting one.</summary>
    private Task JoinConstructAsync()
    {
        lock (_gate)
        {
            // A container whose Constructed state is committed but not yet
            // published is still in flight (spec/06 §5.1).
            return (_status == ConstructionStatus.Constructing && _inFlight) || _constructPublicationPending
                ? RegisterLifecycleWaiter().Task
                : Task.CompletedTask;
        }
    }

    private Task ConstructOrJoinAsync()
    {
        bool constructed;
        lock (_gate)
        {
            // Fails during the inline dispose cascade, as ConstructAsync does
            // (spec/02 §7.2).
            ThrowIfInlineDisposeCascadeLocked("construct");
            constructed = _status == ConstructionStatus.Constructed && !_constructPublicationPending;
            if (!constructed && ((_status == ConstructionStatus.Constructing && _inFlight) || _constructPublicationPending))
                return RegisterLifecycleWaiter().Task;
        }
        if (constructed)
        {
            // As in Construct(): activates a forwarding decorator made since (R3.8, R4.3).
            ActivateReactive();
            return Task.CompletedTask;
        }

        _lifecycleProbes?.ConstructOrJoin?.Invoke();
        try
        {
            return ConstructAsync();
        }
        catch (StatusTransitionException)
        {
            // Another thread, such as an auto-construct add, started this
            // construct after the check above: join it (ADR-0218 rule 6).
            lock (_gate)
            {
                if (_status == ConstructionStatus.Constructed && !_constructPublicationPending)
                    return Task.CompletedTask;
                if ((_status == ConstructionStatus.Constructing && _inFlight) || _constructPublicationPending)
                    return RegisterLifecycleWaiter().Task;
            }
            throw;
        }
    }

    bool IComponentVMInternals.ConstructInFlightOrConstructed()
    {
        lock (_gate)
        {
            return _status == ConstructionStatus.Constructed ||
                (_status == ConstructionStatus.Constructing && _inFlight) ||
                _constructPublicationPending;
        }
    }

    /// <inheritdoc/>
    public Task DestructAsync() => ReactiveGraph.LibraryOperation("DestructAsync()", LibraryOperationKind.Call, this,
        static vm => RunLifecycleAsync(waiter => vm.RunTransition(DestructTransition, vm.RunDestructHook, waiter)));

    /// <summary>
    /// Joins a destruct already in flight without starting a second one
    /// (#754), or returns null when none is in flight. The check and the
    /// waiter registration are atomic under the lifecycle gate. The join
    /// completes or faults with that destruct, as its own
    /// <see cref="DestructAsync"/> caller observes it. A reconstruct in its
    /// destruct phase is joined too and settles Constructed, which the
    /// container walk reports as a child that did not reach Destructed.
    /// </summary>
    Task? IComponentVMInternals.TryJoinDestructAsync()
    {
        lock (_gate)
        {
            return _status == ConstructionStatus.Destructing && _inFlight
                ? RegisterLifecycleWaiter().Task
                : null;
        }
    }

    // ── Lifecycle: Reconstruct ──────────────────────────────────────────────
    /// <inheritdoc/>
    public void Reconstruct() => ReactiveGraph.LibraryOperation("Reconstruct()", LibraryOperationKind.Call, this,
        static vm => vm.RunReconstruct());

    private void RunReconstruct(TaskCompletionSource<ConstructionStatus>? waiter = null)
    {
        if (AdmitTransition("reconstruct", ConstructionStatus.Destructing, null, waiter) is not { } admitted)
            return;
        PublishTransient(admitted, ConstructionStatus.Constructed);
        StopReactions();

        var completionDeferred = false;
        try
        {
            var hookLease = TryClaimLifecycleHook(ConstructionStatus.Destructing);
            if (hookLease is null)
                return;
            try
            {
                RunLifecycleHook(RunDestructHook, hookLease);
            }
            catch
            {
                // VMX-007: a failed destruct phase rolls back to Constructed (the
                // state reconstruct started from) so the VM stays recoverable.
                SetStatus(ConstructionStatus.Constructed);
                throw;
            }
            var deferredDestruct = TakeDeferredLifecycleTask();
            if (deferredDestruct is not null)
            {
                completionDeferred = true;
                ContinueReconstructAfterDeferredDestruct(deferredDestruct);
                return;
            }

            completionDeferred = ContinueReconstructWithConstructPhase();
        }
        finally
        {
            if (!completionDeferred)
                ClearInFlight();
        }
    }

    /// <inheritdoc/>
    public Task ReconstructAsync() => ReactiveGraph.LibraryOperation("ReconstructAsync()", LibraryOperationKind.Call,
        this, static vm => RunLifecycleAsync(waiter =>
        {
            vm.RunReconstruct(waiter);
            return true;
        }));

    private bool ContinueReconstructWithConstructPhase()
    {
        // No construct phase starts once disposal has started, including an
        // inline dispose cascade that a Destructed subscriber started: no
        // Constructing and no hook (spec/02 §7.2, ADR-0175).
        if (!TrySetStatus(ConstructionStatus.Destructed, settles: false) || IsDisposedOrAbandoned())
            return false;
        try
        {
            if (!TrySetStatus(ConstructionStatus.Constructing))
                return false;
        }
        catch (Exception error)
        {
            RestoreStatusAfterPublicationFailure(ConstructionStatus.Destructed);
            FailInFlight(error);
            throw;
        }
        var hookLease = TryClaimLifecycleHook(ConstructionStatus.Constructing);
        if (hookLease is null)
            return false;
        try
        {
            RunLifecycleHook(RunConstructHook, hookLease);
        }
        catch
        {
            SetStatus(ConstructionStatus.Destructed);
            throw;
        }

        var deferredConstruct = TakeDeferredLifecycleTask();
        if (deferredConstruct is not null)
        {
            CompleteDeferredLifecycle(
                deferredConstruct,
                ConstructionStatus.Constructed,
                ConstructionStatus.Destructed);
            return true;
        }

        StartReactionsOrRollBack(ConstructionStatus.Constructed)?.Throw();
        SetStatus(ConstructionStatus.Constructed);
        return false;
    }

    private void ContinueReconstructAfterDeferredDestruct(Task task)
    {
        _ = task.ContinueWith(
            completed =>
            {
                try
                {
                    ScheduleForegroundLifecycle(() =>
                    {
                        if (IsDisposedOrAbandoned())
                        {
                            ObserveAbandoned(completed);
                            ClearInFlight();
                            return;
                        }

                        if (completed.Status != TaskStatus.RanToCompletion)
                        {
                            var published = true;
                            try { published = TrySetStatus(ConstructionStatus.Constructed); }
                            finally { FinishDeferredInFlight(completed, published); }
                            return;
                        }

                        try
                        {
                            if (!ContinueReconstructWithConstructPhase())
                                ClearInFlight();
                        }
                        catch (Exception error)
                        {
                            FailInFlight(error);
                        }
                    }, ConstructionStatus.Constructed, deferredCompletion: completed);
                }
                catch
                {
                    // ScheduleForegroundLifecycle has already restored state and
                    // completed/faulted the public lifecycle waiter.
                }
            },
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
    }

    // ── Lifecycle: Dispose ──────────────────────────────────────────────────

    /// <summary>
    /// Disposes every child while preserving the first failure for the parent
    /// override to rethrow after its explicit base cleanup. A failing child
    /// must not strand its siblings or parent during a LIFE-013 cascade.
    /// </summary>
    protected static ExceptionDispatchInfo? DisposeChildren(
        IEnumerable<IDisposable?> children)
    {
        ExceptionDispatchInfo? firstError = null;
        foreach (var child in children)
        {
            if (child is not null) FirstFailure.Capture(ref firstError, child.Dispose);
        }

        return firstError;
    }

    /// <inheritdoc/>
    public virtual void Dispose()
    {
        ReactiveGraph.RefuseInFrame("Dispose()");
        DisposeAtHookBoundary(cascade: null, resumed: false);
    }

    /// <summary>
    /// Disposes a container: its LIFE-013 child cascade, then this VM, at the
    /// same admitted-hook boundary as <see cref="Dispose()"/> (LIFE-015). With
    /// no foreign hook running, hook admission closes and the children are
    /// disposed before this VM publishes Disposed. A foreign disposal of a VM
    /// whose hook is admitted publishes Disposed, then waits for the hook's
    /// lease (or, when the wait would close a cycle, defers to it) before the
    /// cascade and the remaining cleanup run. The caller must hold no lock
    /// that the hook may need.
    /// </summary>
    private protected void DisposeWithChildren(IEnumerable<IDisposable?> children)
        => DisposeAtHookBoundary(() => DisposeChildren(children), resumed: false);

    /// <summary>
    /// Like <see cref="DisposeWithChildren(IEnumerable{IDisposable})"/>, but
    /// takes the child snapshot only when the cascade starts: at once with no
    /// foreign hook, or after an admitted foreign hook released its lease. A
    /// fixed aggregate takes its slot snapshot under its own lock there, so
    /// the cascade disposes the slots that a finished slot replacement
    /// committed (spec/08 §4, #1166).
    /// </summary>
    private protected void DisposeWithChildrenFrom(Func<IEnumerable<IDisposable?>> snapshot)
        => DisposeAtHookBoundary(() => DisposeChildren(snapshot()), resumed: false);

    /// <param name="cascade">The container's child cascade, if any.</param>
    /// <param name="resumed">
    /// <see langword="true"/> only for the call that publishes Disposed after
    /// this disposal already ran its cascade.
    /// </param>
    private void DisposeAtHookBoundary(Func<ExceptionDispatchInfo?>? cascade, bool resumed)
    {
        // R5.7: a disposal runs untracked.
        if (ReactiveGraph.NativeTracking && ReactiveGraph.IsTracking)
        {
            ReactiveGraph.RunOperation(null, LibraryOperationKind.Call, (Vm: this, Cascade: cascade, Resumed: resumed),
                static s => s.Vm.DisposeAtHookBoundary(s.Cascade, s.Resumed));
            return;
        }
        // R13.3 steps 1 and 2.
        if (!resumed && !BeginDisposal()) return;
        if (ReactiveGraph.NativeTracking && ReactiveGraph.HasQueuedAnnouncements && !FlushBeforeDisposed(resumed))
            return;
        ExceptionDispatchInfo? firstError = null;
        bool shouldDrain;
        LifecycleDelivery? delivery;
        LifecycleHookLease? hookLease;
        var cascadeFirst = false;
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed) return;
            // While the member cascade runs, a further disposal on any thread
            // is a no-op: the first call finishes the disposal. With no foreign
            // hook running, it disposes the members, then publishes Disposed;
            // a foreign disposal publishes Disposed first and disposes the
            // members after the hook releases its lease (spec/02 §7.1).
            if (_memberCascadeRunning && !resumed) return;

            // A pending child walk is abandoned before any child is disposed.
            AbandonChildTransitionLocked();
            // Members follow the container cascade at the same hook boundary:
            // a container's children first, then the members (LIFE-018).
            cascade = WithMemberCascadeLocked(cascade);
            hookLease = _activeHookLease;
            if (cascade is not null &&
                (hookLease is null ||
                 hookLease.OwnerThreadId == Environment.CurrentManagedThreadId))
            {
                // No foreign hook is running, and none may start while the
                // children are disposed: the cascade keeps its depth-first
                // order ahead of this VM's terminal publication.
                _hookAdmissionClosed = true;
                cascadeFirst = true;
                delivery = null;
                shouldDrain = false;
            }
            else
            {
                delivery = BeginTerminalPublicationLocked(out shouldDrain);
            }
        }
        if (cascadeFirst)
        {
            var cascadeError = cascade!();
            FirstFailure.Capture(ref cascadeError, () =>
                DisposeAtHookBoundary(cascade: null, resumed: true));
            cascadeError?.Throw();
            return;
        }

        LifecycleDelivery BeginTerminalPublicationLocked(out bool drain)
        {
            // Terminal publication is best-effort: an observer failure must not
            // prevent the remaining channels or mandatory cleanup from running.
            // R15.2: Status and IsConstructed commit before the assignment.
            var native = ReactiveGraph.NativeTracking;
            if (native) CommitStatusLocked(ConstructionStatus.Disposed);
            _status = ConstructionStatus.Disposed;
            _constructPublicationPending = false;
            var notifyTrigger = !_triggerDisposed;
            Action deliver = () =>
            {
                FirstFailure.Capture(ref firstError, () =>
                    _hub.Send(ConstructionStatusChangedMessage.Create(
                        this, Name, ConstructionStatus.Disposed)));
                FirstFailure.Capture(ref firstError, () =>
                    RaiseLocalPropertyChanged(nameof(Status)));
                FirstFailure.Capture(ref firstError, () =>
                    RaiseLocalPropertyChanged(nameof(IsConstructed)));
                if (notifyTrigger)
                    FirstFailure.Capture(ref firstError, () =>
                        _statusTrigger.OnNext(Unit.Default));
            };
            var statusDelivery = QueueLifecycleDeliveryLocked(
                native ? StatusPublication(deliver) : deliver, out drain);

            var waiterDelivery = QueueSettledLifecycleWaitersLocked(out var waiterShouldDrain);
            drain |= waiterShouldDrain;
            return waiterDelivery ?? statusDelivery;
        }

        DrainAndThrow(delivery!, shouldDrain);
        // After Disposed and before this call returns, in both disposal
        // orders: a composite clears this child as Current (spec/06 §4.3
        // rule 9, ADR-0189). It skips the clear in its own dispose cascade.
        FirstFailure.Capture(ref firstError, () => Parent?.ChildDisposed(this));
        // R11.5: a member that reaches Disposed leaves its owner's list, whoever disposed it.
        (_memberOwner as ComponentVMBase)?.RemoveDisposedMember(this);
        void FinishDisposal()
        {
            // A container reaches its child cascade only after the admitted
            // foreign hook released its lease (LIFE-013 within LIFE-015).
            if (cascade is not null)
                firstError ??= cascade();

            // Subclass cleanup hook, matching Python `_on_dispose` (base.py) and
            // TS `_onDispose` (componentVMBase.ts). Runs immediately after the
            // status reaches Disposed and *before* the status trigger is
            // completed, so a subclass override can still publish a final
            // status value or touch hub-published subjects during cleanup.
            FirstFailure.Capture(ref firstError, OnDispose);
            // R13.3 step 7.
            ReleaseReactiveGraph();
            FirstFailure.Capture(ref firstError, DisposeOwnedResources);

            // Admit trigger teardown under _gate, then invoke Subject observers in
            // lifecycle-delivery order outside it. The terminal OnNext admitted
            // above therefore always precedes OnCompleted, including re-entrant
            // disposal while another lifecycle notification is being drained.
            lock (_gate)
            {
                if (!_triggerDisposed)
                {
                    _triggerDisposed = true;
                    delivery = QueueLifecycleDeliveryLocked(() =>
                    {
                        FirstFailure.Capture(ref firstError, _statusTrigger.OnCompleted);
                        FirstFailure.Capture(ref firstError, _statusTrigger.Dispose);
                        // Completed, never disposed (ADR-0242): see RaiseSelectionInputsChanged.
                        FirstFailure.Capture(ref firstError, _selectionTrigger.OnCompleted);
                    }, out shouldDrain);
                }
                else
                {
                    shouldDrain = false;
                    delivery = null;
                }
            }
            if (delivery is not null)
                DrainAndThrow(delivery, shouldDrain);

            foreach (var command in new IDisposable?[]
                     {
                         _selectCommand as IDisposable,
                         _deselectCommand as IDisposable,
                         _selectNextCommand as IDisposable,
                         _selectPreviousCommand as IDisposable,
                         _reconstructCommand as IDisposable,
                     })
            {
                if (command is not null)
                    FirstFailure.Capture(ref firstError, command.Dispose);
            }

            firstError?.Throw();
        }

        if (hookLease is not null &&
            hookLease.OwnerThreadId != Environment.CurrentManagedThreadId)
        {
            // The wait is an edge to the hook's thread in the shared graph, so
            // a cycle through a hub, membership, ownership or other lifecycle
            // wait is refused too (#1156). A refused wait defers terminal
            // cleanup to the hook's completion (ADR-0126).
            if (!hookLease.WaitUnlessCyclic(
                    hookLease.OwnerThreadId,
                    Environment.CurrentManagedThreadId,
                    _lifecycleProbes?.AfterLifecycleWaitWoken))
            {
                lock (_gate)
                {
                    if (ReferenceEquals(_activeHookLease, hookLease))
                    {
                        hookLease.DeferredDisposal = FinishDisposal;
                        return;
                    }
                }
            }
        }
        FinishDisposal();
    }

    /// <summary>
    /// R9.5: delivers this VM's queued announcements before it publishes
    /// Disposed, while it can still announce. Hook admission closes first, as
    /// for an inline dispose cascade, so an observer that the flush runs starts
    /// no lifecycle transition (spec/02 §7.2). Returns false when this call is
    /// a no-op, as the terminal checks below decide.
    /// </summary>
    private bool FlushBeforeDisposed(bool resumed)
    {
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed || (_memberCascadeRunning && !resumed)) return false;
            AbandonChildTransitionLocked();
            _hookAdmissionClosed = true;
        }
        FlushAnnouncements();
        return true;
    }

    /// <summary>
    /// Takes the registered members and appends their disposal to
    /// <paramref name="cascade"/>. Returns <paramref name="cascade"/> unchanged
    /// when no member is registered.
    /// </summary>
    private Func<ExceptionDispatchInfo?>? WithMemberCascadeLocked(Func<ExceptionDispatchInfo?>? cascade)
    {
        _membersTaken = true;
        if (_members.Count == 0) return cascade;
        IComponentVM[] members = [.. _members];
        _members.Clear();
        _lifecycleMembers = null;
        foreach (var member in members)
            if (ReferenceEquals(member.GetMemberOwner(), this)) member.SetMemberOwner(null);
        // Set before the first child or member is disposed. It is never
        // cleared: once this disposal publishes Disposed, every later call
        // returns at the terminal check anyway.
        _memberCascadeRunning = true;
        return () =>
        {
            var firstError = cascade?.Invoke();
            var memberError = DisposeChildren(members);
            return firstError ?? memberError;
        };
    }

    // ── Selection predicates ────────────────────────────────────────────────
    /// <inheritdoc/>
    public bool CanSelect() =>
        Parent is not null &&
        Parent.SupportsChildSelection &&
        !ReferenceEquals(Parent.CurrentChild, this) &&
        _status == ConstructionStatus.Constructed;

    /// <inheritdoc/>
    public void Select() => ReactiveGraph.LibraryOperation("Select()", LibraryOperationKind.Call, this, static vm =>
    {
        // A disposed VM's selection calls are silent no-ops (spec/02 §3).
        if (vm._status == ConstructionStatus.Disposed) return;
        vm.Parent?.SelectChild(vm);
    });

    /// <inheritdoc/>
    public bool CanDeselect() =>
        _status != ConstructionStatus.Disposed &&
        Parent is not null &&
        ReferenceEquals(Parent.CurrentChild, this);

    /// <inheritdoc/>
    public void Deselect() => ReactiveGraph.LibraryOperation("Deselect()", LibraryOperationKind.Call, this, static vm =>
    {
        if (vm._status == ConstructionStatus.Disposed) return;
        vm.Parent?.DeselectChild(vm);
    });

    private bool CanSelectNext() => false; // requires parent enumeration
    private void SelectNext() { }

    private bool CanSelectPrevious() => false; // requires parent enumeration
    private void SelectPrevious() { }

    // ── Helpers ─────────────────────────────────────────────────────────────

    /// <summary>
    /// Reads the terminal-state flag under <see cref="_gate"/> so a background
    /// completion observes a concurrently in-progress <see cref="Dispose()"/> and
    /// aborts its transition rather than resurrecting the VM (spec/11-threading.md §4).
    /// </summary>
    protected bool IsDisposed()
    {
        lock (_gate)
        {
            return _status == ConstructionStatus.Disposed;
        }
    }

    /// <summary>
    /// Refuses a lifecycle call that starts during the inline dispose cascade
    /// with the error that the same call raises on a Disposed VM. It runs
    /// before the idempotent no-op, the legality check and the
    /// concurrent-operation check, so the call publishes nothing and admits no
    /// hook (spec/02 §7.2, ADR-0175). The Can* predicates still read Status.
    /// </summary>
    private void ThrowIfInlineDisposeCascadeLocked(string operation)
    {
        if (_hookAdmissionClosed)
            throw new StatusTransitionException(ConstructionStatus.Disposed, operation);
    }

    private LifecycleHookLease? TryClaimLifecycleHook(ConstructionStatus expectedStatus)
    {
        lock (_gate)
        {
            if (_status != expectedStatus || _activeHookLease is not null || _hookAdmissionClosed)
                return null;
            return _activeHookLease = new LifecycleHookLease();
        }
    }

    /// <summary>
    /// Releases the hook's lease, then runs a terminal cleanup that a wait
    /// cycle deferred to it. Returns the cleanup's first failure, which the
    /// hook's lifecycle call reports (ADR-0200).
    /// </summary>
    private ExceptionDispatchInfo? FinishLifecycleHook(LifecycleHookLease lease)
    {
        Action? deferredDisposal;
        lock (_gate)
        {
            if (ReferenceEquals(_activeHookLease, lease))
                _activeHookLease = null;
            deferredDisposal = lease.DeferredDisposal;
            lease.DeferredDisposal = null;
        }
        // The lease's waits leave the graph before its waiters wake.
        lease.Finish();
        if (deferredDisposal is null) return null;
        // The cycle-broken Dispose call returned normally, so this call is the
        // only one left to receive the cleanup's failure.
        try
        {
            deferredDisposal();
            return null;
        }
        catch (Exception error)
        {
            return ExceptionDispatchInfo.Capture(error);
        }
    }

    /// <summary>
    /// Ends the transition: clears the guard, completes its waiters, then
    /// wakes the calls that wait for the end (see <see cref="AdmitTransition"/>).
    /// </summary>
    private void ClearInFlight()
    {
        bool shouldDrain;
        LifecycleDelivery? delivery;
        LifecycleSettlement? settlement;
        lock (_gate)
        {
            settlement = ClearGuardLocked();
            delivery = QueueSettledLifecycleWaitersLocked(out shouldDrain);
        }
        FinishTransition(settlement, delivery, shouldDrain);
    }

    private LifecycleSettlement? ClearGuardLocked()
    {
        var settlement = _settlement;
        _settlement = null;
        _inFlight = false;
        return settlement;
    }

    /// <summary>
    /// Completes the waiters of an ended transition, then wakes the blocked
    /// calls. This thread wakes them itself: a wake queued for another drainer
    /// could wait for a thread that one of those calls blocks.
    /// </summary>
    private void FinishTransition(LifecycleSettlement? settlement, LifecycleDelivery? delivery, bool shouldDrain)
    {
        try
        {
            if (delivery is not null) DrainAndThrow(delivery, shouldDrain);
        }
        finally
        {
            settlement?.Finish();
        }
    }

    private void FailInFlight(Exception error) =>
        SettleInFlight(waiter => waiter.TrySetException(error));

    /// <summary>Ends the transition, and settles its waiters with <paramref name="settle"/>.</summary>
    private void SettleInFlight(Action<TaskCompletionSource<ConstructionStatus>> settle)
    {
        bool shouldDrain;
        LifecycleDelivery delivery;
        LifecycleSettlement? settlement;
        lock (_gate)
        {
            settlement = ClearGuardLocked();
            var waiters = _lifecycleWaiters.ToArray();
            _lifecycleWaiters.Clear();
            delivery = QueueLifecycleDeliveryLocked(() =>
            {
                foreach (var waiter in waiters)
                    settle(waiter);
            }, out shouldDrain);
        }
        FinishTransition(settlement, delivery, shouldDrain);
    }

    private void FinishInFlightFrom(Task completed)
    {
        if (completed.IsCanceled)
        {
            SettleInFlight(static waiter => waiter.TrySetCanceled());
            return;
        }

        if (completed.Exception is { } failure)
        {
            FailInFlight(failure.InnerException ?? failure);
            return;
        }

        ClearInFlight();
    }

    private Task? TakeDeferredLifecycleTask()
    {
        lock (_gate)
        {
            var task = _deferredLifecycleTask;
            _deferredLifecycleTask = null;
            return task;
        }
    }

    private void CompleteDeferredLifecycle(
        Task task,
        ConstructionStatus successStatus,
        ConstructionStatus rollbackStatus)
    {
        _ = task.ContinueWith(
            completed =>
            {
                try
                {
                    ScheduleForegroundLifecycle(() =>
                    {
                        if (completed.Status == TaskStatus.RanToCompletion &&
                            StartReactionsOrRollBack(successStatus) is { } startFailure)
                        {
                            FailInFlight(startFailure.SourceException);
                            return;
                        }
                        var published = true;
                        try
                        {
                            published = TrySetStatus(completed.Status == TaskStatus.RanToCompletion
                                ? successStatus
                                : rollbackStatus);
                        }
                        finally
                        {
                            FinishDeferredInFlight(completed, published);
                        }
                    }, rollbackStatus, deferredCompletion: completed);
                }
                catch
                {
                    // ScheduleForegroundLifecycle has already restored state and
                    // completed/faulted the public lifecycle waiter.
                }
            },
            CancellationToken.None,
            TaskContinuationOptions.ExecuteSynchronously,
            TaskScheduler.Default);
    }

    private static TaskCompletionSource<ConstructionStatus> NewLifecycleWaiter() =>
        new(TaskCreationOptions.RunContinuationsAsynchronously);

    private TaskCompletionSource<ConstructionStatus> RegisterLifecycleWaiter()
    {
        var waiter = NewLifecycleWaiter();
        lock (_gate)
        {
            _lifecycleWaiters.Add(waiter);
        }
        return waiter;
    }

    private LifecycleDelivery? QueueSettledLifecycleWaitersLocked(
        out bool shouldDrain)
    {
        shouldDrain = false;
        if (!IsSettled(_status) || _lifecycleWaiters.Count == 0) return null;

        var settled = _status;
        var waiters = _lifecycleWaiters.ToArray();
        _lifecycleWaiters.Clear();
        return QueueLifecycleDeliveryLocked(() =>
        {
            foreach (var waiter in waiters)
                waiter.TrySetResult(settled);
        }, out shouldDrain);
    }

    private static bool IsSettled(ConstructionStatus status) =>
        status is ConstructionStatus.Constructed or
            ConstructionStatus.Destructed or
            ConstructionStatus.Disposed;

    /// <summary>
    /// Commits a transition's status unless disposal has started; see
    /// <see cref="TrySetStatus"/>.
    /// </summary>
    private void SetStatus(ConstructionStatus newStatus) => _ = TrySetStatus(newStatus);

    /// <summary>
    /// Commits and publishes a transition's status unless disposal has started.
    /// Every lifecycle commit after a transition's start publication goes
    /// through here: the settled status, the rollback after a failure, the
    /// restore after a failed publication, a commit queued on the foreground,
    /// a deferred walk's completion, and the construct phase of
    /// <see cref="Reconstruct"/>. Disposal sets the abandonment flag at entry,
    /// before an inline dispose cascade disposes the first child or member, so
    /// once the cascade has started the VM's next and last status is Disposed
    /// (spec/02 §7.2, ADR-0175), and an abandoned deferred walk publishes
    /// nothing before Disposed (#755). Returns false when the status was
    /// dropped; the decision is made under <c>_gate</c>, together with the
    /// publication. A settled status ends the transition, unless
    /// <paramref name="settles"/> is false: another thread's lifecycle call
    /// then waits until the caller clears the in-flight guard.
    /// </summary>
    private bool TrySetStatus(ConstructionStatus newStatus, bool settles = true)
    {
        LifecycleDelivery delivery;
        bool shouldDrain;
        // R13.1 step 5: a construct that rolls back stops the reactions that it started.
        if (newStatus == ConstructionStatus.Destructed) StopReactions();
        if (ReactiveGraph.NativeTracking) FlushAnnouncements();
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed || _childTransitionAbandoned) return false;
            if (settles && IsSettled(newStatus)) _settlement = new LifecycleSettlement();
            delivery = QueueStatusDeliveryLocked(newStatus, out shouldDrain);
        }
        _lifecycleProbes?.AfterStatusCommitted?.Invoke();
        DrainAndThrow(delivery, shouldDrain);
        return true;
    }

    /// <summary>
    /// Runs <paramref name="assign"/> under <c>_gate</c> unless disposal has
    /// started, and returns whether it ran. A fixed aggregate commits its new
    /// slots here, so a disposal on another thread cannot publish Disposed
    /// between the terminal check and the slot assignment: no slot is
    /// committed to a disposed aggregate (spec/08 §4, #1166). The check also
    /// covers an inline dispose cascade that already took its slot snapshot.
    /// <paramref name="assign"/> must only write fields.
    /// </summary>
    internal bool CommitUnlessDisposing(Action assign)
    {
        _lifecycleProbes?.BeforeCommitUnlessDisposing?.Invoke();
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed || _childTransitionAbandoned) return false;
            assign();
            return true;
        }
    }

    private bool IsDisposedOrAbandoned()
    {
        lock (_gate)
        {
            return _status == ConstructionStatus.Disposed || _childTransitionAbandoned;
        }
    }

    /// <summary>
    /// Releases the in-flight guard after a deferred walk settles. A published
    /// status settles the waiters from the walk's outcome. A dropped status
    /// (disposal started) only clears the guard: Dispose completes the waiters
    /// on Disposed, so an abandoned walk's failure never reaches them (#755).
    /// </summary>
    private void FinishDeferredInFlight(Task completed, bool published)
    {
        if (published)
        {
            FinishInFlightFrom(completed);
            return;
        }
        ObserveAbandoned(completed);
        ClearInFlight();
    }

    /// <summary>Observes an abandoned walk's fault so it is never unobserved (ADR-0109).</summary>
    private static void ObserveAbandoned(Task completed) => _ = completed.Exception;

    private void RestoreStatusAfterPublicationFailure(ConstructionStatus status)
    {
        // The guard stays set until FailInFlight, so the restore settles nothing.
        try { _ = TrySetStatus(status, settles: false); }
        catch { /* The original transition publication failure remains primary. */ }
    }

    private void ScheduleForegroundLifecycle(
        Action action,
        ConstructionStatus rollback,
        Exception? primaryFailure = null,
        Task? deferredCompletion = null)
    {
        var current = CurrentTransition();
        try
        {
            _dispatcher.Foreground.Schedule(Unit.Default, (_, _) =>
            {
                action();
                return Disposable.Empty;
            });
        }
        catch (Exception schedulingFailure)
        {
            if (deferredCompletion is not null && IsDisposedOrAbandoned())
            {
                // An abandoned walk restores no status; Dispose completes the
                // waiters on Disposed (#755).
                ObserveAbandoned(deferredCompletion);
                ClearInFlight();
            }
            else if (IsInFlight(current))
            {
                RestoreStatusAfterPublicationFailure(rollback);
                if (deferredCompletion is not null &&
                    deferredCompletion.Status != TaskStatus.RanToCompletion)
                    FinishInFlightFrom(deferredCompletion);
                else
                    FailInFlight(primaryFailure ?? schedulingFailure);
            }
            if (primaryFailure is not null)
                throw new AggregateException(primaryFailure, schedulingFailure);
            throw;
        }
    }

    private int CurrentTransition()
    {
        lock (_gate) return _transitionCount;
    }

    /// <summary>
    /// Whether <paramref name="transition"/> is still in flight. A scheduler
    /// that runs its work inline can end it, and wake a call that starts the
    /// next one, before the schedule call throws.
    /// </summary>
    private bool IsInFlight(int transition)
    {
        lock (_gate) return _inFlight && _transitionCount == transition;
    }

    /// <summary>
    /// Test-only: whether a transition is still in flight, for example a
    /// container whose Constructed state is committed but not yet published.
    /// </summary>
    internal bool HasInFlightLifecycleForTesting
    {
        get { lock (_gate) return _inFlight; }
    }

    /// <summary>
    /// Test-only: the number of callers that wait for this VM's current
    /// transition, for example a container walk that joined it.
    /// </summary>
    internal int LifecycleWaiterCountForTesting
    {
        get { lock (_gate) return _lifecycleWaiters.Count; }
    }

    // Null in production; the first probe set creates the holder (#1934).
    private LifecycleProbes? _lifecycleProbes;

    /// <summary>
    /// Test-only: runs on the hook's thread after a construct or destruct hook
    /// released its lease and before the transition commits its status, so a
    /// test can start a disposal in that window (#1167).
    /// </summary>
    internal Action? AfterHookLeaseReleasedForTesting
    {
        get => _lifecycleProbes?.AfterHookLeaseReleased;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.AfterHookLeaseReleased = value;
    }

    /// <summary>
    /// Test-only: runs in a container walk's construct of this child after
    /// its join check found no construct in flight and before it starts one,
    /// so a test can start the child on another thread in that window (#1370).
    /// </summary>
    internal Action? ConstructOrJoinProbeForTesting
    {
        get => _lifecycleProbes?.ConstructOrJoin;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.ConstructOrJoin = value;
    }

    /// <summary>
    /// Test-only: runs in a container walk's destruct of this child after its
    /// join check found no destruct in flight and before it starts one, so a
    /// test can start the child's destruct in that window (#1375).
    /// </summary>
    internal Action? DestructOrJoinProbeForTesting
    {
        get => _lifecycleProbes?.DestructOrJoin;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.DestructOrJoin = value;
    }

    /// <summary>
    /// Test-only: runs on a thread whose wait for one of this VM's lifecycle
    /// deliveries or hook leases has ended, before that thread removes its own
    /// wait edge, so a test can hold it in the window between the owner's
    /// release and the waiter's cleanup (#1183).
    /// </summary>
    internal Action? AfterLifecycleWaitWokenForTesting
    {
        get => _lifecycleProbes?.AfterLifecycleWaitWoken;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.AfterLifecycleWaitWoken = value;
    }

    /// <summary>
    /// Test-only: runs on the committing thread after a status is committed and
    /// before that thread delivers it or waits for its delivery, so a test can
    /// let another drainer deliver the status first.
    /// </summary>
    internal Action? AfterStatusCommittedForTesting
    {
        get => _lifecycleProbes?.AfterStatusCommitted;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.AfterStatusCommitted = value;
    }

    /// <summary>
    /// Test-only: runs on the committing thread just before
    /// <see cref="CommitUnlessDisposing"/> takes <c>_gate</c>, so a test can
    /// publish Disposed from another thread in that window.
    /// </summary>
    internal Action? BeforeCommitUnlessDisposingForTesting
    {
        get => _lifecycleProbes?.BeforeCommitUnlessDisposing;
        set => LazyInitializer.EnsureInitialized(ref _lifecycleProbes)!.BeforeCommitUnlessDisposing = value;
    }

    private LifecycleDelivery QueueStatusDeliveryLocked(
        ConstructionStatus newStatus,
        out bool shouldDrain)
    {
        // R15.2: the commit comes before the assignment, under the gate, as a
        // mark only. A status that the commit step assigned already commits
        // nothing more.
        var native = ReactiveGraph.NativeTracking;
        var previous = _status;
        if (native) CommitStatusLocked(newStatus);
        _status = newStatus;
        // The publication starts: a committed Constructed is no longer pending,
        // so subscribers observe a completed transition.
        _constructPublicationPending = false;
        // A new construct has a new member walk (R11.4).
        if (newStatus == ConstructionStatus.Constructing) _memberWalkOver = false;
        var message = ConstructionStatusChangedMessage.Create(this, Name, newStatus);
        var notifyTrigger = !_triggerDisposed;
        Action deliver = () =>
        {
            _hub.Send(message);

            // Status and IsConstructed are computed/read-only, so they raise INPC only;
            // no PropertyChangedMessage on the hub (spec 03-messages.md restricts hub
            // PropertyChangedMessage to setter-assigned properties).
            RaiseLocalPropertyChanged(nameof(Status));
            RaiseLocalPropertyChanged(nameof(IsConstructed));

            if (notifyTrigger)
                _statusTrigger.OnNext(Unit.Default);
        };
        var publish = native ? StatusPublication(deliver) : deliver;
        return QueueLifecycleDeliveryLocked(() =>
        {
            try
            {
                publish();
            }
            finally
            {
                FollowStatus(previous, newStatus);
            }
        }, out shouldDrain);
    }

    private LifecycleDelivery QueueLifecycleDeliveryLocked(
        Action action,
        out bool shouldDrain)
    {
        var delivery = new LifecycleDelivery(action);
        _lifecycleDeliveries.Enqueue(delivery);
        shouldDrain = !_lifecycleDeliveryDraining;
        if (shouldDrain)
        {
            _lifecycleDeliveryDraining = true;
            _lifecycleDeliveryDrainerThreadId = Environment.CurrentManagedThreadId;
        }
        return delivery;
    }

    private void DrainAndThrow(LifecycleDelivery delivery, bool shouldDrain)
    {
        if (shouldDrain)
        {
            DrainIfOwner(true);
        }
        else
        {
            AwaitLifecycleDeliveryUnlessCyclic(delivery);
        }
        if (delivery.Completed.IsSet)
            delivery.Failure?.Throw();
    }

    private void DrainIfOwner(bool shouldDrain)
    {
        if (!shouldDrain) return;

        while (true)
        {
            LifecycleDelivery delivery;
            lock (_gate)
            {
                if (_lifecycleDeliveries.Count == 0)
                {
                    _lifecycleDeliveryDraining = false;
                    _lifecycleDeliveryDrainerThreadId = 0;
                    return;
                }
                delivery = _lifecycleDeliveries.Dequeue();
            }

            try
            {
                delivery.Action();
            }
            catch (Exception error)
            {
                delivery.Failure = ExceptionDispatchInfo.Capture(error);
            }
            finally
            {
                // The delivery's waits leave the graph before its waiters wake.
                delivery.Finish();
            }
        }
    }

    // Waits for the drainer to deliver a queued delivery, unless the wait
    // would close a live wait-for cycle in the shared graph; the delivery then
    // stays queued for that drainer (spec/02 §2.4, ADR-0117). The drainer never
    // hands its queue to another thread: it drains until the queue is empty.
    // So the drainer read here, while the delivery is unfinished, is the
    // thread that delivers it.
    private void AwaitLifecycleDeliveryUnlessCyclic(LifecycleDelivery delivery)
    {
        if (delivery.Completed.IsSet) return;
        var caller = Environment.CurrentManagedThreadId;
        int owner;
        lock (_gate) owner = _lifecycleDeliveryDrainerThreadId;
        if (owner == 0 || owner == caller) return;
        _ = delivery.WaitUnlessCyclic(owner, caller, _lifecycleProbes?.AfterLifecycleWaitWoken);
    }

    /// <summary>
    /// Publishes one hub message followed by one local <see cref="PropertyChanged"/>
    /// event for an already-assigned, equality-gated property.
    /// </summary>
    protected void NotifyPropertyChanged(string propertyName)
    {
        ReactiveDiagnostics.NoteSend(this, propertyName);
        if (ReactiveGraph.TracksSends) NotifyTracked(this, propertyName, commit: true);
        else DeliverNotification(propertyName);
    }

    /// <summary>
    /// The helper for a native node that the library committed where it stored
    /// the new value (R15.2): it commits nothing more.
    /// </summary>
    internal void NotifyCommitted(string propertyName)
    {
        if (ReactiveGraph.NativeTracking) NotifyTracked(this, propertyName, commit: false);
        else DeliverNotification(propertyName);
    }

    /// <summary>
    /// A helper call that the graph did not make (R9.8, R15.2): this VM's
    /// queued announcements go first, and the pair is delivered as a library
    /// publication; see <see cref="PublishSend"/>.
    /// </summary>
    private void NotifyTracked(IComponentVM source, string propertyName, bool commit)
    {
        if (IsDisposed()) return;
        // The flush can dispose this VM, so the pair checks again.
        PublishSend(source, propertyName, commit, static s => s.Vm.DeliverNotification(s.Name));
    }

    /// <summary>R16.7: a library publication inside an evaluation frame goes to the stream-fed route.</summary>
    private void ReportPublicationInFrame(string propertyName)
    {
        if (ReactiveGraph.InEvaluation)
            ReactiveGraph.DiscardStreamFed(new ReactiveWriteException(
                $"A library publication of {((INodeOwner)this).Label}.{propertyName} inside an evaluation frame commits no native node"));
    }

    /// <summary>
    /// The helper pair: one hub message, then one local event (spec 05 §2.3).
    /// The graph's own announcement calls it directly (R8.3).
    /// </summary>
    private void DeliverNotification(string propertyName)
    {
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed) return;
        }

        // External observers run outside the lifecycle gate. Once admitted by
        // the terminal-state check, both channels complete even when a hub
        // observer disposes this VM re-entrantly.
        // The static lambdas read their state from a value tuple, so a change
        // allocates no closure and no delegate (#2501).
        ExceptionDispatchInfo? firstError = null;
        FirstFailure.Capture(
            ref firstError,
            (Vm: this, Name: propertyName),
            static s => s.Vm._hub.Send(
                PropertyChangedMessage<IComponentVM>.Create(s.Vm, s.Vm.Name, s.Name)));
        FirstFailure.Capture(
            ref firstError,
            (Vm: this, Name: propertyName),
            static s => s.Vm.RaiseLocalPropertyChanged(s.Name));
        firstError?.Throw();
    }

    /// <summary>
    /// Raises only the local <see cref="PropertyChanged"/> event. A call that
    /// begins after disposal is a no-op, as for <see cref="NotifyPropertyChanged"/>
    /// (spec 05 §2.3, ADR-0223).
    /// </summary>
    protected void RaisePropertyChanged(string propertyName) => RaisePropertyChangedForAlias(this, propertyName);

    /// <summary>
    /// Raises the local event without the disposal check. Lifecycle publication
    /// and admitted <see cref="NotifyPropertyChanged"/> calls use it, so the
    /// terminal <c>Status</c> change and a re-entrantly disposed helper call
    /// still reach local observers.
    /// </summary>
    private void RaiseLocalPropertyChanged(string propertyName)
        => _propertyChanged?.Invoke(this, new PropertyChangedEventArgs(propertyName));

    /// <summary>Registers a disposable for terminal VM cleanup and returns it.</summary>
    protected T Own<T>(T resource) where T : IDisposable
    {
        bool disposeNow;
        lock (_gate)
        {
            disposeNow = _status == ConstructionStatus.Disposed;
            if (!disposeNow)
                _ownedResources.Add(resource);
        }
        if (disposeNow)
            TryDispose(resource);
        return resource;
    }

    /// <summary>Registers a cleanup action for terminal VM cleanup.</summary>
    protected IDisposable Own(Action cleanup) => Own(Disposable.Create(cleanup));

    /// <summary>
    /// Registers a member view-model that this VM disposes in its
    /// <see cref="Dispose()"/> (spec/02 §7.1, ADR-0162), and returns it for
    /// inline field assignment:
    /// <code>
    /// _chart = OwnMember(new ChartVM(hub, dispatcher));
    /// </code>
    /// <see cref="Dispose()"/> disposes the members in registration order, after a
    /// container's own children, so the cascade stays depth-first. With no
    /// construct or destruct hook of this VM running on another thread, every
    /// member reaches <see cref="ConstructionStatus.Disposed"/> before this VM
    /// publishes <see cref="ConstructionStatus.Disposed"/>. For a foreign
    /// disposal, this VM publishes <see cref="ConstructionStatus.Disposed"/>
    /// first, waits for the hook or defers to its completion (ADR-0126), and
    /// then disposes the members before <see cref="OnDispose"/> (LIFE-015,
    /// ADR-0179). Every member is attempted. The first failure is rethrown
    /// after this VM's mandatory teardown. While the members are disposed, a
    /// further <see cref="Dispose()"/> on any thread returns at once and does
    /// nothing; the first call finishes the disposal.
    /// A member registered after this VM's disposal started is disposed at once,
    /// and a failure from that disposal is thrown from this call.
    /// A member is not a container child: registration sets no parent link and
    /// does not construct it. Use
    /// <see cref="TransitionChildrenAsync(IEnumerable{IComponentVM}, bool, Action?)"/>
    /// to construct and destruct members. The member records this VM as its
    /// owner until this VM takes its members for disposal, or the member reaches
    /// <see cref="ConstructionStatus.Disposed"/> and leaves the list. Registering
    /// it again from this VM keeps one registration (ADR-0403).
    /// </summary>
    /// <typeparam name="T">The member's type.</typeparam>
    /// <param name="member">The member view-model.</param>
    /// <returns><paramref name="member"/>.</returns>
    /// <exception cref="ArgumentNullException"><paramref name="member"/> is null.</exception>
    /// <exception cref="InvalidOperationException">
    /// <paramref name="member"/> is this VM or a forwarding decorator of it, or an
    /// owner above this VM; or <paramref name="member"/> has a composite, group
    /// or aggregate parent, or another VM registered it. Nothing is registered.
    /// </exception>
    protected T OwnMember<T>(T member) where T : IComponentVM
    {
        ThrowHelper.ThrowIfNull(member, nameof(member));
        if (ReferenceEquals(member.GetOwnershipIdentity(), this))
            throw new InvalidOperationException($"View-model '{Name}' cannot own itself as a member.");
        if (WouldCloseOwnerCycle(member.GetOwnershipIdentity()))
            throw new InvalidOperationException(
                $"View-model '{Name}' cannot own '{member.Name}' as a member: ownership cycle.");
        if (ReferenceEquals(member.GetMemberOwner(), this)) return member;
        if (member.GetParent() is not null || !TryAddMember(member, lifecycle: false, out var disposeNow))
            throw new InvalidOperationException($"Cannot own '{member.Name}' as a member: it already has an owner.");
        if (disposeNow)
            member.Dispose();
        return member;
    }

    /// <summary>Registers a resource for a forwarding decorator of this VM (ADR-0151).</summary>
    internal T OwnForAlias<T>(T resource) where T : IDisposable => Own(resource);

    /// <summary>Runs <see cref="NotifyPropertyChanged"/> for <paramref name="decorator"/>, a forwarding decorator of this VM (#1352).</summary>
    internal void NotifyPropertyChangedForAlias(IComponentVM decorator, string propertyName)
    {
        ReactiveDiagnostics.NoteSend(decorator, propertyName);
        if (ReactiveGraph.TracksSends) NotifyTracked(decorator, propertyName, commit: true);
        else DeliverNotification(propertyName);
    }

    /// <summary>The graph's announcement of a name that <paramref name="decorator"/> registered (R3.8, R8.3): no direct send (R9.8).</summary>
    internal void AnnounceForAlias(IComponentVM decorator, string propertyName) => Announce(decorator, propertyName);

    /// <summary>
    /// Runs <see cref="RaisePropertyChanged"/> for <paramref name="source"/>:
    /// this VM, or a forwarding decorator of it (#1352).
    /// </summary>
    internal void RaisePropertyChangedForAlias(IComponentVM source, string propertyName)
    {
        lock (_gate)
        {
            if (_status == ConstructionStatus.Disposed) return;
        }

        ReactiveDiagnostics.NoteSend(source, propertyName);
        if (!ReactiveGraph.TracksSends)
        {
            RaiseLocalPropertyChanged(propertyName);
            return;
        }
        // R9.8, R15.2, R16.7: as for the helper. The flush can dispose this VM.
        PublishSend(source, propertyName, commit: true, static s =>
        {
            if (!s.Vm.IsDisposed()) s.Vm.RaiseLocalPropertyChanged(s.Name);
        });
    }

    private void DisposeOwnedResources()
    {
        IDisposable[] resources;
        lock (_gate)
        {
            resources = [.. _ownedResources];
            _ownedResources.Clear();
        }
        for (var index = resources.Length - 1; index >= 0; index--)
            TryDispose(resources[index]);
    }

    private static void TryDispose(IDisposable resource)
    {
        try
        {
            resource.Dispose();
        }
        catch
        {
            // Terminal cleanup is best-effort; one failure must not block the rest.
        }
    }
}
