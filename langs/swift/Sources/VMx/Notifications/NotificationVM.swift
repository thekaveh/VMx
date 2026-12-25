//
// NotificationVM — render-side ViewModel for a Notification.
//
// See spec/16-notifications.md §6 and ADR-0031.
//
// Consumes a `Notification` and exposes UI-bindable state with a timed
// auto-dismiss lifecycle, driven by an injected `NotificationScheduler`
// (`DispatchQueue.main` or `RunLoop.main` in an app, `VirtualTimeScheduler` in
// tests; #1347):
//
//   - `opacity` decays linearly 1.0 → 0.0 over `lifespan` as the scheduler's
//     `now` advances (NOTIF-011).
//   - at expiry (`now` reaches `start + lifespan`) the VM auto-resolves the hub
//     notification with `.approve` (NOTIF-012); `ConfirmationVM` opts out.
//   - `dismissCommand` resolves `.approve` and cancels the timer (NOTIF-014).
//   - an external `hub.resolve(...)` is observed via `hub.pending` and flips
//     `isResolved` + cancels the timer (NOTIF-015).
//   - `remaining` and `opacity` keep their values from the first resolution
//     or disposal (NOTIF-019, ADR-0197).
//
// Time unit: SECONDS (`TimeInterval`) throughout — `lifespan`, `remaining`, and
// the scheduler all measure seconds, so a `lifespan` of 10 advanced to 5 yields
// `opacity` 0.5. `propertyChanged` emits Swift-idiomatic property names
// (`"isResolved"`, `"remaining"`, `"opacity"`).
//
// Threading: the expiry and decay-tick timers run where the scheduler runs its
// work. The VM has no lock, so pass a serial scheduler on the thread that uses
// the VM, such as `DispatchQueue.main` for a main-thread UI.
//
// Registered reactive state (phase 3b, behind the internal switch):
// `isResolved` and `remaining` are native nodes, and `opacity` reads the node
// of `remaining` (R15.1). A resolution commits both before the hub resolves,
// and a decay tick commits `remaining` before its first emission (R15.2).
// Inside an evaluation frame a resolution or a disposal traps (R5.7).
//
// `open` (not `final`): `ConfirmationVM` subclasses it and overrides
// `armsExpiryTimer()` / `onExpire()` / `dispose()`.
//
import Combine
import Foundation

open class NotificationVM {

    // MARK: - Stored state

    private let notificationRef: Notification
    private let hub: NotificationHubProtocol
    /// The injected scheduler, measured from construction; opacity decay and
    /// the expiry timer are relative to that instant.
    private let clock: NotificationClock
    private let tickInterval: TimeInterval
    private let emitsDecayTicks: Bool

    private let propertyChangedSubject = PassthroughSubject<String, Never>()

    private var resolved = false
    /// Set first by `dispose()`. The owned commands read it, so each reports
    /// `canExecute() == false` from the start of disposal (spec/16 §6.2).
    private(set) var disposed = false
    /// `remaining` kept from the first resolution or disposal (ADR-0197).
    private var keptRemaining: TimeInterval?
    /// Set when the lifespan timer fires; `remaining` is then 0 (ADR-0197).
    private var expired = false
    private var timerCancellable: AnyCancellable?
    private var tickCancellable: AnyCancellable?
    private var pendingCancellable: AnyCancellable?
    /// The native nodes (R15.1, ReactiveObjectNodes.swift).
    var _reactiveNatives = ReactiveObjectNatives()

    // MARK: - Public surface

    /// Configured lifespan in seconds (default 60). Read-only.
    public let lifespan: TimeInterval

    /// Resolves with `.approve` and cancels the timer. Idempotent.
    public let dismissCommand: RelayCommand

