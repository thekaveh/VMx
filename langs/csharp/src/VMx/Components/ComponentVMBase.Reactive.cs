using VMx.Lifecycle;
using VMx.Reactive;
using VMx.Services;

namespace VMx.Components;

// Registered reactive state on the view-model (proposal phase 2, internal):
// the owner of its nodes (R3, R19.11), the registration helpers (§4.3), the
// activation triggers (R4.2) and the start of the disposal (R13.3 step 1). A
// view-model that registers nothing allocates nothing here.
public abstract partial class ComponentVMBase : IReactiveHost
{
    private const int ReactiveActivatedFlag = 1;
    private const int ReactiveDisposalStartedFlag = 2;

    // Activated (R4) and disposal started (R13.3 step 1); each set once, never cleared.
    private int _reactiveFlags;

    // The registrations, made at the first one.
    private ReactiveRegistry? _reactiveRegistry;

    // ── The owner of the view-model's nodes (R3, R19.11) ────────────────────

    /// <summary>True once this view-model published Disposed (R5.6, R6.2, R9.5).</summary>
    bool INodeOwner.Disposing => _status == ConstructionStatus.Disposed;

    /// <summary><c>Class(name)</c>, which names the view-model's nodes and entries (R9.6).</summary>
    string INodeOwner.Label => ReactiveRegistration.LabelOf(this, Name);

    /// <summary>
    /// The switch of the hub (R19.11; the owner decision of 2026-12-13 to
    /// follow the hub): a <see cref="MessageHub"/> reports its own; any other
    /// hub takes the <c>DEBUG</c> build default.
    /// <see cref="ReactiveGraph.DevelopmentDiagnostics"/> overrides it (R19.13).
    /// </summary>
    bool INodeOwner.DevelopmentDiagnostics
        => _hub is MessageHub hub ? hub.DevelopmentDiagnostics : ReactiveGraph.DebugDefault;

    object INodeOwner.Target => this;

    // ── The host of the registrations (R3, R4) ──────────────────────────────

    ReactiveRegistry? IReactiveHost.Registry => Volatile.Read(ref _reactiveRegistry);

    bool IReactiveHost.IsActivated => IsReactiveActivated;

    bool IReactiveHost.DisposalStarted => HasReactiveFlag(ReactiveDisposalStartedFlag);

    ReactiveRegistry IReactiveHost.EnsureRegistry()
        => Volatile.Read(ref _reactiveRegistry)
            ?? Interlocked.CompareExchange(ref _reactiveRegistry, new ReactiveRegistry(), null)
            ?? _reactiveRegistry!;

    bool IReactiveHost.TryMarkActivated()
    {
        var flags = Volatile.Read(ref _reactiveFlags);
        while ((flags & (ReactiveActivatedFlag | ReactiveDisposalStartedFlag)) == 0)
        {
            var seen = Interlocked.CompareExchange(ref _reactiveFlags, flags | ReactiveActivatedFlag, flags);
            if (seen == flags) return true;
            flags = seen;
        }
        return false;
    }

    // The graph's own announcement is no direct send: it neither flushes nor commits (R8.3, R9.8).
    void IReactiveHost.Announce(string name) => DeliverNotification(name);

    void IReactiveHost.AddCascade(List<IReactiveHost> cascade)
    {
        foreach (var child in ReactiveChildren()) ReactiveActivation.AddTargets(child, cascade);
        Volatile.Read(ref _reactiveRegistry)?.TakeDecorators(cascade);
    }

    IReactiveHost? IComponentVMInternals.DecoratorHost => null;

    private bool HasReactiveFlag(int flag) => (Volatile.Read(ref _reactiveFlags) & flag) != 0;

    /// <summary>True once this view-model was activated (R4).</summary>
    private protected bool IsReactiveActivated => HasReactiveFlag(ReactiveActivatedFlag);

