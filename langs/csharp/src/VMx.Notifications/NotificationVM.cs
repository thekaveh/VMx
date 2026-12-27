using System.ComponentModel;
using System.Reactive.Concurrency;
using System.Reactive.Linq;
using System.Runtime.ExceptionServices;
using System.Windows.Input;
using VMx.Commands;
using VMx.Reactive;

namespace VMx.Notifications;

/// <summary>
/// Render-side ViewModel for a <see cref="Notification"/>.
/// Exposes UI-bindable state (Opacity, RemainingTime, IsResolved, DismissCommand)
/// and auto-dismisses with <see cref="NotificationReaction.Approve"/> when
/// <see cref="Lifespan"/> expires.
///
/// <para>
/// Implements <see cref="INotifyPropertyChanged"/> so binding views repaint the
/// decaying state (spec/16-notifications.md §6): <see cref="IsResolved"/> always raises a change on
/// resolution, and — when a <c>tickInterval</c> is supplied to the constructor —
/// <see cref="RemainingTime"/> and <see cref="Opacity"/> raise periodic changes
/// while the notification fades. Without a tick interval the two time-varying
/// properties remain poll-only (no extra scheduler work for callers that do not
/// bind the fade), preserving the previous behaviour.
/// </para>
///
/// See spec/16-notifications.md §NotificationVM and ADR-0031.
/// </summary>
public class NotificationVM : IDisposable, INotifyPropertyChanged, INativeNodeSource
{
    private readonly object _gate = new();
    private readonly INotificationHub _hub;
    private readonly IScheduler _scheduler;
    private readonly TimeSpan _lifespan;
    private readonly TimeSpan _tickInterval;
    private readonly bool _emitsDecayTicks;
    private readonly bool _expires;
    private readonly DateTimeOffset _start;
    private IDisposable? _timerSub;
    private IDisposable? _pendingSub;
    private IDisposable? _tickSub;
    private bool _isResolved;
    private bool _disposed;
    private TimeSpan? _keptRemaining;

    // Set when the lifespan timer fires; the remaining time is then zero.
    private volatile bool _expired;

    /// <summary>
    /// Creates a <see cref="NotificationVM"/>.
    /// </summary>
    /// <param name="notification">The notification to render.</param>
    /// <param name="hub">Hub used to resolve the notification.</param>
    /// <param name="scheduler">Scheduler for time advancement. Inject a TestScheduler in tests.</param>
    /// <param name="lifespan">Override the default 60-second lifespan.</param>
    /// <param name="tickInterval">
    /// Optional cadence at which <see cref="RemainingTime"/> and
    /// <see cref="Opacity"/> raise <see cref="PropertyChanged"/> while the
    /// notification fades, so a binding view repaints the decay (spec/16-notifications.md §6). When
    /// <see langword="null"/> (the default) the two properties are poll-only and
    /// no recurring scheduler work is incurred. <see cref="IsResolved"/> raises a
    /// change on resolution regardless.
    /// </param>
    public NotificationVM(
        Notification notification,
        INotificationHub hub,
        IScheduler scheduler,
        TimeSpan? lifespan = null,
        TimeSpan? tickInterval = null)
        : this(notification, hub, scheduler, lifespan, tickInterval, expires: true)
    {
    }

    private NotificationVM(
        Notification notification,
        INotificationHub hub,
        IScheduler scheduler,
        TimeSpan? lifespan,
        TimeSpan? tickInterval,
        bool expires)
    {
        Notification = notification ?? throw new ArgumentNullException(nameof(notification));
        _hub = hub ?? throw new ArgumentNullException(nameof(hub));
        _scheduler = scheduler ?? throw new ArgumentNullException(nameof(scheduler));
        _lifespan = lifespan ?? TimeSpan.FromSeconds(60);
        _tickInterval = tickInterval ?? TimeSpan.Zero;
        _expires = expires;
        _emitsDecayTicks = expires && _tickInterval > TimeSpan.Zero && _lifespan > TimeSpan.Zero;
        _start = _scheduler.Now;

        // Every owned command reports CanExecute false from the start of
        // Dispose() (spec/16 §6.2, ADR-0196).
        DismissCommand = RelayCommand.Builder()
            .Task(Dismiss)
            .Predicate(() => !IsDisposed)
            .Build();

        // Schedule auto-dismiss at Lifespan expiry. The scheduler MUST be
        // asynchronous (the production default is): a synchronous scheduler
        // would block this constructor for the whole lifespan and invoke the
        // virtual OnExpire on a partially-constructed derived instance.
        // A WithoutExpiry VM arms no lifespan timer (spec/16 §6, ADR-0320).
        if (expires)
            AttachSubscription(
                ref _timerSub,
                _scheduler.Schedule(_lifespan, Expire));

        // VMX-135: when a tick cadence is requested, periodically raise
        // PropertyChanged for the decaying state so bound views repaint the
        // fade-out. The recurring action self-terminates once the notification
        // resolves, is disposed, or the decay completes (RemainingTime hits 0).
        if (_emitsDecayTicks)
            AttachSubscription(
                ref _tickSub,
                _scheduler.Schedule(_tickInterval, DecayTick));

        // Subscribe to hub Pending: if our notification was present and then disappears
        // (external resolve), stop the timer and mark resolved.
        AttachSubscription(
            ref _pendingSub,
            hub.Pending
                .SkipWhile(list => !list.Contains(notification))
                .Skip(1)
                .Where(list => !list.Contains(notification))
                .Take(1)
                .Subscribe(_ => NotificationNodes.Publish(
                    null, this, static self => self.ResolveExternally(), streamFed: true)));
    }

