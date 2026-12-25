using System.Reactive.Subjects;
using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using VMx.Internal;
using VMx.Messages;
using VMx.Reactive;

namespace VMx.Services;

/// <summary>
/// Default Subject-backed hub. Hot stream — late subscribers do not see
/// prior messages. Subscriber-handler exceptions are swallowed (per HUB-007).
/// </summary>
public sealed class MessageHub : ITransactionalMessageHub, IDisposable, ISenderRoutedMessageHub
{
#if DEBUG
    private const bool DefaultDevelopmentDiagnostics = true;
#else
    private const bool DefaultDevelopmentDiagnostics = false;
#endif
    private const int DevelopmentDrainLimit = 10_000;
    private readonly bool _developmentDiagnostics;
    private readonly object _gate = new();
    private readonly Queue<IMessage> _pending = new();
    private readonly Subject<IMessage> _subject = new();
    private IObservable<IMessage>? _messages;
    private bool _disposeRequested;
    private bool _disposed;
    private bool _subjectTerminationClaimed;
    private int _drainerThreadId;
    private int _batchOwnerThreadId;
    private int _batchDepth;
    private int _borrowedBatchDepth;
    // Threads with a wait edge on this hub; the shared graph is touched on a
    // wake only while one exists.
    private int _registeredWaits;
    // Borrowed scope depth per borrowing thread. A borrower is a wait-for
    // owner of this hub with the batch owner and the drainer, so a wait for a
    // borrowed scope records an edge to it. A borrower's own sends, batches
    // and disposal on this hub never wait (spec/03 §4.2, ADR-0172).
    private readonly Dictionary<int, int> _borrowers = new();
    // The sender-keyed route (spec/03 §3.7). _routeLock guards the route fields and
    // no subscriber runs under it. _senderRoutes maps a canonical sender identity,
    // by reference, to its keyed subscribers. _routerSubscription is the one
    // subscription to _subject that delivers to them: it exists while a route does.
    // _deliveryEpoch counts the messages handed to _subject and is written under _gate.
    private readonly object _routeLock = new();
    private readonly Dictionary<object, SenderRoute> _senderRoutes = new(new IdentityComparer());
    private IDisposable? _routerSubscription;
    private bool _routeTerminated;
    private long _deliveryEpoch;

    /// <summary>
    /// Creates a hub that applies the development drain bound in a Debug build
    /// and does not apply it in a Release build (spec/03 §3.3).
    /// </summary>
    public MessageHub() : this(DefaultDevelopmentDiagnostics)
    {
    }

    /// <summary>
    /// Creates a hub that applies the development drain bound when
    /// <paramref name="developmentDiagnostics"/> is true, in any build, and
    /// applies no bound when it is false (spec/03 §3.3).
    /// </summary>
    /// <remarks>
    /// The bound is a cycle detector, not a limit. When it applies, a drain that
    /// delivers 10,000 messages with messages still queued drops the queue and
    /// throws an <see cref="InvalidOperationException"/> that names the message
    /// types. Pass <c>false</c> for a hub that carries a long finite batch, such
    /// as a map load, in a Debug build.
    /// </remarks>
    public MessageHub(bool developmentDiagnostics) => _developmentDiagnostics = developmentDiagnostics;

    /// <summary>
    /// The development switch of this hub (ADR-0317). A view-model on this hub
    /// reports it as the switch of its reactive state (R19.11).
    /// </summary>
    internal bool DevelopmentDiagnostics => _developmentDiagnostics;

    /// <inheritdoc/>
    /// <remarks>
    /// Subscribing attaches the caller's observer directly to the hub subject
    /// through an isolating observer rather than through
    /// <c>Observable.Create</c>: Rx's auto-detach safeguard would otherwise
    /// dispose a raw subscriber the first time its handler threw, before the
    /// hub could swallow the exception (spec/03 §3.4, HUB-007).
    /// </remarks>
    public IObservable<IMessage> Messages => _messages ??= new IsolatedMessages(_subject);

