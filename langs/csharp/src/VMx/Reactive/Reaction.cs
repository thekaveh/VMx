using VMx.Components;

namespace VMx.Reactive;

/// <summary>
/// A reaction of a view-model (R12): code that runs at its start and again when
/// a value that it read changes, until its stop. A constructed-kind reaction is
/// active while its view-model is constructed (R12.1); an alive one from the
/// activation until the disposal starts (R12.5). The lifecycle sequences that
/// start and stop it are in <see cref="ComponentVMBase"/>.
/// </summary>
/// <remarks>
/// Every reaction has a registration scope (R12.10). One that a run of another
/// reaction of the same view-model registered belongs to that run: it is removed
/// when that reaction runs again, stops or is removed. One registered while its
/// view-model constructs belongs to that construct. Any other lives until the
/// disposal of its view-model or until its handle removes it.
/// </remarks>
internal abstract class Reaction : ReactionFrame
{
    /// <summary>The reaction whose start or run is in progress on this thread, innermost, or null.</summary>
    [ThreadStatic] private static Reaction? t_running;

    private readonly ComponentVMBase _host;

    /// <summary>The reaction whose run registered this one.</summary>
    private Reaction? _parent;

    /// <summary>The reactions that the runs of this one registered.</summary>
    private List<Reaction>? _children;

    private protected Reaction(ComponentVMBase host, string kind, bool alive = false) : base(host, kind)
    {
        _host = host;
        IsAlive = alive;
    }

    /// <summary>An alive reaction runs in every status until the disposal starts (R12.5).</summary>
    internal bool IsAlive { get; }

    /// <summary>True from the start to the stop. A start that failed leaves the reaction started with the reads it made (R12.12).</summary>
    internal bool IsStarted { get; private set; }

    /// <summary>True once the handle, the end of its scope or the graph release removed the reaction.</summary>
    internal bool IsRemoved { get; private set; }

    /// <summary>True for a reaction that belongs to a construct: it is removed when its view-model next publishes Destructed.</summary>
    internal bool IsConstructScoped { get; private set; }

    /// <summary>Started, not removed, and the disposal of its view-model has not started (R12.1, R13.3 step 1).</summary>
    private protected override bool IsActive => IsStarted && !IsRemoved && !_host.IsReactiveDisposalStarted;

    /// <summary>From the destruct pause on, a changed node marks a constructed-kind reaction, which does not run (R13.2 step 2).</summary>
    private protected override bool IsPaused => !IsAlive && _host.ReactionsPaused;

    /// <summary>
    /// Sets the registration scope (R12.10): the running reaction of the same
    /// view-model, or else, while it is <paramref name="constructing"/>, that
    /// construct. An alive reaction is never construct-scoped.
    /// </summary>
    internal void JoinScope(bool constructing)
    {
        if (t_running is { IsRemoved: false } run && ReferenceEquals(run._host, _host))
        {
            _parent = run;
            lock (ReactiveGraph.Gate) (run._children ??= []).Add(this);
        }
        else
        {
            IsConstructScoped = constructing && !IsAlive;
        }
    }

    /// <summary>
    /// Starts the reaction as one drain entry (R12.9), unless it is started, was
    /// removed or the disposal of its view-model started. A failure of the start
    /// is thrown, and the reaction stays started (R12.12).
    /// </summary>
    internal override void Start()
    {
        if (IsStarted || IsRemoved || _host.IsReactiveDisposalStarted) return;
        IsStarted = true;
        base.Start();
    }

    /// <summary>
    /// After a destruct that rolled back (R13.2): starts a reaction that the
    /// destruct stopped or that was registered during it, and runs one that the
    /// pause kept from a run. A failure goes to the stream-fed route.
    /// </summary>
    internal void Resume()
    {
        try
        {
            if (!IsStarted) Start();
            else if (Dirty) ReactiveGraph.RunAsDrainEntry(Owner, this, static reaction => reaction.Process());
        }
        catch (Exception error)
        {
            ReactiveGraph.DiscardStreamFed(error);
        }
    }

    private protected override void Run(bool first)
    {
        RemoveChildren();
        // A cleanup of one of them may have stopped this reaction.
        if (!IsActive) return;
        var previous = t_running;
        t_running = this;
        try
        {
            base.Run(first);
        }
        finally
        {
            t_running = previous;
        }
    }

