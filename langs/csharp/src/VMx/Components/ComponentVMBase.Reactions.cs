using System.Reactive.Disposables;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Lifecycle;
using VMx.Reactive;
using VMx.State;

namespace VMx.Components;

// The reactions of a view-model (proposal phases 6 and 7, internal): the
// Effect, Reaction and WhileConstructed helpers (R12), the keyed resources
// (R14), the steps of the reactions in the construct, destruct and dispose
// sequences (R13.1 step 5, R13.2 steps 2, 3 and 6, R13.3 steps 1 and 2), and
// the graph release (R13.3 step 7, R17.1). No user code runs under _gate: a
// start, a stop or a removal runs after the lock.
public abstract partial class ComponentVMBase
{
    // The reactions, in index order (R3.5); null before the first one. Guarded by _gate.
    private List<Reaction>? _reactions;

    // The reaction scope (R12.1): open from step 5 of a construct until the
    // destruct pause or the disposal. A constructed-kind reaction registered
    // while it is open starts at once. Guarded by _gate.
    private bool _reactionScopeOpen;

    // From the destruct pause until the next start of the reactions (R13.2 step 2). Written under _gate.
    private volatile bool _reactionsPaused;

    // Set under _gate while a disposal tears the reactions down (R13.3 step 2).
    // Until it ends, a further Dispose() on any thread returns at once.
    private bool _reactionTeardownRunning;

    /// <summary>True while a changed node only marks the constructed-kind reactions (R13.2 step 2).</summary>
    internal bool ReactionsPaused => _reactionsPaused;

    /// <summary>Test-only: the registered reactions, in index order.</summary>
    internal Reaction[] ReactionsForTesting
    {
        get { lock (_gate) return ReactionsLocked(static _ => true); }
    }

    // ── Registration (R12.2, §4.3) ──────────────────────────────────────────

    /// <summary>
    /// An effect (R12.3): <paramref name="run"/> runs at its start, and again when
    /// a value that it read changes. It may write. It is active while this
    /// view-model is constructed (R12.1): registered while the reaction scope is
    /// open it starts at once, else at the next construct. Once the disposal
    /// started nothing is registered.
    /// </summary>
    /// <returns>The handle: its <c>Dispose()</c> removes the effect (R12.10). A caller that ignores it keeps the effect for its registration scope.</returns>
    /// <exception cref="ArgumentException"><paramref name="run"/> is an async lambda.</exception>
    /// <exception cref="ReactiveWriteException">The call is inside an evaluation frame.</exception>
    internal IDisposable Effect(Action run)
    {
        RefuseAsync(run, nameof(run));
        return RegisterReaction("Effect()", (Host: this, Run: run), static s => new EffectReaction(s.Host, () =>
        {
            s.Run();
            return null;
        }));
    }

    /// <summary>An effect whose run returns a cleanup, which runs before the next run and at the stop; see <see cref="Effect(Action)"/>.</summary>
    internal IDisposable Effect(Func<Action?> run)
    {
        RefuseAsync(run, nameof(run));
        return RegisterReaction("Effect()", (Host: this, Run: run), static s => new EffectReaction(s.Host, s.Run));
    }

    /// <summary>
    /// A reaction (R12.4): <paramref name="handler"/> receives the new and the
    /// previous value of <paramref name="select"/> when it changes. With
    /// <see cref="ReactionOptions{T}.Alive"/> it runs from the activation until the
    /// disposal starts (R12.5); otherwise as <see cref="Effect(Action)"/>.
    /// </summary>
    internal IDisposable Reaction<T>(Func<T> select, Action<T, T> handler, ReactionOptions<T>? options = null)
    {
        ThrowHelper.ThrowIfNull(select, nameof(select));
        RefuseAsync(handler, nameof(handler));
        return RegisterReaction("Reaction()", (Host: this, Select: select, Handler: handler, Options: options),
            static s => new ValueReaction<T>(s.Host, s.Select, s.Handler, s.Options));
    }