    /// <inheritdoc/>
    public void Send<TMessage>(TMessage message) where TMessage : IMessage
    {
        var caller = Environment.CurrentManagedThreadId;
        var shouldDrain = false;
        lock (_gate)
        {
            var waiting = false;
            try
            {
                while (!_disposed && !_disposeRequested)
                {
                    // A borrowed body enqueues for the drain at the borrowed
                    // scope's exit.
                    if (_borrowers.ContainsKey(caller)) break;
                    var owner = ConflictingOwnerLocked(caller);
                    if (owner == 0) break;
                    // Only a wait that would close a live wait-for cycle, across
                    // hubs or through a lifecycle, container membership or
                    // ownership wait, may defer this send into the owner's FIFO
                    // drain (#1055, ADR-0172). A send from inside a hub callback
                    // waits like any other (#1159).
                    if (WaitForOwnerLocked(caller, owner, ref waiting)) break;
                }
            }
            finally
            {
                EndWaitLocked(caller, ref waiting);
            }
            if (_disposed || _disposeRequested) return;

            _pending.Enqueue(message);
            if (_batchOwnerThreadId != 0 || _borrowedBatchDepth > 0) return;
            if (_drainerThreadId == 0)
            {
                _drainerThreadId = caller;
                shouldDrain = true;
            }
            else if (_drainerThreadId == caller)
            {
                return;
            }
        }

        if (shouldDrain) DrainQueue();
    }

    /// <inheritdoc/>
    public void Batch(Action transaction)
    {
        ThrowHelper.ThrowIfNull(transaction, nameof(transaction));
        var caller = Environment.CurrentManagedThreadId;
        var entered = false;
        var borrowed = false;
        lock (_gate)
        {
            var waiting = false;
            try
            {
                while (!_disposed && !_disposeRequested)
                {
                    // A batch inside a borrowed body nests in that borrow.
                    // Every other batch, the batch owner's nested batch too,
                    // waits for a foreign owner, and a borrowed scope is one
                    // (spec/03 §4.1, §4.2 rule 3, #1223).
                    var owner = _borrowers.ContainsKey(caller)
                        ? 0
                        : ConflictingOwnerLocked(caller);
                    if (_borrowers.ContainsKey(caller) ||
                        (owner != 0 && WaitForOwnerLocked(caller, owner, ref waiting)))
                    {
                        // A cyclic batch borrows the target: its body may
                        // enqueue, but the target owner cannot resume
                        // draining until this borrowed scope exits.
                        _borrowedBatchDepth++;
                        _borrowers[caller] = _borrowers.TryGetValue(caller, out var depth) ? depth + 1 : 1;
                        borrowed = true;
                        entered = true;
                        break;
                    }
                    if (owner != 0) continue;
                    break;
                }
            }
            finally
            {
                EndWaitLocked(caller, ref waiting);
            }
            if (!_disposed && !_disposeRequested && !borrowed)
            {
                _batchOwnerThreadId = caller;
                _batchDepth++;
                entered = true;
            }
        }

        ExceptionDispatchInfo? callbackError = null;
        try { transaction(); }
        catch (Exception error) { callbackError = ExceptionDispatchInfo.Capture(error); }

        var shouldDrain = false;
        var shouldTerminateSubject = false;
        if (entered)
        {
            lock (_gate)
            {
                bool outermost;
                var borrowerLeft = false;
                if (borrowed)
                {
                    _borrowedBatchDepth--;
                    borrowerLeft = _borrowers[caller] == 1;
                    if (borrowerLeft) _borrowers.Remove(caller);
                    else _borrowers[caller]--;
                    outermost = _borrowedBatchDepth == 0;
                }
                else
                {
                    _batchDepth--;
                    outermost = _batchDepth == 0;
                    if (outermost) _batchOwnerThreadId = 0;
                }

                // The last batch owner or borrower to release the hub finishes
                // a requested disposal; with a drainer active, the drain's end
                // completes the subject (spec/03 §4.2 rule 3).
                if (outermost && _disposeRequested &&
                    _batchOwnerThreadId == 0 && _borrowedBatchDepth == 0)
                    shouldTerminateSubject = FinishDisposeLocked();

                if (outermost && !_disposed && _pending.Count > 0 &&
                    _batchOwnerThreadId == 0 && _borrowedBatchDepth == 0 &&
                    _drainerThreadId == 0)
                {
                    _drainerThreadId = caller;
                    shouldDrain = true;
                }
                // A borrower that leaves while other borrowers remain also
                // wakes the waiters: their edges to it go, and each one names
                // a current owner again (spec/03 §4.1 rule 4).
                if (outermost || borrowerLeft)
                    WakeWaitersLocked();
            }
        }

        if (shouldTerminateSubject) TerminateSubject();
        ExceptionDispatchInfo? drainError = null;
        if (shouldDrain)
        {
            try { DrainQueue(); }
            catch (Exception error) { drainError = ExceptionDispatchInfo.Capture(error); }
        }
        callbackError?.Throw();
        drainError?.Throw();
    }