    /// <summary>
    /// Stops the reaction: the reactions of its runs are removed, its cleanup or
    /// resource release runs once, isolated (R12.8), and it forgets its reads,
    /// also those of a run in progress (R12.4). It can start again. A run in
    /// progress on another thread hands over what it returns: it finds that the
    /// reaction was stopped, and releases it at once.
    /// </summary>
    internal void Stop()
    {
        lock (ReactiveGraph.Gate)
        {
            if (!IsStarted) return;
            IsStarted = false;
            Dirty = false;
            Forget();
        }
        RemoveChildren();
        Teardown();
    }

    /// <summary>Stores what a run returned, unless the reaction was stopped since the run began at <paramref name="generation"/>.</summary>
    private protected bool TryKeep<TResult>(ref TResult slot, TResult result, int generation)
    {
        lock (ReactiveGraph.Gate)
        {
            if (generation != Generation) return false;
            slot = result;
            return true;
        }
    }

    /// <summary>Empties <paramref name="slot"/> and returns what it held, so that it is released once.</summary>
    private protected static TResult? Take<TResult>(ref TResult? slot) where TResult : class
    {
        lock (ReactiveGraph.Gate)
        {
            var taken = slot;
            slot = null;
            return taken;
        }
    }

    /// <summary>Removes the reaction for good (R12.10). Idempotent.</summary>
    internal void Remove()
    {
        if (IsRemoved) return;
        IsRemoved = true;
        ReleaseNow();
        lock (ReactiveGraph.Gate) _parent?._children?.Remove(this);
        _parent = null;
        _host.ForgetReaction(this);
    }

    /// <summary>The graph release (R17.1): the reaction stops and drops the functions of its registration.</summary>
    internal override void Release()
    {
        IsRemoved = true;
        ReleaseNow();
    }

    private void ReleaseNow()
    {
        Stop();
        base.Release();
        DropFunctions();
    }

    /// <summary>Removes the reactions that the runs of this one registered, last in first out (R12.10).</summary>
    private void RemoveChildren()
    {
        while (true)
        {
            Reaction last;
            lock (ReactiveGraph.Gate)
            {
                if (_children is not { Count: > 0 } children) return;
                // Taken off the list first, because its cleanup can remove this reaction.
                last = children[children.Count - 1];
                children.RemoveAt(children.Count - 1);
            }
            last.Remove();
        }
    }

    /// <summary>Releases what the last run returned. It does not throw.</summary>
    private protected abstract void Teardown();

    /// <summary>Drops the functions of the registration (R17.1).</summary>
    private protected abstract void DropFunctions();

    /// <summary>Runs a cleanup or a resource release untracked. A failure is isolated and swallowed, as for <c>Own()</c> (R12.8, DISP-009).</summary>
    private protected static void Isolate(Action? teardown)
    {
        if (teardown is null) return;
        try
        {
            ReactiveGraph.Untracked(teardown);
        }
        catch (Exception)
        {
            // One failing teardown does not stop the rest.
        }
    }
}

/// <summary>
/// The handle of a registration (R12.10): <see cref="Dispose"/> removes the
/// reaction. A second call does nothing. Inside an evaluation frame it throws
/// <see cref="ReactiveWriteException"/> (R16.7). It refers to the reaction
/// weakly, so a handle that a caller keeps does not keep a disposed view-model.
/// </summary>
internal sealed class ReactionHandle(Reaction reaction) : IDisposable
{
    private readonly WeakReference<Reaction> _reaction = new(reaction);

    public void Dispose()
    {
        ReactiveGraph.AssertWritable("The disposal of a reaction handle");
        if (_reaction.TryGetTarget(out var target)) ReactiveGraph.Untracked(target.Remove);
    }
}

/// <summary>
/// <c>Effect</c> (R12.3): each run calls the function in the reaction's frame,
/// the one frame that may write, after the cleanup of the run before it.
/// </summary>
internal sealed class EffectReaction(ComponentVMBase host, Func<Action?> run) : Reaction(host, "effect")
{
    private Func<Action?>? _run = run;
    private Action? _cleanup;

