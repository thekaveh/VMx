using System.Windows.Input;

namespace VMx.Internal;

/// <summary>
/// Forwards the <c>CanExecuteChanged</c> events of a wrapper's inner commands to
/// the wrapper's own subscribers. The inner commands are subscribed only while the
/// wrapper has a subscriber, so an undisposed, unobserved wrapper is not reachable
/// through them (spec §8.4, ADR-0355).
/// </summary>
internal sealed class ForwardedChangeEvent
{
    private readonly object _gate = new();
    private readonly ICommand[] _sources;
    private readonly EventHandler _relay;
    private EventHandler? _handlers;
    private bool _attached;
    private bool _closed;

    public ForwardedChangeEvent(object sender, ICommand[] sources)
    {
        _sources = sources;
        _relay = (_, args) =>
            FanOut.Raise(Volatile.Read(ref _handlers), h => h(sender, args))?.Throw();
    }

    public void Add(EventHandler? handler)
    {
        if (handler is null) return;
        lock (_gate)
        {
            _handlers += handler;
            if (_attached || _closed) return;
            _attached = true;
            foreach (var source in _sources) source.CanExecuteChanged += _relay;
        }
    }

    public void Remove(EventHandler? handler)
    {
        if (handler is null) return;
        lock (_gate)
        {
            _handlers -= handler;
            if (_handlers is not null || !_attached) return;
            _attached = false;
            foreach (var source in _sources) source.CanExecuteChanged -= _relay;
        }
    }

    /// <summary>Detaches for good and returns the handlers to notify once.</summary>
    public EventHandler? Close()
    {
        lock (_gate)
        {
            _closed = true;
            if (_attached)
            {
                _attached = false;
                foreach (var source in _sources) source.CanExecuteChanged -= _relay;
            }
            return _handlers;
        }
    }
}