    private void DrainQueue()
    {
        // R5.8: while native tracking is on, a delivery runs untracked, so an
        // observer never records into the frame of the code that sent.
        if (ReactiveGraph.NativeTracking && ReactiveGraph.IsTracking)
        {
            ReactiveGraph.Untracked(this, static hub => hub.DrainQueue());
            return;
        }
        var caller = Environment.CurrentManagedThreadId;
        var delivered = 0;
        var messageTypes = _developmentDiagnostics ? new HashSet<string>(StringComparer.Ordinal) : null;
        while (true)
        {
            IMessage? message = null;
            var stopDraining = false;
            var shouldTerminateSubject = false;
            lock (_gate)
            {
                if (!WaitForBorrowedScopesLocked(caller))
                {
                    // The exit of the last borrowed scope drains the queue and
                    // finishes a requested disposal (spec/03 §4.2).
                    _drainerThreadId = 0;
                    WakeWaitersLocked();
                    return;
                }
                if (_disposeRequested)
                    _ = FinishDisposeLocked();
                if (_disposed || _pending.Count == 0)
                {
                    shouldTerminateSubject = ReleaseDrainerLocked();
                    stopDraining = true;
                }
                else
                {
                    message = _pending.Dequeue();
                    _deliveryEpoch++;
                }
            }
            if (shouldTerminateSubject) TerminateSubject();
            if (stopDraining) return;
            messageTypes?.Add(message!.GetType().Name);
            try
            {
                _subject.OnNext(message!);
            }
            catch
            {
                try { AbandonPending(); }
                catch { /* preserve the original delivery failure */ }
                throw;
            }
            if (messageTypes is null) continue;
            delivered++;
            lock (_gate)
            {
                if (delivered < DevelopmentDrainLimit || _pending.Count == 0) continue;
                foreach (var pending in _pending)
                    messageTypes.Add(pending.GetType().Name);
            }
            var cycleError = new InvalidOperationException(
                $"MessageHub drain exceeded {DevelopmentDrainLimit} messages; " +
                $"possible publish cycle involving: " +
                $"{string.Join(", ", messageTypes.OrderBy(name => name, StringComparer.Ordinal))}");
            AbandonPending();
            throw cycleError;
        }
    }

    // The drainer's wait for the open borrowed scopes (spec/03 §4.2). Returns
    // true when no borrowed scope is open, or the hub is disposed, so the
    // drainer goes on. Returns false when the drainer must release the drain
    // to the exit of the last borrowed scope instead: its queue is empty
    // (rule 2), a disposal is requested, which that exit finishes and which
    // discards the queue, or its wait for a borrower would close a live
    // wait-for cycle (rule 5). In the last case the queued messages stay
    // queued, and that exit delivers them on the borrower's thread. Call
    // under _gate.
    private bool WaitForBorrowedScopesLocked(int caller)
    {
        var waiting = false;
        try
        {
            while (_borrowedBatchDepth > 0 && !_disposed)
            {
                if (_pending.Count == 0 || _disposeRequested) return false;
                var borrower = ForeignBorrowerLocked(caller);
                if (borrower == 0 || WaitForOwnerLocked(caller, borrower, ref waiting)) return false;
            }
            return true;
        }
        finally
        {
            EndWaitLocked(caller, ref waiting);
        }
    }