    /// - Parameter scheduler: Drives the lifespan and decay-tick timers. Pass
    ///   a real-time scheduler such as `DispatchQueue.main` in an app, and a
    ///   `VirtualTimeScheduler` in tests. The timers run on this scheduler.
    public init<S: NotificationScheduler>(
        notification: Notification,
        hub: NotificationHubProtocol,
        scheduler: S,
        lifespan: TimeInterval = 60,
        tickInterval: TimeInterval = 0
    ) {
        self.notificationRef = notification
        self.hub = hub
        self.clock = NotificationClock(scheduler)
        self.lifespan = lifespan
        self.tickInterval = tickInterval
        self.emitsDecayTicks = tickInterval > 0 && lifespan > 0

        // Build the dismiss command via a weak local so we never reference
        // `self` before initialization completes. `weakSelf` is assigned after
        // every stored property is set (below).
        weak var weakSelf: NotificationVM?
        self.dismissCommand = RelayCommand.builder()
            .task { weakSelf?.dismiss() }
            .predicate { !(weakSelf?.disposed ?? false) }
            .untrackedPredicate()
            .build()
        weakSelf = self  // self fully initialized — safe to use below

        // Arm the lifespan expiry timer unless a subclass opts out (e.g.
        // ConfirmationVM never auto-resolves). `armsExpiryTimer()` is an open
        // hook resolved via dynamic dispatch, so the subclass override runs.
        if armsExpiryTimer() {
            self.timerCancellable = clock.schedule(lifespan) { [weak self] in
                self?.expire()
            }
        }

        // Detect EXTERNAL resolution via the hub's pending stream (NOTIF-015):
        //   drop(while:)  — ignore snapshots until the notification first appears
        //   dropFirst()   — drop that first "present" snapshot
        //   filter        — keep only "gone" snapshots
        //   prefix(1)     — fire on the first "gone" snapshot, then complete
        let target = notification
        self.pendingCancellable = hub.pending
            .drop(while: { !$0.contains { $0 === target } })
            .dropFirst()
            .filter { !$0.contains { $0 === target } }
            .prefix(1)
            .sink { [weak self] _ in
                ReactiveLibrary.run(.publication) { self?.notifyExternalResolve() }
            }

        if emitsDecayTicks { scheduleDecayTick() }
    }

    /// Builds a notification VM that never auto-dismisses. It arms no lifespan
    /// timer and no decay tick, its `lifespan` is the 60 s default, and its
    /// `remaining` equals `lifespan`, so `opacity` is 1.0 at every read, also
    /// after resolution or disposal. It stays pending until the user or the
    /// application resolves it (spec/16 §6, NOTIF-026).
    ///
    /// - Parameter scheduler: The scheduler the VM is built on. It arms nothing
    ///   on it, so a test can advance a virtual clock past the lifespan.
    public static func withoutExpiry<S: NotificationScheduler>(
        notification: Notification,
        hub: NotificationHubProtocol,
        scheduler: S
    ) -> NotificationVM {
        NoExpiryNotificationVM(notification: notification, hub: hub, scheduler: scheduler)
    }

    // ── Public properties ───────────────────────────────────────────────────

    /// The notification datum consumed by this VM.
    public var notification: Notification { notificationRef }

    /// INPC-style change-notification stream: emits the name of each property
    /// whose value changed (`"isResolved"`, and — when a tick interval is
    /// configured — `"remaining"` / `"opacity"` as the notification fades).
    public var propertyChanged: AnyPublisher<String, Never> {
        propertyChangedSubject.eraseToAnyPublisher()
    }

    /// Remaining time in seconds, decaying toward 0 via the injected scheduler.
    /// Keeps its value from the first resolution or disposal (NOTIF-019).
    public var remaining: TimeInterval {
        _tracked("remaining", keptRemaining ?? computeRemaining())
    }

    /// Reads the remaining time from the scheduler clock. Returns 0 once the
    /// timer has fired, because the clock can read a little before expiry
    /// (ADR-0197). A clock that reads before the start instant counts as the
    /// start instant, so the result stays within [0, lifespan] (ADR-0262).
    private func computeRemaining() -> TimeInterval {
        if expired { return 0 }
        let r = lifespan - Swift.max(0, clock.elapsed())
        return r > 0 ? r : 0
    }

    /// Opacity derived as `remaining / lifespan`, clamped to `[0.0, 1.0]`.
    /// Linear decay from 1.0 to 0.0 over `lifespan`.
    public var opacity: Double {
        guard lifespan > 0 else { return 0.0 }
        return Swift.max(0.0, Swift.min(1.0, remaining / lifespan))
    }

    /// `true` once the notification has been resolved (manually, by the timer,
    /// or externally via the hub).
    public var isResolved: Bool { _tracked("isResolved", resolved) }

    // ── Public methods ──────────────────────────────────────────────────────

