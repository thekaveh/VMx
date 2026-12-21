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

    void IReactiveHost.Announce(string name) => NotifyPropertyChanged(name);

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
}