    private void AbandonPending()
    {
        var shouldTerminateSubject = false;
        lock (_gate)
        {
            _pending.Clear();
            shouldTerminateSubject = ReleaseDrainerLocked();
        }
        if (shouldTerminateSubject) TerminateSubject();
    }

    /// <summary>
    /// Releases the active drainer and atomically transfers terminal-stream
    /// ownership to it when disposal arrived during delivery.
    /// Caller must hold <see cref="_gate"/>.
    /// </summary>
    private bool ReleaseDrainerLocked()
    {
        if (_disposeRequested)
        {
            _disposeRequested = false;
            _disposed = true;
            _pending.Clear();
        }
        _drainerThreadId = 0;
        var shouldTerminateSubject = _disposed && !_subjectTerminationClaimed;
        if (shouldTerminateSubject) _subjectTerminationClaimed = true;
        WakeWaitersLocked();
        return shouldTerminateSubject;
    }

    private void TerminateSubject()
    {
        // Set before _subject completes, so a keyed call that sees the route live
        // never subscribes to a subject that is stopped or disposed.
        lock (_routeLock) _routeTerminated = true;
        try
        {
            _subject.OnCompleted();
        }
        finally
        {
            _subject.Dispose();
        }
    }

    /// <summary>Completes and disposes the underlying subject.</summary>
    public void Dispose()
    {
        var caller = Environment.CurrentManagedThreadId;
        var shouldTerminateSubject = false;
        lock (_gate)
        {
            if (_disposed || _disposeRequested) return;
            var waiting = false;
            try
            {
                while (!_disposed && !_disposeRequested)
                {
                    // A borrowed body records the intent for the exit of the
                    // last borrowed scope to finish.
                    var owner = _borrowers.ContainsKey(caller)
                        ? 0
                        : ConflictingOwnerLocked(caller);
                    if (_borrowers.ContainsKey(caller) ||
                        (owner != 0 && WaitForOwnerLocked(caller, owner, ref waiting)))
                    {
                        _disposeRequested = true;
                        WakeWaitersLocked();
                        return;
                    }
                    if (owner != 0) continue;
                    break;
                }
            }
            finally
            {
                EndWaitLocked(caller, ref waiting);
            }
            if (_disposed || _disposeRequested) return;
            shouldTerminateSubject = FinishDisposeLocked();
            WakeWaitersLocked();
        }
        if (shouldTerminateSubject) TerminateSubject();
    }

    // The one owner that a wait by caller names (spec/03 §4.1 rule 2): the
    // batch owner, then the drainer, then a borrower other than the caller.
    // Returns 0 when no other thread owns the hub.
    private int ConflictingOwnerLocked(int caller)
    {
        if (_batchOwnerThreadId != 0 && _batchOwnerThreadId != caller)
            return _batchOwnerThreadId;
        if (_drainerThreadId != 0 && _drainerThreadId != caller)
            return _drainerThreadId;
        return ForeignBorrowerLocked(caller);
    }

    // Test-only seam: whether thread has an open borrowed scope on this hub.
    internal bool IsBorrowerForTesting(int thread)
    {
        lock (_gate) return _borrowers.ContainsKey(thread);
    }

    private int ForeignBorrowerLocked(int caller)
    {
        if (_borrowedBatchDepth == 0) return 0;
        foreach (var borrower in _borrowers.Keys)
            if (borrower != caller) return borrower;
        return 0;
    }

    // Waits for one owner of the hub (its batch owner, drainer or a
    // borrower), unless the wait would close a live wait-for cycle in the
    // shared graph, which holds every lifecycle, container membership,
    // ownership and hub wait (ADR-0172). Returns true for such a cycle, so the
    // caller takes its escape instead of waiting. The caller's edge stays
    // across a wake while its owner still owns the hub; a woken waiter records
    // its wait again on every pass, naming a current owner. EndWaitLocked
    // removes the edge once the caller stops waiting.
    private bool WaitForOwnerLocked(int caller, int owner, ref bool waiting)
    {
        if (!WaitForGraph.Shared.TryBeginWait(_gate, owner, caller))
        {
            EndWaitLocked(caller, ref waiting);
            return true;
        }
        if (!waiting)
        {
            waiting = true;
            _registeredWaits++;
        }
        Monitor.Wait(_gate);
        return false;
    }