    /// Disposes resources: cancels the timer, the pending subscription, the
    /// decay tick, and the dismiss command, then completes `propertyChanged`.
    /// Every owned command reports `canExecute() == false` from the start of
    /// this call, also inside its disposal notifications (spec/16 §6.2).
    public func dispose() {
        ReactiveLibrary.trapping("dispose()", .publication) {
            if disposed { return }
            disposed = true
            keepRemaining()
            _releaseNativeNodes()
            timerCancellable?.cancel()
            timerCancellable = nil
            tickCancellable?.cancel()
            tickCancellable = nil
            pendingCancellable?.cancel()
            pendingCancellable = nil
            dismissCommand.dispose()
            propertyChangedSubject.send(completion: .finished)
        }
    }

    // ── Open hooks (subclass override points) ────────────────────────────────

    /// Whether this VM arms the lifespan expiry timer at construction.
    /// Default `true` (auto-dismiss). `ConfirmationVM` overrides to `false`.
    /// Called from `init`; overrides must not read subclass-initialized state.
    open func armsExpiryTimer() -> Bool { true }

    /// Called when the lifespan timer fires. Default: auto-dismiss with
    /// `.approve`. `ConfirmationVM` overrides to a no-op.
    open func onExpire() { dismiss() }

    // ── Resolution helpers (callable by subclasses) ──────────────────────────

    /// Resolves the hub with `.approve` and cancels the timer. Idempotent.
    public func dismiss() {
        ReactiveLibrary.trapping("dismiss()", .publication) {
            markResolved(reaction: .approve, notifyHub: true)
        }
    }

    /// Resolves the hub with `reaction` and cancels the timer. Idempotent.
    /// Used by `ConfirmationVM`'s approve/reject commands.
    public func resolveWith(_ reaction: NotificationReaction) {
        ReactiveLibrary.trapping("resolveWith(_:)", .publication) {
            markResolved(reaction: reaction, notifyHub: true)
        }
    }

    // ── Private ──────────────────────────────────────────────────────────────

    /// Marks the lifespan as spent, then runs the `onExpire()` hook.
    private func expire() {
        expired = true
        onExpire()
    }

    /// Observed external resolution: flip `isResolved` and cancel the timer
    /// WITHOUT re-notifying the hub (it already resolved). Idempotent.
    private func notifyExternalResolve() {
        markResolved(reaction: nil, notifyHub: false)
    }

    /// Single resolution path. The `resolved` guard makes every entry point
    /// (dismiss / command / timer / external) resolve exactly once — so a timer
    /// firing after a manual dismiss, or the pending-stream echo of the VM's own
    /// `hub.resolve`, is a no-op.
    private func markResolved(reaction: NotificationReaction?, notifyHub: Bool) {
        // A disposed VM's later resolution paths are inert (DISP-004).
        if resolved || disposed { return }
        resolved = true
        keepRemaining()
        _commitNative(["isResolved", "remaining"])
        timerCancellable?.cancel()
        timerCancellable = nil
        tickCancellable?.cancel()
        tickCancellable = nil
        if notifyHub, let reaction {
            hub.resolve(notificationRef, reaction)
        }
        raiseResolvedChanges()
    }

    /// Keeps `remaining` (and so `opacity`) from the first resolution or
    /// disposal; later calls are no-ops (ADR-0197).
    private func keepRemaining() {
        if keptRemaining == nil { keptRemaining = computeRemaining() }
    }

    private func scheduleDecayTick() {
        tickCancellable = clock.schedule(tickInterval) { [weak self] in
            guard let self, !self.disposed, !self.resolved else { return }
            ReactiveLibrary.run(.publication) {
                self._commitNative(["remaining"])
                self.raisePropertyChanged("remaining")
                self.raisePropertyChanged("opacity")
            }
            if self.remaining > 0 { self.scheduleDecayTick() }
        }
    }

    private func raisePropertyChanged(_ name: String) {
        guard !disposed else { return }
        propertyChangedSubject.send(name)
    }

    private func raiseResolvedChanges() {
        raisePropertyChanged("isResolved")
        raisePropertyChanged("remaining")
        raisePropertyChanged("opacity")
    }
}

extension NotificationVM: ReactiveNamedNatives {
    static var _reactiveNativeNames: [String: String] { ReactiveNatives.notification }
}

/// The VM behind `NotificationVM.withoutExpiry`: no expiry timer, and a
/// `remaining` that stays at the lifespan (spec/16 §6, NOTIF-026).
private final class NoExpiryNotificationVM: NotificationVM {
    override func armsExpiryTimer() -> Bool { false }

    override public var remaining: TimeInterval { lifespan }
}