    /// <summary>
    /// Creates a <see cref="NotificationVM"/> that never auto-dismisses
    /// (spec/16-notifications.md §6, ADR-0320). It arms no lifespan timer and no
    /// decay tick. <see cref="Lifespan"/> is the 60-second default,
    /// <see cref="RemainingTime"/> always equals it and <see cref="Opacity"/> is
    /// always 1.0, until the notification is resolved by the application or the user.
    /// </summary>
    /// <param name="notification">The notification to render.</param>
    /// <param name="hub">Hub used to resolve the notification.</param>
    /// <param name="scheduler">Scheduler for time advancement. Inject a TestScheduler in tests.</param>
    /// <returns>A view-model that stays at full opacity.</returns>
    public static NotificationVM WithoutExpiry(
        Notification notification,
        INotificationHub hub,
        IScheduler scheduler)
        => new(notification, hub, scheduler, null, null, expires: false);

    /// <summary>The notification datum consumed by this VM.</summary>
    public Notification Notification { get; }

    /// <summary>Configured lifespan (default 60 s).</summary>
    public TimeSpan Lifespan => _lifespan;

    // IsResolved and RemainingTime are native nodes of registered reactive
    // state (R15.1), and Opacity reads the node of RemainingTime. A resolution
    // commits both before the hub resolves, and a decay tick commits
    // RemainingTime before its first raise (R15.2). Inside an evaluation frame
    // a resolution or a disposal is refused (R5.7).

    private static readonly string[] s_resolution = [nameof(IsResolved), nameof(RemainingTime)];
    private static readonly string[] s_decay = [nameof(RemainingTime)];

    private void TrackNative(string name)
    {
        if (NotificationNodes.Active && !IsDisposed) NotificationNodes.Track(this, name);
    }

    bool INativeNodeSource.TrackNativeNode(string name)
    {
        if (name is not (nameof(IsResolved) or nameof(RemainingTime) or nameof(Opacity))) return false;
        TrackNative(name == nameof(IsResolved) ? nameof(IsResolved) : nameof(RemainingTime));
        return true;
    }

    /// <summary>
    /// Time remaining until auto-dismiss. Decays to <see cref="TimeSpan.Zero"/>.
    /// Keeps its value from the first resolution or disposal (ADR-0197).
    /// </summary>
    public TimeSpan RemainingTime
    {
        get
        {
            TrackNative(nameof(RemainingTime));
            lock (_gate)
            {
                if (_keptRemaining is { } kept) return kept;
            }
            return ComputeRemaining();
        }
    }

    /// <summary>
    /// Opacity derived as <c>RemainingTime / Lifespan</c>, clamped to [0.0, 1.0].
    /// Linear decay from 1.0 to 0.0 over <see cref="Lifespan"/>.
    /// </summary>
    public double Opacity
    {
        get
        {
            if (_lifespan.TotalMilliseconds <= 0.0) return 0.0;
            var ratio = RemainingTime.TotalMilliseconds / _lifespan.TotalMilliseconds;
            return Math.Min(1.0, Math.Max(0.0, ratio));
        }
    }

    /// <summary>True once the notification has been resolved (manually or by timer).</summary>
    public bool IsResolved
    {
        get
        {
            TrackNative(nameof(IsResolved));
            lock (_gate)
                return _isResolved;
        }
    }

    /// <summary>
    /// Resolves the notification with <see cref="NotificationReaction.Approve"/>
    /// and cancels the lifespan timer.
    /// </summary>
    public ICommand DismissCommand { get; }