    private protected override void Body(bool first)
    {
        if (!first)
        {
            Teardown();
            // The cleanup may have stopped the reaction.
            if (!IsActive) return;
        }
        var generation = Generation;
        var cleanup = ReactiveGraph.RunFrame(this, evaluation: false, _run!);
        // A run that stopped or removed its own reaction has its cleanup run at once.
        if (!TryKeep(ref _cleanup, cleanup, generation)) Isolate(cleanup);
    }

    private protected override void Teardown()
    {
        Isolate(Take(ref _cleanup));
    }

    private protected override void DropFunctions() => _run = null;
}

/// <summary>
/// <c>Reaction</c> (R12.4, R12.5): <c>select</c> runs in the reaction's frame, an
/// evaluation frame, and the handler runs untracked when the selected value
/// differs from the reference, the value of the last run.
/// </summary>
/// <typeparam name="T">The type of the selected value.</typeparam>
internal sealed class ValueReaction<T> : Reaction
{
    private readonly IEqualityComparer<T> _comparer;
    private readonly bool _direct;
    private readonly bool _immediate;
    private Func<T>? _select;
    private Action<T, T>? _handler;

    // The reference (R12.4): unset while stopped, and until a select succeeded.
    private bool _hasReference;
    private T _reference = default!;

    // The last delivered value, kept across a stop for the previous value of an immediate start.
    private bool _hasDelivered;
    private T _delivered = default!;

    // The select of an immediate start failed: the first run that succeeds delivers.
    private bool _startPending;

    internal ValueReaction(ComponentVMBase host, Func<T> select, Action<T, T> handler, ReactionOptions<T>? options)
        : base(host, options is { Alive: true } ? "alive-reaction" : "reaction", options is { Alive: true })
    {
        _select = select;
        _handler = handler;
        _comparer = options?.Comparer ?? EqualityComparer<T>.Default;
        _direct = ReactiveEquality.RunsDirectly(_comparer);
        // An alive reaction has no immediate run (R12.5).
        _immediate = options is { Immediate: true, Alive: false };
    }

    private protected override void Body(bool first)
    {
        T value;
        try
        {
            value = ReactiveGraph.RunFrame(this, evaluation: true, _select!);
        }
        catch (Exception error)
        {
            // R16.5: reported; the reaction stays active with the reads it made.
            if (first) _startPending = _immediate;
            ReactiveGraph.DiscardStreamFed(error);
            return;
        }
        if (!_hasReference)
        {
            _hasReference = true;
            _reference = value;
            if (!(first ? _immediate : _startPending)) return;
            _startPending = false;
            Deliver(value, _hasDelivered ? _delivered : value);
            return;
        }
        // The equality is user code with its own context (R6.10).
        if (ReactiveGraph.CompareValues(_comparer, _direct, _reference, value)) return;
        var previous = _reference;
        // The reference changes before the handler runs, so a failing handler does not loop (R16.5).
        _reference = value;
        Deliver(value, previous);
    }

    private void Deliver(T value, T previous)
    {
        _hasDelivered = true;
        _delivered = value;
        _handler!(value, previous);
    }

    // Changes made while the reaction is stopped are not delivered: a restart takes a new reference (R12.4).
    private protected override void Teardown()
    {
        _hasReference = false;
        _reference = default!;
        _startPending = false;
    }

    private protected override void DropFunctions()
    {
        _select = null;
        _handler = null;
        _delivered = default!;
    }
}

/// <summary>
/// <c>WhileConstructed</c> (R12.6): the start calls the setup untracked, and the
/// stop disposes the resource that it returned. A setup records no read, so it
/// runs only at a start.
/// </summary>
internal sealed class SetupReaction(ComponentVMBase host, Func<IDisposable?> setup) : Reaction(host, "whileConstructed")
{
    private Func<IDisposable?>? _setup = setup;
    private IDisposable? _resource;

    private protected override void Body(bool first)
    {
        var generation = Generation;
        var resource = _setup!();
        // A setup that stopped or removed its own reaction has its resource released at once.
        if (!TryKeep(ref _resource, resource, generation) && resource is not null) Isolate(resource.Dispose);
    }

    private protected override void Teardown()
    {
        if (Take(ref _resource) is { } resource) Isolate(resource.Dispose);
    }

    private protected override void DropFunctions() => _setup = null;
}
