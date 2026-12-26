using System.Windows.Input;
using VMx.Commands;
using VMx.Reactive;

namespace VMx.Internal;

/// <summary>
/// Forwards the <c>CanExecuteChanged</c> events of a wrapper's inner commands to
/// the wrapper's own subscribers. The inner commands are subscribed only while the
/// wrapper has a subscriber, so an undisposed, unobserved wrapper is not reachable
/// through them (spec §8.4, ADR-0355).
/// </summary>
/// <remarks>
/// With tracked predicates on, it also has the wrapper's raise node, which each
/// forwarded raise commits (R10.7), and the frame of a decorator's extra
/// predicate, whose raise joins the forwarded ones (R10.8). A frame that follows
/// the raise node observes the wrapper, as a subscriber does.
/// </remarks>
internal sealed class ForwardedChangeEvent : ITrackedCommand
{
    private readonly object _gate = new();
    private readonly object _sender;
    private readonly ICommand[] _sources;
    private readonly EventHandler _relay;
    private EventHandler? _handlers;
    private CommandFrame? _frame;
    private bool _attached;
    private volatile bool _closed;

    public ForwardedChangeEvent(object sender, ICommand[] sources)
    {
        _sender = sender;
        _sources = sources;
        _relay = (_, args) => Relay(args);
    }

    public void Add(EventHandler? handler)
    {
        if (handler is null) return;
        lock (_gate)
        {
            _handlers += handler;
            AttachLocked();
        }
    }

    public void Remove(EventHandler? handler)
    {
        if (handler is null) return;
        lock (_gate)
        {
            _handlers -= handler;
            DetachUnobservedLocked();
        }
    }

    /// <summary>Detaches for good and returns the handlers to notify once, with <see cref="RaiseFinal"/>.</summary>
    public EventHandler? Close()
    {
        lock (_gate)
        {
            _closed = true;
            DetachLocked();
            return _handlers;
        }
    }

    /// <summary>The final notification of the closed wrapper to <paramref name="handlers"/> (spec §8.4, R10.9). Every handler runs; the first failure is rethrown.</summary>
    public void RaiseFinal(EventHandler? handlers)
        => CommandTracking.PublishFinal(this, Volatile.Read(ref _frame), (Self: this, Handlers: handlers),
            static s => s.Self.Deliver(s.Handlers, EventArgs.Empty));

    /// <summary>
    /// R10.7: a <c>CanExecute</c> or <c>BlockedReason</c> call of the wrapper
    /// inside a frame records its raise node. The wrapper attaches, so that the
    /// raises of its inner commands reach the frame.
    /// </summary>
    public void RecordRaise()
    {
        if (!ReactiveGraph.TrackedPredicates || !ReactiveGraph.IsTracking || _closed) return;
        CommandTracking.RecordRaise(this);
        lock (_gate) AttachLocked();
    }

    /// <summary>The check of a decorator's extra predicate, in its own frame (R10.8). A predicate that throws reads false.</summary>
    public bool Check(Func<bool> extraPredicate) => CommandTracking.Check(this, extraPredicate, static check => check());

    public string ClassName => nameof(DecoratorCommand);

    public bool IsDisposed => _closed;

    public CommandFrame? Frame(INodeOwner? owner)
        => CommandTracking.FrameOf(this, PredicateTracking.Tracked, ref _frame, owner);

    public void RaiseTracked()
    {
        if (!_closed) Publish(EventArgs.Empty);
    }

    private void Relay(EventArgs args)
    {
        // A frame that followed the wrapper stops without a notice, so a wrapper
        // that nobody observes any more detaches at the next raise.
        lock (_gate)
        {
            DetachUnobservedLocked();
            if (!_attached) return;
        }
        Publish(args);
    }

    private void Publish(EventArgs args)
        => CommandTracking.Publish(this, (Self: this, Args: args),
            static s => s.Self.Deliver(Volatile.Read(ref s.Self._handlers), s.Args));

    private void Deliver(EventHandler? handlers, EventArgs args)
        => FanOut.Raise(handlers, handler => handler(_sender, args))?.Throw();

    private void AttachLocked()
    {
        if (_attached || _closed) return;
        _attached = true;
        foreach (var source in _sources) source.CanExecuteChanged += _relay;
    }

    private void DetachUnobservedLocked()
    {
        if (_handlers is null && NativeNodes.Find(this, CommandTracking.RaiseNode) is not { Observers.Count: > 0 })
            DetachLocked();
    }

    private void DetachLocked()
    {
        if (!_attached) return;
        _attached = false;
        foreach (var source in _sources) source.CanExecuteChanged -= _relay;
    }
}