    // Removes the caller's wait edge on this hub, if it has one.
    private void EndWaitLocked(int caller, ref bool waiting)
    {
        if (!waiting) return;
        WaitForGraph.Shared.EndWait(caller);
        waiting = false;
        _registeredWaits--;
    }

    // Wakes every thread that waits for this hub. Edges to a thread that no
    // longer owns the hub go first, so no woken waiter keeps an edge to an
    // owner that no longer blocks it. Edges to a current owner (the drainer,
    // the batch owner or a borrower) stay. Once the hub is disposing, every
    // edge goes: no waiter waits for it again.
    private void WakeWaitersLocked()
    {
        if (_registeredWaits > 0)
        {
            if (_disposed || _disposeRequested) WaitForGraph.Shared.ReleaseWaiters(_gate);
            else WaitForGraph.Shared.ReleaseWaiters(_gate, _drainerThreadId, _batchOwnerThreadId, _borrowers);
        }
        Monitor.PulseAll(_gate);
    }

    private bool FinishDisposeLocked()
    {
        _disposeRequested = false;
        _disposed = true;
        _pending.Clear();
        if (_drainerThreadId != 0 || _subjectTerminationClaimed) return false;

        _subjectTerminationClaimed = true;
        return true;
    }

    // Test-only seams: the number of senders with a keyed subscriber, and whether
    // the router is subscribed to _subject.
    internal int KeyedSenderCountForTesting
    {
        get { lock (_routeLock) return _senderRoutes.Count; }
    }

    internal bool IsRouteAttachedForTesting
    {
        get { lock (_routeLock) return _routerSubscription is not null; }
    }

    IObservable<IMessage> ISenderRoutedMessageHub.MessagesFrom(object identity) => new SenderStream(this, identity);

    // Subscribes observer to the messages whose sender has the given identity
    // (spec/03 §3.7). On a terminated hub the call completes, as Messages does (rule 6).
    private IDisposable SubscribeSender(object identity, IObserver<IMessage> observer)
    {
        ThrowHelper.ThrowIfNull(observer, nameof(observer));
        lock (_routeLock)
        {
            if (!_routeTerminated)
            {
                if (!_senderRoutes.TryGetValue(identity, out var route))
                {
                    route = new SenderRoute();
                    _senderRoutes.Add(identity, route);
                }

                // _routeTerminated is set before _subject completes, so _subject is live here.
                _routerSubscription ??= _subject.Subscribe(new SenderRouter(this));
                var subscription = new IsolatedMessages(route.Subject)
                    .Subscribe(new JoinedObserver(this, Volatile.Read(ref _deliveryEpoch), observer));
                route.Subscribers++;
                return new SenderSubscription(this, identity, route, subscription);
            }
        }

        observer.OnCompleted();
        return System.Reactive.Disposables.Disposable.Empty;
    }

    // Removes one keyed subscription. The last one of a sender removes its entry,
    // and the last entry detaches the router (rule 5).
    private void ReleaseRoute(object identity, SenderRoute route)
    {
        lock (_routeLock)
        {
            route.Subscribers--;
            if (route.Subscribers == 0 && _senderRoutes.TryGetValue(identity, out var current) &&
                ReferenceEquals(current, route))
            {
                _senderRoutes.Remove(identity);
            }

            if (_senderRoutes.Count == 0)
            {
                // Disposed under the lock, so no new router attaches while the old one is still
                // subscribed and one message reaches both (#2785). An Rx Subject unsubscribe runs
                // no subscriber code, so no subscriber code runs under the lock.
                _routerSubscription?.Dispose();
                _routerSubscription = null;
            }
        }
    }

