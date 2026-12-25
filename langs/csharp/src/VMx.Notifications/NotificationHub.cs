using System.Reactive.Disposables;
using System.Runtime.ExceptionServices;
using VMx.Internal;

namespace VMx.Notifications;

/// <summary>
/// Default <see cref="INotificationHub"/> implementation. See spec/16-notifications.md and ADR-0013.
/// </summary>
public sealed class NotificationHub : INotificationHub, IDisposable
{
    [ThreadStatic]
    private static int s_deliveryDepth;

    private sealed class PendingEmission(IReadOnlyList<Notification>? snapshot = null, bool complete = false)
    {
        public IReadOnlyList<Notification>? Snapshot { get; } = snapshot;
        public bool Complete { get; } = complete;
        public ManualResetEventSlim Completed { get; } = new(false);
        public Exception? Error { get; set; }
        public bool Waited { get; set; }
    }

    // Subscribes the observer directly, not through Observable.Create: Rx's
    // auto-detach observer would dispose a subscriber the first time it threw
    // (spec/03 §3.6 rule 2, ADR-0274).
    private sealed class PendingStream(NotificationHub hub) : IObservable<IReadOnlyList<Notification>>
    {
        public IDisposable Subscribe(IObserver<IReadOnlyList<Notification>> observer)
        {
            ThrowHelper.ThrowIfNull(observer, nameof(observer));
            return hub.SubscribePending(observer);
        }
    }

    // One entry per subscription. An observer that subscribes twice has two entries,
    // so disposing one subscription removes only that subscription. The entry only
    // forwards: it does not detach a subscriber that throws (ADR-0274).
    private sealed class PendingEntry(IObserver<IReadOnlyList<Notification>> observer)
        : IObserver<IReadOnlyList<Notification>>
    {
        public void OnNext(IReadOnlyList<Notification> value) => observer.OnNext(value);

        public void OnError(Exception error) => observer.OnError(error);

        public void OnCompleted() => observer.OnCompleted();
    }

    // Serializes a new subscriber's replay with the deliveries, so a newer snapshot
    // reaches that subscriber only after its replay (#2776). Lock order: take
    // _deliveryGate first and _lock second; never take _deliveryGate while holding
    // _lock. Known limit, as in 3.29: a replay handler that blocks until another
    // thread's drainer runs can deadlock, because that drainer waits on this gate.
    private readonly object _deliveryGate = new();
    private readonly object _lock = new();
    private readonly List<Notification> _pending = new();
    private readonly Dictionary<Notification, TaskCompletionSource<NotificationReaction>> _waiters = new();
    private IObserver<IReadOnlyList<Notification>>[] _observers = Array.Empty<IObserver<IReadOnlyList<Notification>>>();
    private IReadOnlyList<Notification> _current = Array.Empty<Notification>();
    private bool _completed;
    private readonly Queue<PendingEmission> _emissions = new();
    private bool _disposed;
    private int _emitterThreadId;

    /// <inheritdoc/>
    /// <remarks>
    /// A subscription made after <see cref="Dispose"/> returns receives
    /// completion only: no value and no error (ADR-0197, NOTIF-020).
    /// A subscriber that throws stays attached and receives later snapshots (ADR-0274).
    /// </remarks>
    public IObservable<IReadOnlyList<Notification>> Pending => new PendingStream(this);

    private IDisposable SubscribePending(IObserver<IReadOnlyList<Notification>> observer)
    {
        var entry = new PendingEntry(observer);
        bool completionOnly;
        // The replay runs under the delivery gate, so a snapshot that another thread
        // delivers reaches this observer only after its replay (#2776).
        lock (_deliveryGate)
        {
            IReadOnlyList<Notification> current;
            lock (_lock)
            {
                completionOnly = _disposed || _completed;
                current = _current;
                if (!completionOnly)
                    _observers = _observers.Append(entry).ToArray();
            }
            if (!completionOnly)
            {
                // A Post from inside the replay is a nested call: it does not wait for a
                // drainer that may be blocked on this gate (ADR-0280).
                s_deliveryDepth++;
                try
                {
                    observer.OnNext(current);
                }
                catch
                {
                    // A failing replay leaves Subscribe with no subscription handle, so the
                    // observer must not stay in the list (#2782).
                    Unsubscribe(entry);
                    throw;
                }
                finally
                {
                    s_deliveryDepth--;
                }
            }
        }
        // A subscription after Dispose receives completion only (ADR-0197, NOTIF-020).
        if (completionOnly)
        {
            observer.OnCompleted();
            return Disposable.Empty;
        }
        return Disposable.Create(() => Unsubscribe(entry));
    }

    private void Unsubscribe(IObserver<IReadOnlyList<Notification>> observer)
    {
        lock (_lock)
            _observers = _observers.Where(existing => !ReferenceEquals(existing, observer)).ToArray();
    }

    /// <inheritdoc/>
    public Task<NotificationReaction> Post(Notification notification)
    {
        var tcs = new TaskCompletionSource<NotificationReaction>(TaskCreationOptions.RunContinuationsAsynchronously);
        PendingEmission emission;
        bool shouldEmit;
        bool shouldWait;
        lock (_lock)
        {
            if (_disposed)
            {
                tcs.TrySetResult(NotificationReaction.Pending);
                return tcs.Task;
            }
            if (_waiters.TryGetValue(notification, out var existing))
                return existing.Task;
            _pending.Add(notification);
            _waiters[notification] = tcs;
            (emission, shouldEmit, shouldWait) = QueueEmissionLocked(new(_pending.ToArray()));
        }
        PublishEmission(emission, shouldEmit, shouldWait);
        return tcs.Task;
    }