    /// <summary>
    /// A setup (R12.6): <paramref name="setup"/> runs untracked at each start, and
    /// the resource that it returns is disposed at the stop; otherwise as
    /// <see cref="Effect(Action)"/>.
    /// </summary>
    internal IDisposable WhileConstructed(Func<IDisposable?> setup)
    {
        ThrowHelper.ThrowIfNull(setup, nameof(setup));
        return RegisterReaction("WhileConstructed()", (Host: this, Setup: setup),
            static s => new SetupReaction(s.Host, s.Setup));
    }

    /// <summary>
    /// A keyed resource (R14.1): a member (see <c>Member</c>) whose loads run
    /// <c>Load</c> with the value of <c>Key</c>, read untracked when the load
    /// starts, and a keyed driver that follows <c>Key</c> and <c>Enabled</c>.
    /// Without <c>AutoLoad</c> the first load is on demand (R14.5). Once the
    /// disposal started, the resource is disposed and no driver is installed.
    /// </summary>
    /// <exception cref="ReactiveWriteException">The call is inside an evaluation frame.</exception>
    internal AsyncResourceVM<T> KeyedResource<TKey, T>(KeyedResourceOptions<TKey, T> options)
    {
        ReactiveGraph.AssertWritable("KeyedResource()");
        ThrowHelper.ThrowIfNull(options, nameof(options));
        KeyedDriver<TKey, T>? driver = null;
        var resource = Member((hub, dispatcher) => new AsyncResourceVM<T>(
            options.Name ?? $"{Name}:resource",
            cancellationToken => options.Load(driver!.TakeLoadKey(options.Key), cancellationToken),
            hub, dispatcher, retention: options.Retention, cleanupValue: options.CleanupValue));
        driver = new KeyedDriver<TKey, T>(this, resource, options);
        _ = RegisterReaction("KeyedResource()", driver, static made => made);
        return resource;
    }

    /// <summary>
    /// A keyed driver for a resource that exists already (R14.2), whose loader
    /// reads its own inputs; otherwise as <see cref="KeyedResource"/>.
    /// </summary>
    /// <returns>The handle that removes the driver (R12.10).</returns>
    /// <exception cref="ReactiveWriteException">The call is inside an evaluation frame.</exception>
    internal IDisposable FollowKey<TKey, T>(AsyncResourceVM<T> resource, FollowKeyOptions<TKey> options)
    {
        ThrowHelper.ThrowIfNull(resource, nameof(resource));
        ThrowHelper.ThrowIfNull(options, nameof(options));
        return RegisterReaction("FollowKey()", (Host: this, Resource: resource, Options: options),
            static s => new KeyedDriver<TKey, T>(s.Host, s.Resource, s.Options));
    }

    // R12.3: an async lambda converts to Action as async void, and a failure after its first await reaches no VMx route.
    private static void RefuseAsync(Delegate function, string name)
    {
        ThrowHelper.ThrowIfNull(function, name);
        if (function.Method.IsDefined(typeof(AsyncStateMachineAttribute), inherit: false))
            throw new ArgumentException(
                "An effect or a reaction handler must be synchronous. Read every input first, and use AsyncCommand() for asynchronous work.",
                name);
    }

    private IDisposable RegisterReaction<TState>(string operation, TState state, Func<TState, Reaction> make)
    {
        ReactiveGraph.AssertWritable(operation);
        return ReactiveGraph.Untracked((Host: this, State: state, Make: make),
            static s => s.Host.AddReaction(s.Make(s.State)));
    }