    /// <inheritdoc/>
    public event PropertyChangedEventHandler? PropertyChanged;

    /// <summary>
    /// Notifies the VM that the hub has resolved the notification externally.
    /// Sets <see cref="IsResolved"/> and cancels the timer.
    /// </summary>
    public void NotifyExternalResolve()
        => NotificationNodes.Publish(
            "NotifyExternalResolve()", this, static self => self.ResolveExternally(), streamFed: false);

    private void ResolveExternally()
    {
        if (!TryClaimResolution(out var timerSub, out var tickSub)) return;
        DisposeResolutionSubscriptions(timerSub, tickSub);
        RaiseResolvedChanges();
    }

    /// <inheritdoc/>
    public void Dispose()
        => NotificationNodes.Publish("Dispose()", this, static self => self.Dispose(true), streamFed: false);

    /// <summary>Subclasses override to perform additional dispose work.</summary>
    protected virtual void Dispose(bool disposing)
    {
        IDisposable? timerSub = null;
        IDisposable? pendingSub = null;
        IDisposable? tickSub = null;
        lock (_gate)
        {
            if (_disposed) return;
            _disposed = true;
            _keptRemaining ??= ComputeRemaining();
            if (!disposing) return;

            timerSub = _timerSub;
            _timerSub = null;
            pendingSub = _pendingSub;
            _pendingSub = null;
            tickSub = _tickSub;
            _tickSub = null;
        }

        NotificationNodes.Drop(this);

        // Best-effort teardown: a throwing subscription disposal must not skip the
        // rest. Run every step, then rethrow the first failure.
        ExceptionDispatchInfo? firstError = null;
        if (timerSub is not null) CaptureDisposalFailure(ref firstError, timerSub.Dispose);
        if (pendingSub is not null) CaptureDisposalFailure(ref firstError, pendingSub.Dispose);
        if (tickSub is not null) CaptureDisposalFailure(ref firstError, tickSub.Dispose);
        if (DismissCommand is IDisposable d) CaptureDisposalFailure(ref firstError, d.Dispose);
        firstError?.Throw();
    }

    /// <summary>
    /// True from the start of <see cref="Dispose()"/>. The owned commands read it
    /// in their predicates (spec/16 §6.2, ADR-0196).
    /// </summary>
    private protected bool IsDisposed
    {
        get
        {
            lock (_gate)
                return _disposed;
        }
    }

    /// <summary>Runs one teardown step, keeping the first failure for a later rethrow.</summary>
    private protected static void CaptureDisposalFailure(ref ExceptionDispatchInfo? firstError, Action action)
    {
        try { action(); }
        catch (Exception error) { firstError ??= ExceptionDispatchInfo.Capture(error); }
    }

    /// <summary>
    /// Periodic decay tick (spec/16-notifications.md §6): raises
    /// <see cref="PropertyChanged"/> for the
    /// time-varying state and reschedules until the notification resolves, is
    /// disposed, or the decay completes.
    /// </summary>
    private void DecayTick(Action<TimeSpan> recurse)
        => NotificationNodes.Publish(
            null, (Self: this, Recurse: recurse), static s => s.Self.PublishDecay(s.Recurse), streamFed: true);

    private void PublishDecay(Action<TimeSpan> recurse)
    {
        lock (_gate)
        {
            if (_disposed || _isResolved) return;
        }
        NotificationNodes.Commit(this, s_decay);
        // Each raise has its own boundary, so a failing handler still lets the
        // tick reschedule (spec/16 §6, ADR-0257).
        RunTimerAction(() => RaisePropertyChanged(nameof(RemainingTime)));
        RunTimerAction(() => RaisePropertyChanged(nameof(Opacity)));
        if (RemainingTime > TimeSpan.Zero)
            recurse(_tickInterval);
    }

    /// <summary>
    /// Runs one lifespan or decay-tick step on the scheduler. A failure from a
    /// <c>Pending</c> subscriber or a <see cref="PropertyChanged"/> handler is a
    /// stream-fed failure (spec/16 §6, ADR-0257): it is discarded here, so it never
    /// reaches the scheduler.
    /// </summary>
    private static void RunTimerAction(Action action)
    {
        try { action(); }
        catch { /* stream-fed route: discard the failure (spec/16 §6, ADR-0257) */ }
    }

    /// <summary>Raises <see cref="PropertyChanged"/> for the resolved + decay state.</summary>
    private void RaiseResolvedChanges()
    {
        RaisePropertyChanged(nameof(IsResolved));
        RaisePropertyChanged(nameof(RemainingTime));
        RaisePropertyChanged(nameof(Opacity));
    }