    // Hands a message to the subscribers keyed by its sender. A message from a
    // sender with no keyed subscriber runs no subscriber's code.
    private void RouteToSender(IMessage message)
    {
        var sender = message.SenderObject;
        SenderRoute? route = null;
        lock (_routeLock)
        {
            if (sender is not null) _senderRoutes.TryGetValue(sender, out route);
        }

        route?.Subject.OnNext(message);
    }

    // Completes every keyed subscriber when _subject completes (rule 6).
    private void CompleteRoutes(Exception? error)
    {
        SenderRoute[] routes;
        lock (_routeLock)
        {
            routes = _senderRoutes.Values.ToArray();
            _senderRoutes.Clear();
            _routerSubscription = null;
        }

        foreach (var route in routes)
        {
            if (error is null) route.Subject.OnCompleted();
            else route.Subject.OnError(error);
        }
    }

    private sealed class SenderStream(MessageHub hub, object identity) : IObservable<IMessage>
    {
        public IDisposable Subscribe(IObserver<IMessage> observer) => hub.SubscribeSender(identity, observer);
    }

    private sealed class SenderSubscription(MessageHub hub, object identity, SenderRoute route, IDisposable subscription)
        : IDisposable
    {
        private int _disposed;

        public void Dispose()
        {
            if (Interlocked.Exchange(ref _disposed, 1) != 0) return;
            subscription.Dispose();
            hub.ReleaseRoute(identity, route);
        }
    }

    // The one subscription to _subject. It hands each message to its sender's route.
    private sealed class SenderRouter(MessageHub hub) : IObserver<IMessage>
    {
        public void OnNext(IMessage value) => hub.RouteToSender(value);

        public void OnError(Exception error) => hub.CompleteRoutes(error);

        public void OnCompleted() => hub.CompleteRoutes(null);
    }

    // Gates one keyed subscriber. IsolatedMessages wraps it in an isolating observer,
    // so a throwing subscriber stays attached (HUB-007). A delivery in the epoch the
    // subscriber joined in is not for it: the subscriber subscribed during that
    // delivery (rule 4).
    private sealed class JoinedObserver(MessageHub hub, long joinEpoch, IObserver<IMessage> inner) : IObserver<IMessage>
    {
        public void OnNext(IMessage value)
        {
            if (Volatile.Read(ref hub._deliveryEpoch) > joinEpoch) inner.OnNext(value);
        }

        public void OnError(Exception error) => inner.OnError(error);

        public void OnCompleted() => inner.OnCompleted();
    }

    private sealed class SenderRoute
    {
        public Subject<IMessage> Subject { get; } = new();

        public int Subscribers { get; set; }
    }

    // Reference equality for the route keys, as ReferenceEqualityComparer on netstandard2.0.
    private sealed class IdentityComparer : IEqualityComparer<object>
    {
        public new bool Equals(object? x, object? y) => ReferenceEquals(x, y);

        public int GetHashCode(object obj) => RuntimeHelpers.GetHashCode(obj);
    }

    private sealed class IsolatedMessages(Subject<IMessage> subject) : IObservable<IMessage>
    {
        public IDisposable Subscribe(IObserver<IMessage> observer)
        {
            ThrowHelper.ThrowIfNull(observer, nameof(observer));
            try
            {
                return subject.Subscribe(new IsolatingObserver(observer));
            }
            catch (ObjectDisposedException)
            {
                // A late subscriber after Dispose completes only, and the
                // subscribe call does not raise (spec/01 §4, ADR-0310).
                observer.OnCompleted();
                return System.Reactive.Disposables.Disposable.Empty;
            }
        }
    }

    private sealed class IsolatingObserver(IObserver<IMessage> inner) : IObserver<IMessage>
    {
        public void OnNext(IMessage value)
        {
            try { inner.OnNext(value); }
            catch { /* isolate the failing subscriber per HUB-007; keep it attached */ }
        }

        public void OnError(Exception error) => inner.OnError(error);

        public void OnCompleted()
        {
            try { inner.OnCompleted(); }
            catch { /* stream-fed: discard the completion failure and keep completing the others (spec/03 §3.6) */ }
        }
    }
}