    /// <summary>
    /// Registers <paramref name="reaction"/> in its scope (R12.10) and starts it
    /// when its window is open (R12.2). A failure of that start is thrown, and the
    /// reaction stays registered (R12.12).
    /// </summary>
    private IDisposable AddReaction(Reaction reaction)
    {
        var startsNow = false;
        bool refused;
        lock (_gate)
        {
            refused = IsReactiveDisposalStarted;
            if (!refused)
            {
                (_reactions ??= []).Add(reaction);
                // A container's commit step writes Constructed before the construct ends (spec/06 §5.1).
                reaction.JoinScope(constructing: _status == ConstructionStatus.Constructing || _constructPublicationPending);
                startsNow = reaction.IsAlive ? IsReactiveActivated : _reactionScopeOpen;
            }
        }
        if (refused)
        {
            // A keyed driver leaves its resource.
            reaction.Release();
            return Disposable.Empty;
        }
        if (startsNow) reaction.Start();
        return new ReactionHandle(reaction);
    }

    /// <summary>Takes a removed reaction off the list (R12.10).</summary>
    internal void ForgetReaction(Reaction reaction)
    {
        lock (_gate) _reactions?.Remove(reaction);
    }

    /// <summary>The reactions that <paramref name="filter"/> selects, in index order. Caller holds <c>_gate</c>.</summary>
    private Reaction[] ReactionsLocked(Func<Reaction, bool> filter)
        => _reactions is { Count: > 0 } reactions ? reactions.Where(filter).ToArray() : [];

    // ── The construct and destruct sequences (R13.1, R13.2) ─────────────────

    /// <summary>
    /// R13.1 step 5: opens the reaction scope and starts the constructed-kind
    /// reactions in index order, each as a drain entry (R12.9), while the status
    /// is Constructing. Runs once per construct: a container runs it before its
    /// commit step (ADR-0484). A failing start is thrown; the rollback stops the
    /// started reactions.
    /// </summary>
    private void StartReactions()
    {
        Reaction[] pending;
        lock (_gate)
        {
            if (_reactionScopeOpen || _childTransitionAbandoned || _status == ConstructionStatus.Disposed) return;
            _reactionScopeOpen = true;
            _reactionsPaused = false;
            pending = ReactionsLocked(static reaction => !reaction.IsAlive);
        }
        foreach (var reaction in pending) reaction.Start();
    }

    /// <summary>
    /// The starts of a container before its commit step (ADR-0484), and the
    /// announcements that they queued (R9.8). The commit step does nothing when a
    /// start disposed this view-model.
    /// </summary>
    private void StartReactionsBeforeCommit()
    {
        StartReactions();
        if (ReactiveGraph.NativeTracking) FlushAnnouncements();
    }

    /// <summary>
    /// The starts before Constructed is published (R13.1 step 5), when
    /// <paramref name="settled"/> is Constructed. When one fails, this view-model
    /// rolls back to Destructed, and the failure is returned.
    /// </summary>
    private ExceptionDispatchInfo? StartReactionsOrRollBack(ConstructionStatus settled)
    {
        if (settled != ConstructionStatus.Constructed) return null;
        try
        {
            StartReactions();
            return null;
        }
        catch (Exception error)
        {
            var failure = ExceptionDispatchInfo.Capture(error);
            try
            {
                SetStatus(ConstructionStatus.Destructed);
            }
            catch (Exception)
            {
                // A failing subscriber of the rollback does not replace the failure of the start.
            }
            return failure;
        }
    }

    /// <summary>R13.2 step 2: pauses the reactions and closes the scope before Destructing is queued. Caller holds <c>_gate</c>.</summary>
    private void PauseReactionsLocked()
    {
        _reactionScopeOpen = false;
        _reactionsPaused = true;
    }

    /// <summary>
    /// R13.2 step 3, and the rollback of a construct (R13.1 step 5): closes the
    /// scope and stops the started constructed-kind reactions, last in first out
    /// (R12.7), while every member is still Constructed.
    /// </summary>
    private void StopReactions()
    {
        Reaction[] started;
        lock (_gate)
        {
            _reactionScopeOpen = false;
            started = ReactionsLocked(static reaction => !reaction.IsAlive);
        }
        for (var index = started.Length - 1; index >= 0; index--) started[index].Stop();
    }