    /// <inheritdoc/>
    public void Resolve(Notification notification, NotificationReaction reaction)
    {
        TaskCompletionSource<NotificationReaction>? tcs;
        PendingEmission emission;
        bool shouldEmit;
        bool shouldWait;
        lock (_lock)
        {
            if (!_waiters.TryGetValue(notification, out tcs)) return;
            _waiters.Remove(notification);
            _pending.Remove(notification);
            (emission, shouldEmit, shouldWait) = QueueEmissionLocked(new(_pending.ToArray()));
        }
        // The waiter completes even when a Pending subscriber throws: it has
        // already left _waiters, so nothing else could ever complete it.
        try
        {
            PublishEmission(emission, shouldEmit, shouldWait);
        }
        finally
        {
            tcs.TrySetResult(reaction);
        }
    }

    /// <summary>
    /// Completes the <see cref="Pending"/> observable and resolves any in-flight waiters with Pending.
    /// Idempotent: subsequent calls are a no-op.
    /// </summary>
    public void Dispose()
    {
        TaskCompletionSource<NotificationReaction>[] waiters;
        PendingEmission emission;
        bool shouldEmit;
        bool shouldWait;
        lock (_lock)
        {
            if (_disposed) return;
            _disposed = true;
            waiters = _waiters.Values.ToArray();
            _waiters.Clear();
            _pending.Clear();
            (emission, shouldEmit, shouldWait) = QueueEmissionLocked(new(complete: true));
        }
        try
        {
            PublishEmission(emission, shouldEmit, shouldWait);
        }
        finally
        {
            foreach (var waiter in waiters)
                waiter.TrySetResult(NotificationReaction.Pending);
        }
    }

    private (PendingEmission Emission, bool ShouldEmit, bool ShouldWait) QueueEmissionLocked(
        PendingEmission emission)
    {
        var caller = Environment.CurrentManagedThreadId;
        _emissions.Enqueue(emission);
        if (_emitterThreadId == 0)
        {
            _emitterThreadId = caller;
            return (emission, true, false);
        }
        emission.Waited = _emitterThreadId != caller && s_deliveryDepth == 0;
        // The wait joins the process-wide wait-for graph under the hub lock, before the
        // drainer can read Waited (ADR-0280). A refused call does not wait: the drainer
        // delivers its snapshot in order and raises any failure from its own call.
        if (emission.Waited && !WaitForGraph.Shared.TryBeginWait(emission, _emitterThreadId, caller))
            emission.Waited = false;
        return (emission, false, emission.Waited);
    }

    private void PublishEmission(PendingEmission emission, bool shouldEmit, bool shouldWait)
    {
        if (shouldEmit)
            DrainEmissions();
        else if (shouldWait)
        {
            try { emission.Completed.Wait(); }
            finally { WaitForGraph.Shared.EndWait(Environment.CurrentManagedThreadId); }
        }
        else
        {
            // Nested or refused: the drainer delivers this snapshot later, and this call
            // reports no failure from it (ADR-0280).
            return;
        }
        if (emission.Error is not null)
            ExceptionDispatchInfo.Capture(emission.Error).Throw();
        emission.Completed.Dispose();
    }

    private void DeliverSnapshot(IReadOnlyList<Notification> snapshot)
    {
        IObserver<IReadOnlyList<Notification>>[] observers;
        // The gate waits for a replay in progress; the observer calls run outside both locks.
        lock (_deliveryGate)
        {
            lock (_lock)
            {
                _current = snapshot;
                observers = _observers;
            }
        }
        Exception? first = null;
        foreach (var observer in observers)
        {
            try
            {
                observer.OnNext(snapshot);
            }
            catch (Exception error)
            {
                first ??= error;
            }
        }
        if (first is not null)
            ExceptionDispatchInfo.Capture(first).Throw();
    }

    private void DeliverCompletion()
    {
        IObserver<IReadOnlyList<Notification>>[] observers;
        // The gate waits for a replay in progress; the observer calls run outside both locks.
        lock (_deliveryGate)
        {
            lock (_lock)
            {
                _completed = true;
                observers = _observers;
                _observers = Array.Empty<IObserver<IReadOnlyList<Notification>>>();
            }
        }
        Exception? first = null;
        foreach (var observer in observers)
        {
            try
            {
                observer.OnCompleted();
            }
            catch (Exception error)
            {
                first ??= error;
            }
        }
        if (first is not null)
            ExceptionDispatchInfo.Capture(first).Throw();
    }

    private void DrainEmissions()
    {
        Exception? drainerError = null;
        while (true)
        {
            PendingEmission emission;
            lock (_lock)
            {
                if (_emissions.Count == 0)
                {
                    _emitterThreadId = 0;
                    Monitor.PulseAll(_lock);
                    break;
                }
                emission = _emissions.Dequeue();
            }
            try
            {
                s_deliveryDepth++;
                if (emission.Complete)
                    DeliverCompletion();
                else
                    DeliverSnapshot(emission.Snapshot!);
            }
            catch (Exception error)
            {
                // The failure belongs to this emission. The queue keeps going, so
                // later snapshots still reach every subscriber (ADR-0274).
                emission.Error = error;
                if (!emission.Waited && drainerError is null)
                    drainerError = error;
            }
            finally
            {
                s_deliveryDepth--;
                WaitForGraph.Shared.ReleaseWaiters(emission);
                emission.Completed.Set();
            }
        }
        if (drainerError is not null)
            ExceptionDispatchInfo.Capture(drainerError).Throw();
    }

}