    /// <summary>
    /// The container children that the activation of this view-model cascades
    /// to (R4.1 step 2), in container order. Only the materialized ones: a
    /// lazy hierarchical node does not materialize (R4.2 d). An aggregate
    /// lists none: it is activated at its first construct, before its slots
    /// exist, and each slot population activates the slots (R4.2 c).
    /// </summary>
    private protected virtual IEnumerable<IComponentVM> ReactiveChildren() => [];

    // ── Registration (R3, §4.3) ─────────────────────────────────────────────

    /// <summary>Registers public state <paramref name="name"/> (R3.1); see <see cref="ReactiveRegistration.ObservableState{T}"/>.</summary>
    internal State<T> ObservableState<T>(string name, T initial, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.ObservableState(this, name, initial, comparer);

    /// <summary>A private signal (R3.11).</summary>
    internal Signal<T> Signal<T>(T initial, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Signal(this, initial, comparer);

    /// <summary>Registers computed <paramref name="name"/> (R3.2); see <see cref="ReactiveRegistration.Computed{T}"/>.</summary>
    internal Computed<T> Computed<T>(string name, Func<T> evaluate, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Computed(this, name, evaluate, comparer);

    /// <summary>A private memo (R3.11).</summary>
    internal Memo<T> Memo<T>(Func<T?, T> evaluate, IEqualityComparer<T>? comparer = null)
        => ReactiveRegistration.Memo(this, evaluate, comparer);

    /// <summary>One write that evaluates the registered computeds <paramref name="names"/> again (R6.1).</summary>
    internal void Invalidate(params string[] names) => ReactiveRegistration.Invalidate(this, names);

#pragma warning disable CA1822 // §4.3 declares the scope helpers as instance members, like the other helpers.
    /// <summary>Runs <paramref name="body"/> as one change (R7).</summary>
    internal void Change(Action body) => ReactiveGraph.Change(body);

    /// <summary>Runs <paramref name="body"/> as one change (R7) and returns its result.</summary>
    internal TResult Change<TResult>(Func<TResult> body) => ReactiveGraph.Change(body);
#pragma warning restore CA1822

    // ── Activation triggers (R4.2) and the start of the disposal ───────────

    /// <summary>
    /// Triggers (a) and (b): activates this view-model, or the forwarding
    /// decorators that joined it since its activation (R3.8, R4.3).
    /// </summary>
    private void ActivateReactive() => ReactiveActivation.ActivateHost(this);

    /// <summary>
    /// Trigger (c): activates <paramref name="children"/>, which this container
    /// attached, when it is activated (R4.2 c). The container calls it after
    /// the attach committed, with no lock held.
    /// </summary>
    internal void ActivateAttached(IEnumerable<IComponentVM> children)
    {
        if (!IsReactiveActivated) return;
        foreach (var child in children) ReactiveActivation.Activate(child);
    }

    /// <summary>Trigger (c) for one attached child; see <see cref="ActivateAttached(IEnumerable{IComponentVM})"/>.</summary>
    internal void ActivateAttachedChild(IComponentVM child)
    {
        if (IsReactiveActivated) ReactiveActivation.Activate(child);
    }

    /// <summary>
    /// Starts the disposal (R13.3 step 1): from here a registration installs
    /// nothing and activation is refused (R3.4, R4.3). Every <c>Dispose()</c>
    /// calls it first, also when a membership transaction defers the rest of
    /// a container's disposal.
    /// </summary>
    private protected void StartReactiveDisposal()
    {
        var flags = Volatile.Read(ref _reactiveFlags);
        while ((flags & ReactiveDisposalStartedFlag) == 0)
        {
            var seen = Interlocked.CompareExchange(ref _reactiveFlags, flags | ReactiveDisposalStartedFlag, flags);
            if (seen == flags) return;
            flags = seen;
        }
    }

    /// <summary>
    /// Adds a forwarding decorator that registered on this view-model's
    /// identity (R3.8): the activation cascade reaches it, and when this
    /// view-model is activated already, its next trigger activates it.
    /// </summary>
    internal void FollowReactive(IReactiveHost decorator)
        => ((IReactiveHost)this).EnsureRegistry().AddDecorator(this, decorator);

    // ── Native nodes and producer order (phase 3a: R15.1, R15.2, R9.8) ─────
    // Every caller checks ReactiveGraph.NativeTracking first, so with the
    // switch off none of these runs.

    /// <summary>
    /// Records a read of the native node <paramref name="name"/> in the
    /// running frame (R15.1, R5.1). Outside every frame, and once this
    /// view-model published Disposed (R5.6), nothing is recorded and no node
    /// is made.
    /// </summary>
    private protected void TrackNative(string name)
    {
        if (!ReactiveGraph.IsTracking || _status == ConstructionStatus.Disposed) return;
        ReactiveGraph.TrackNative(NativeNodes.GetOrAdd(this, name));
    }

    /// <summary>
    /// Commits the native node <paramref name="name"/> where the library
    /// stores its new value (R15.2). It only marks, so it may run under a
    /// library lock; the library operation around it settles. A property that
    /// no frame read has no node, and the commit is one lookup.
    /// </summary>
    internal void CommitNative(string name)
    {
        if (NativeNodes.Find(this, name) is { } node) ReactiveGraph.CommitNative(node, publication: false);
    }

    /// <summary>Commits each native node of <paramref name="names"/>; see <see cref="CommitNative(string)"/>.</summary>
    internal void CommitNatives(string[] names)
    {
        foreach (var name in names) CommitNative(name);
    }

    /// <summary>
    /// Under the lifecycle gate, before the status is assigned (R15.2):
    /// commits <c>Status</c>, and <c>IsConstructed</c> when it changes. A
    /// status that is assigned already commits nothing more.
    /// </summary>
    private void CommitStatusLocked(ConstructionStatus next)
    {
        var previous = _status;
        if (previous == next) return;
        CommitNative(nameof(Status));
        if ((previous == ConstructionStatus.Constructed) != (next == ConstructionStatus.Constructed))
            CommitNative(nameof(IsConstructed));
    }

    /// <summary>
    /// R9.8: delivers the queued announcements of this view-model, and of the
    /// forwarding decorators that send through it (R3.8), before it sends
    /// outside the graph. With nothing queued it costs one lookup.
    /// </summary>
    internal void FlushAnnouncements()
    {
        if (!ReactiveGraph.HasQueuedAnnouncements) return;
        ReactiveGraph.FlushProducer(this);
        Volatile.Read(ref _reactiveRegistry)?.FlushDecorators();
    }

    /// <summary>
    /// A library send of this view-model outside the graph (R9.8, R15.2): the
    /// commit of the native node <paramref name="commit"/>, whose value is
    /// assigned already, then the producer flush, whose observers read it
    /// fresh, then <paramref name="deliver"/> as a publication that holds the
    /// drain and runs untracked (R5.8). Inside an evaluation frame the commit
    /// marks nothing (R16.7).
    /// </summary>
    internal void PublishNative<TState>(string? commit, TState state, Action<TState> deliver)
    {
        if (commit is not null && NativeNodes.Find(this, commit) is { } node)
            ReactiveGraph.CommitNative(node, publication: true);
        FlushAnnouncements();
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, state, deliver);
    }

    /// <summary>
    /// A status delivery as a publication (R9.5, R9.8, R15.2): the queued
    /// announcements of this view-model that came after the status was
    /// assigned go first, then the delivery holds the drain. It runs inside
    /// the queued lifecycle delivery, outside the gate. A failure of the drain
    /// that settles the status goes to the stream-fed route: an observer of a
    /// dependent neither fails nor rolls back the transition, and the
    /// disposal cleanup after Disposed still runs.
    /// </summary>
    private Action StatusPublication(Action deliver) => () =>
    {
        FlushAnnouncements();
        ReactiveGraph.RunOperation(null, LibraryOperationKind.Publication, deliver, static run => run(), streamFed: true);
    };
}