    /// <summary>Raises <see cref="PropertyChanged"/> for the named property.</summary>
    protected void RaisePropertyChanged(string propertyName)
        => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(propertyName));

    /// <summary>
    /// Called when the lifespan timer fires.
    /// Default: auto-dismiss with Approve. The default body contains a failure
    /// from its <see cref="PropertyChanged"/> handlers and <c>Pending</c> subscribers
    /// (spec/16 §6, ADR-0257). An override is not contained: its failure reaches the
    /// scheduler, as it did before ADR-0257.
    /// ConfirmationVM overrides to suppress auto-dismiss.
    /// </summary>
    protected virtual void OnExpire() => RunTimerAction(() => NotificationNodes.Publish(
        null, this, static self => self.ResolveAs(NotificationReaction.Approve), streamFed: true));

    /// <summary>Marks the lifespan as spent, then runs <see cref="OnExpire"/>.</summary>
    private void Expire()
    {
        _expired = true;
        OnExpire();
    }

    /// <summary>
    /// Resolves the notification with Approve and cancels the timer.
    /// Idempotent: subsequent calls are no-ops.
    /// </summary>
    protected void Dismiss()
        => NotificationNodes.Publish(
            "Dismiss()", this, static self => self.ResolveAs(NotificationReaction.Approve), streamFed: false);

    /// <summary>
    /// Resolves the notification with the given <paramref name="reaction"/>
    /// and cancels the timer. Idempotent.
    /// </summary>
    protected void ResolveWith(NotificationReaction reaction)
        => NotificationNodes.Publish(
            "ResolveWith()", (Self: this, Reaction: reaction), static s => s.Self.ResolveAs(s.Reaction), streamFed: false);

    private void ResolveAs(NotificationReaction reaction)
    {
        if (!TryClaimResolution(out var timerSub, out var tickSub)) return;
        DisposeResolutionSubscriptions(timerSub, tickSub);
        // The IsResolved change is raised even when the hub resolve throws (ADR-0257).
        // The failure still reaches a DismissCommand caller; the default OnExpire contains it.
        // If a handler also throws in the finally, that handler's exception replaces this one
        // (ADR-0257, Consequences).
        try { _hub.Resolve(Notification, reaction); }
        finally { RaiseResolvedChanges(); }
    }

    /// <summary>
    /// Atomically claims the unresolved, undisposed terminal state. External
    /// callbacks and subscription disposal happen after the lock is released.
    /// </summary>
    private bool TryClaimResolution(out IDisposable? timerSub, out IDisposable? tickSub)
    {
        lock (_gate)
        {
            if (_disposed || _isResolved)
            {
                timerSub = null;
                tickSub = null;
                return false;
            }

            _isResolved = true;
            _keptRemaining ??= ComputeRemaining();
            timerSub = _timerSub;
            _timerSub = null;
            tickSub = _tickSub;
            _tickSub = null;
        }
        NotificationNodes.Commit(this, s_resolution);
        return true;
    }

    /// <summary>
    /// Reads the remaining time from the scheduler clock. Returns zero once the
    /// timer has fired, because a real timer can fire before the clock reaches
    /// expiry (ADR-0197). A clock that reads before the start instant counts as the
    /// start instant, so the result stays within [0, Lifespan] (ADR-0262).
    /// A VM that does not expire keeps <see cref="Lifespan"/> (ADR-0320).
    /// </summary>
    private TimeSpan ComputeRemaining()
    {
        if (!_expires) return _lifespan;
        if (_expired) return TimeSpan.Zero;
        var elapsed = _scheduler.Now - _start;
        if (elapsed < TimeSpan.Zero) elapsed = TimeSpan.Zero;
        var remaining = _lifespan - elapsed;
        return remaining > TimeSpan.Zero ? remaining : TimeSpan.Zero;
    }

    /// <summary>
    /// Stores a constructor-created subscription under the same gate as terminal
    /// claims. If a callback reached a terminal state before its scheduling or
    /// subscription API returned, the late handle is disposed instead.
    /// </summary>
    private void AttachSubscription(
        ref IDisposable? target,
        IDisposable subscription)
    {
        var disposeImmediately = false;
        lock (_gate)
        {
            if (_disposed || _isResolved)
                disposeImmediately = true;
            else
                target = subscription;
        }

        if (disposeImmediately)
            subscription.Dispose();
    }

    private static void DisposeResolutionSubscriptions(
        IDisposable? timerSub,
        IDisposable? tickSub)
    {
        timerSub?.Dispose();
        tickSub?.Dispose();
    }
}