    /// <summary>
    /// R13.2: after the rollback of a destruct to Constructed is published, the
    /// stopped reactions, and those registered during the destruct, start in
    /// index order. A failure of a start does not change the outcome.
    /// </summary>
    private void ResumeReactions()
    {
        Reaction[] reactions;
        lock (_gate)
        {
            if (_status != ConstructionStatus.Constructed || _childTransitionAbandoned) return;
            _reactionScopeOpen = true;
            _reactionsPaused = false;
            reactions = ReactionsLocked(static reaction => !reaction.IsAlive);
        }
        foreach (var reaction in reactions) reaction.Resume();
    }

    /// <summary>R12.10, R13.2 step 6: once Destructed is published, removes the reactions of the construct that ended.</summary>
    private void RemoveConstructScopedReactions()
    {
        Reaction[] scoped;
        lock (_gate) scoped = ReactionsLocked(static reaction => reaction.IsConstructScoped);
        for (var index = scoped.Length - 1; index >= 0; index--) scoped[index].Remove();
    }

    /// <summary>The step of the reactions after the publication of <paramref name="next"/>, which left <paramref name="previous"/>.</summary>
    private void FollowStatus(ConstructionStatus previous, ConstructionStatus next)
    {
        if (next == ConstructionStatus.Destructed) RemoveConstructScopedReactions();
        else if (previous == ConstructionStatus.Destructing && next == ConstructionStatus.Constructed) ResumeReactions();
    }

    // ── Activation (R4.1 step 4) ────────────────────────────────────────────

    void IReactiveHost.StartAliveReactions()
    {
        Reaction[] alive;
        lock (_gate) alive = ReactionsLocked(static reaction => reaction.IsAlive);
        foreach (var reaction in alive) reaction.Start();
    }

    // ── Disposal (R13.3) and the graph release (R17.1) ──────────────────────

    /// <summary>
    /// Steps 1 and 2 of a disposal (R13.3), before it disposes anything: from here
    /// no reaction runs, starts or registers, a registration installs nothing and
    /// activation is refused (R3.4, R4.3); then the started reactions are torn
    /// down, last in first out, while the children and members that they used are
    /// still alive. Every <c>Dispose()</c> calls it first, also when a membership
    /// transaction defers the rest of a container's disposal. Returns false while
    /// another call tears the reactions down: that call finishes the disposal.
    /// </summary>
    private protected bool BeginDisposal()
    {
        Reaction[] started;
        lock (_gate)
        {
            if (_reactionTeardownRunning) return false;
            if (IsReactiveDisposalStarted) return true;
            MarkReactiveDisposalStarted();
            _reactionScopeOpen = false;
            started = ReactionsLocked(static reaction => reaction.IsStarted);
            if (started.Length == 0) return true;
            // A lifecycle call from a teardown fails, as during the cascade that follows (spec/02 §7.2).
            AbandonChildTransitionLocked();
            _hookAdmissionClosed = true;
            _reactionTeardownRunning = true;
        }
        try
        {
            for (var index = started.Length - 1; index >= 0; index--) started[index].Stop();
        }
        finally
        {
            lock (_gate) _reactionTeardownRunning = false;
        }
        return true;
    }

    /// <summary>
    /// The graph release (R13.3 step 7, R17.1), after <see cref="OnDispose"/> and
    /// before the owned resources: removes every edge to and from the nodes and
    /// frames of this view-model and of the decorators that follow it (R3.8), and
    /// drops the functions of its registrations. The nodes keep their last values
    /// for readers (R5.6).
    /// </summary>
    private void ReleaseReactiveGraph()
    {
        Reaction[] reactions;
        lock (_gate)
        {
            reactions = ReactionsLocked(static _ => true);
            _reactions = null;
        }
        for (var index = reactions.Length - 1; index >= 0; index--) reactions[index].Release();
        if (Volatile.Read(ref _reactiveRegistry) is { } registry) ReactiveGraph.WithDrain(registry.Release);
        if (ReactiveGraph.NativeTracking) NativeNodes.Release(this);
        AnnouncementNodes.Release(this);
    }
}
