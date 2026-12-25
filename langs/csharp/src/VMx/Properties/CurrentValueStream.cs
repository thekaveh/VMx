using System.Diagnostics.CodeAnalysis;
using System.Reactive.Disposables;

namespace VMx.Properties;

/// <summary>
/// The stream behind <see cref="DerivedProperty{TValue}.Values"/>: it replays the current value to
/// each new subscriber, then delivers each later value (spec/15 §4.3, ADR-0450).
/// </summary>
/// <remarks>
/// <see cref="Set"/> puts a value into every inbox, and <see cref="Deliver"/> empties the inboxes,
/// so the property can deliver <c>ValueChanged</c> between them. An inbox is emptied by one call at
/// a time, on any thread. A value that a subscriber stores during a delivery therefore arrives
/// after the value that it handles, and no subscriber receives an older value last. A
/// <c>ReplaySubject</c> cannot store a value without delivering it, so it either replays an old
/// value inside <c>ValueChanged</c> or delivers a nested change out of order. The property
/// subscribes only isolated observers, which never throw.
/// </remarks>
internal sealed class CurrentValueStream<T> : IObservable<T>
{
    // One subscriber, with the values that it has not received yet. All of it is guarded by _gate.
    private sealed class Inbox(IObserver<T> observer)
    {
        public IObserver<T> Observer { get; } = observer;
        public Queue<T> Pending { get; } = new();
        public bool Completes { get; set; }

        // True while a call delivers to the observer.
        public bool Busy { get; set; }
    }

    private readonly object _gate = new();

    // Replaced and never changed in place, so a delivery can loop over it.
    private Inbox[] _inboxes = Array.Empty<Inbox>();

    private T? _current;
    private bool _hasCurrent;
    private bool _completed;

    public IDisposable Subscribe(IObserver<T> observer)
    {
        var inbox = new Inbox(observer);
        lock (_gate)
        {
            // After disposal: completion only (ADR-0310).
            inbox.Completes = _completed;
            if (_hasCurrent) inbox.Pending.Enqueue(_current!);
            if (!_completed) _inboxes = _inboxes.Append(inbox).ToArray();
        }
        Empty(inbox);
        return Disposable.Create(() => Remove(inbox));
    }

    /// <summary>Stores the current value and puts it into every inbox. Call <see cref="Deliver"/> after it.</summary>
    public void Set(T value)
    {
        lock (_gate)
        {
            _current = value;
            _hasCurrent = true;
            foreach (var inbox in _inboxes) inbox.Pending.Enqueue(value);
        }
    }

    /// <summary>Empties every inbox, in the order of the subscriptions.</summary>
    public void Deliver()
    {
        foreach (var inbox in Volatile.Read(ref _inboxes)) Empty(inbox);
    }

    /// <summary>Releases the current value, delivers what the inboxes still hold, then completes each subscriber.</summary>
    public void Complete()
    {
        Inbox[] inboxes;
        lock (_gate)
        {
            inboxes = _inboxes;
            _inboxes = Array.Empty<Inbox>();
            _completed = true;
            _current = default;
            _hasCurrent = false;
            foreach (var inbox in inboxes) inbox.Completes = true;
        }
        foreach (var inbox in inboxes) Empty(inbox);
    }

    private void Remove(Inbox inbox)
    {
        lock (_gate)
        {
            _inboxes = _inboxes.Where(other => !ReferenceEquals(other, inbox)).ToArray();
            inbox.Pending.Clear();
            inbox.Completes = false;
        }
    }

    // Delivers what the inbox holds, in order, unless another call already does.
    private void Empty(Inbox inbox)
    {
        lock (_gate)
        {
            if (inbox.Busy) return;
            inbox.Busy = true;
        }
        while (TryTake(inbox, out var value)) inbox.Observer.OnNext(value);
    }

    // Takes the next value. Without one, it completes the observer when that is due, and the inbox is no longer busy.
    private bool TryTake(Inbox inbox, [MaybeNullWhen(false)] out T value)
    {
        bool completes;
        lock (_gate)
        {
            if (inbox.Pending.Count > 0)
            {
                value = inbox.Pending.Dequeue();
                return true;
            }
            value = default;
            completes = inbox.Completes;
            inbox.Completes = false;
            inbox.Busy = false;
        }
        if (completes) inbox.Observer.OnCompleted();
        return false;
    }
}
