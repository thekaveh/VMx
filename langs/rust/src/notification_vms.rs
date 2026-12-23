//! Notification and confirmation view-models.
//!
//! Spec: `spec/16-notifications.md`; ADR-0211.

use super::{lock, Arc, Mutex};
use super::{
    DelayedTask, Notification, NotificationHub, NotificationReaction, RelayCommand, Scheduler,
    Subscription, SystemScheduler, ValueStream,
};
use crate::reactive::{library_operation, mutation_or, Natives, OperationKind, ReadSource};
use crate::{ReadOnlyValueStream, VmxResult};
use std::time::Duration;

/// The native nodes of the notification view-models: the names that
/// `property_changes` announces, so R15.1 makes them nodes (outside its
/// table; #2168). The clock moves `remaining_time_ms` and `opacity` between
/// announcements, so their nodes follow the announcements (each decay tick
/// and the first resolution), not the clock.
const IS_RESOLVED: &str = "is_resolved";
const REMAINING_TIME_MS: &str = "remaining_time_ms";
const OPACITY: &str = "opacity";
const NATIVES: &[&str] = &[IS_RESOLVED, REMAINING_TIME_MS, OPACITY];

/// Shared resolution, disposal and lifespan state of one rendered
/// notification.
///
/// The VM and its commands hold clones of this state. The state never holds a
/// command, and the expiry action and the hub subscription hold it weakly, so
/// a kept command or a queued timer does not keep a reference cycle alive.
///
/// Lock order: the flags lock, then the hub state lock. The hub never calls
/// out while it holds its state lock, so no path takes them the other way. No
/// lock is held while the VM calls the scheduler.
#[derive(Clone)]
struct NotificationState {
    shared: Arc<NotificationShared>,
}

struct NotificationShared {
    notification: Notification,
    hub: NotificationHub,
    flags: Mutex<NotificationFlags>,
    scheduler: Arc<dyn Scheduler>,
    /// `scheduler.now()` at construction.
    start: Duration,
    lifespan_ms: u64,
    expiry_kind: Expiry,
    /// The lifespan timer. Only an `Expiry::AutoDismiss` VM arms it (spec/16 §7).
    expiry: DelayedTask,
    /// The decay tick that `with_tick_interval` arms. It stops at the first
    /// resolution or disposal.
    tick: DelayedTask,
    /// Hot: a subscriber sees the names sent after it subscribes.
    changes: ValueStream<&'static str>,
    /// Observes hub resolutions, so the clock stops at an external
    /// resolution, not at the next read (ADR-0197).
    hub_subscription: Mutex<Option<Subscription>>,
    natives: Natives,
}

#[derive(Default)]
struct NotificationFlags {
    resolved: bool,
    disposed: bool,
    /// The remaining time kept at the first resolution or disposal.
    kept_remaining_ms: Option<u64>,
}

/// How the lifespan of a notification ends (spec/16 §6, §7).
enum Expiry {
    /// The lifespan timer resolves the notification with `Approve`.
    AutoDismiss,
    /// The lifespan runs out but the notification stays pending (`ConfirmationVm`).
    KeepPending,
    /// No lifespan timer and no decay tick: the remaining time stays at the
    /// lifespan (`NotificationVm::without_expiry`, NOTIF-026).
    Never,
}

impl NotificationState {
    fn new(
        notification: Notification,
        hub: NotificationHub,
        scheduler: Arc<dyn Scheduler>,
        lifespan_ms: u64,
        expiry: Expiry,
    ) -> Self {
        let start = scheduler.now();
        let state = Self {
            shared: Arc::new(NotificationShared {
                notification,
                hub,
                flags: Mutex::new(NotificationFlags::default()),
                expiry: DelayedTask::new(scheduler.clone()),
                tick: DelayedTask::new(scheduler.clone()),
                changes: ValueStream::hot(""),
                scheduler,
                start,
                lifespan_ms,
                expiry_kind: expiry,
                hub_subscription: Mutex::new(None),
                natives: Natives::default(),
            }),
        };
        let observer = Arc::downgrade(&state.shared);
        let subscription = state.shared.hub.pending_changed().subscribe(move |_| {
            if let Some(shared) = observer.upgrade() {
                Self { shared }.observe_hub_resolution();
            }
        });
        *lock(&state.shared.hub_subscription) = Some(subscription);
        // A notification resolved before construction stops the clock now.
        state.observe_hub_resolution();
        if matches!(state.shared.expiry_kind, Expiry::AutoDismiss) {
            let expiring = Arc::downgrade(&state.shared);
            state
                .shared
                .expiry
                .schedule(Duration::from_millis(lifespan_ms), move || {
                    if let Some(shared) = expiring.upgrade() {
                        Self { shared }.expire();
                    }
                });
        }
        state
    }

    /// Returns the remaining lifespan that the clock reads at `now`. A VM that
    /// never expires reads the whole lifespan at every instant.
    fn live_remaining_ms(&self, now: Duration) -> u64 {
        if matches!(self.shared.expiry_kind, Expiry::Never) {
            return self.shared.lifespan_ms;
        }
        let elapsed = now.saturating_sub(self.shared.start).as_millis();
        let elapsed = u64::try_from(elapsed).unwrap_or(u64::MAX);
        self.shared.lifespan_ms.saturating_sub(elapsed)
    }

    /// Stops the lifespan and decay timers and releases the hub subscription.
    fn stop_clock(&self) {
        self.shared.expiry.cancel();
        self.shared.tick.cancel();
        let subscription = lock(&self.shared.hub_subscription).take();
        drop(subscription);
    }

    /// Arms the decay tick to fire `interval_ms` from now. An interval of 0,
    /// a lifespan of 0, or a VM that never expires arms nothing.
    fn start_ticks(&self, interval_ms: u64) {
        if interval_ms == 0
            || self.shared.lifespan_ms == 0
            || matches!(self.shared.expiry_kind, Expiry::Never)
        {
            return;
        }
        let ticking = Arc::downgrade(&self.shared);
        self.shared
            .tick
            .schedule(Duration::from_millis(interval_ms), move || {
                if let Some(shared) = ticking.upgrade() {
                    Self { shared }.decay_tick(interval_ms);
                }
            });
    }

    /// Sends the decay names and re-arms the tick, unless the VM has resolved,
    /// is disposed, or its lifespan has run out.
    fn decay_tick(&self, interval_ms: u64) {
        let now = self.shared.scheduler.now();
        {
            let flags = lock(&self.shared.flags);
            if flags.resolved || flags.disposed || self.live_remaining_ms(now) == 0 {
                return;
            }
        }
        // R15.2: the tick's names commit before they are sent.
        self.shared.natives.publish(&NATIVES[1..], || {
            self.shared.changes.send(REMAINING_TIME_MS);
            self.shared.changes.send(OPACITY);
        });
        self.start_ticks(interval_ms);
    }

    /// Sends the names of a first resolution, in order, as one library
    /// publication. The caller committed them when it set `resolved`, and
    /// invokes it after the flags lock is released.
    fn raise_resolved_changes(&self) {
        library_operation(OperationKind::Publication, || {
            for name in NATIVES {
                self.shared.changes.send(name);
            }
        });
    }

    /// A first resolution, a library operation: the nodes commit when
    /// `resolved` is set, before the hub delivers anything, and settle once
    /// when it returns (R15.2).
    fn resolution<R>(&self, body: impl FnOnce() -> R) -> R {
        library_operation(OperationKind::Mutation, body)
    }

    /// Resolves the hub notification once with `reaction`, unless this VM
    /// already resolved it or is disposed. Every verb and command reaches it,
    /// so it is the library operation: inside an evaluation frame it is
    /// refused and changes nothing, in the view-model or the hub (R5.7,
    /// R16.7).
    fn resolve(&self, reaction: NotificationReaction) {
        mutation_or("NotificationVm::resolve", (), || self.resolve_now(reaction));
    }

    fn resolve_now(&self, reaction: NotificationReaction) {
        let now = self.shared.scheduler.now();
        let should_resolve = {
            let mut flags = lock(&self.shared.flags);
            if flags.resolved || flags.disposed {
                false
            } else {
                flags.resolved = true;
                flags
                    .kept_remaining_ms
                    .get_or_insert(self.live_remaining_ms(now));
                true
            }
        };
        if should_resolve {
            self.shared.natives.commit(NATIVES);
            self.stop_clock();
            self.shared
                .hub
                .resolve(self.shared.notification.id, reaction);
            self.raise_resolved_changes();
        }
    }

    /// Auto-dismisses at the end of the lifespan: keeps 0 and resolves with
    /// `Approve` (spec/16 §6). A real timer can fire while the clock still
    /// reads a little before expiry, so this does not read the clock.
    fn expire(&self) {
        self.resolution(|| self.expire_now());
    }

    fn expire_now(&self) {
        // `newly_resolved` is true for each branch that sets `resolved`.
        let (should_resolve, newly_resolved) = {
            let mut flags = lock(&self.shared.flags);
            if flags.resolved || flags.disposed {
                (false, false)
            } else if self.shared.hub.was_resolved(self.shared.notification.id) {
                // The hub resolution came first and stopped the clock.
                flags.resolved = true;
                (false, true)
            } else {
                flags.resolved = true;
                flags.kept_remaining_ms = Some(0);
                (true, true)
            }
        };
        if newly_resolved {
            self.shared.natives.commit(NATIVES);
        }
        self.stop_clock();
        if should_resolve {
            self.shared
                .hub
                .resolve(self.shared.notification.id, NotificationReaction::Approve);
        }
        if newly_resolved {
            self.raise_resolved_changes();
        }
    }

    /// Stops the clock when the hub has resolved the notification and this
    /// VM is neither resolved nor disposed.
    fn observe_hub_resolution(&self) {
        self.resolution(|| self.observe_now());
    }

    fn observe_now(&self) {
        let now = self.shared.scheduler.now();
        let observed = {
            let mut flags = lock(&self.shared.flags);
            if flags.resolved || flags.disposed {
                false
            } else if self.shared.hub.was_resolved(self.shared.notification.id) {
                flags.resolved = true;
                flags
                    .kept_remaining_ms
                    .get_or_insert(self.live_remaining_ms(now));
                true
            } else {
                false
            }
        };
        if observed {
            self.shared.natives.commit(NATIVES);
            self.stop_clock();
            self.raise_resolved_changes();
        }
    }

    fn is_resolved(&self) -> bool {
        self.shared.natives.track(IS_RESOLVED);
        // The flags lock stays held across the hub read, so no disposal can
        // complete between the `disposed` check and that read (#1293).
        let flags = lock(&self.shared.flags);
        if flags.resolved {
            return true;
        }
        // A disposed VM no longer follows the hub, as in the other
        // flavors, where disposal releases the pending subscription.
        if flags.disposed {
            return false;
        }
        // Removal from the pending list, not the reaction, marks an external
        // resolution: a hub may resolve with `Pending` (NOTIF-015).
        self.shared.hub.was_resolved(self.shared.notification.id)
    }

    fn remaining_time_ms(&self) -> u64 {
        self.shared.natives.track(REMAINING_TIME_MS);
        self.remaining_now()
    }

    /// `remaining_time_ms`, read untracked: `opacity` is a node of its own.
    fn remaining_now(&self) -> u64 {
        let now = self.shared.scheduler.now();
        if let Some(kept) = lock(&self.shared.flags).kept_remaining_ms {
            return kept;
        }
        self.observe_hub_resolution();
        lock(&self.shared.flags)
            .kept_remaining_ms
            .unwrap_or_else(|| self.live_remaining_ms(now))
    }

    fn opacity(&self) -> f64 {
        self.shared.natives.track(OPACITY);
        if self.shared.lifespan_ms == 0 {
            return 0.0;
        }
        self.remaining_now() as f64 / self.shared.lifespan_ms as f64
    }

    /// Builds a command that resolves with `reaction`. It reports
    /// `can_execute` false from the start of disposal, also before the VM
    /// disposes it (spec/16 §6.2, ADR-0196).
    fn command(&self, reaction: NotificationReaction) -> RelayCommand {
        let (action, predicate) = (self.clone(), self.clone());
        RelayCommand::new_shared(move || action.resolve(reaction))
            .with_can_execute(move || !lock(&predicate.shared.flags).disposed)
            .untracked_predicate()
    }

    /// Claims disposal once. The first claim keeps the current resolved
    /// state and remaining time, stops the clock and returns `true`; every
    /// later claim returns `false`.
    fn claim_dispose(&self) -> bool {
        let now = self.shared.scheduler.now();
        {
            let mut flags = lock(&self.shared.flags);
            if flags.disposed {
                return false;
            }
            // The hub read and the `disposed` write share one flags critical
            // section. A reader that saw a hub resolution therefore either ran
            // before this claim, which keeps that resolution, or it is ordered
            // after the claim and returns the kept value (#1293).
            flags.resolved |= self.shared.hub.was_resolved(self.shared.notification.id);
            flags.disposed = true;
            flags
                .kept_remaining_ms
                .get_or_insert(self.live_remaining_ms(now));
        }
        self.shared.natives.release();
        self.stop_clock();
        true
    }
}

#[derive(Clone)]
/// Presentation state and timed auto-dismiss for one notification.
///
/// The VM reads its elapsed time from an injected [`Scheduler`] and arms one
/// lifespan timer on it (spec/16 §6). Clones share one state and one dismiss
/// command. [`dispose`](Self::dispose) makes the VM and every clone of its
/// command inert.
pub struct NotificationVm {
    state: NotificationState,
    dismiss_command: RelayCommand,
}

impl NotificationVm {
    /// Creates a notification VM with a private hub and a 60-second lifespan
    /// on the [`SystemScheduler`].
    pub fn new(notification: Notification) -> Self {
        Self::with_hub(notification, NotificationHub::new(), 60_000)
    }

    /// Creates a notification VM with an explicit hub and lifespan in
    /// milliseconds, on the [`SystemScheduler`].
    pub fn with_hub(notification: Notification, hub: NotificationHub, lifespan_ms: u64) -> Self {
        Self::with_scheduler(notification, hub, SystemScheduler, lifespan_ms)
    }

    /// Creates a notification VM whose lifespan runs on `scheduler`.
    ///
    /// When the lifespan ends, the VM resolves the notification with
    /// [`NotificationReaction::Approve`].
    ///
    /// ```
    /// use std::time::Duration;
    /// use vmx::{NotificationHub, NotificationReaction, NotificationType, NotificationVm,
    ///     VirtualTimeScheduler};
    ///
    /// let scheduler = VirtualTimeScheduler::new();
    /// let hub = NotificationHub::new();
    /// let notification = hub.post(NotificationType::Notification, "Saved");
    /// let vm = NotificationVm::with_scheduler(notification.clone(), hub.clone(),
    ///     scheduler.clone(), 10_000);
    ///
    /// scheduler.advance_by(Duration::from_secs(5));
    /// assert_eq!(vm.remaining_time_ms(), 5_000);
    /// scheduler.advance_by(Duration::from_secs(5));
    /// assert!(vm.is_resolved());
    /// assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    /// ```
    pub fn with_scheduler(
        notification: Notification,
        hub: NotificationHub,
        scheduler: impl Scheduler,
        lifespan_ms: u64,
    ) -> Self {
        let state = NotificationState::new(
            notification,
            hub,
            Arc::new(scheduler),
            lifespan_ms,
            Expiry::AutoDismiss,
        );
        let dismiss_command = state.command(NotificationReaction::Approve);
        Self {
            state,
            dismiss_command,
        }
    }

    /// Creates a notification VM that never auto-dismisses, on `scheduler`.
    ///
    /// The VM arms no lifespan timer and no decay tick, so it stays pending
    /// until the application or the user resolves it. Its lifespan is the
    /// 60-second default, its remaining time stays at that lifespan, and its
    /// opacity is `1.0` at every read, also after resolution or disposal
    /// (spec/16 §6, NOTIF-026). [`with_tick_interval`](Self::with_tick_interval)
    /// arms no tick on it.
    ///
    /// ```
    /// use std::time::Duration;
    /// use vmx::{NotificationHub, NotificationReaction, NotificationType, NotificationVm,
    ///     VirtualTimeScheduler};
    ///
    /// let scheduler = VirtualTimeScheduler::new();
    /// let hub = NotificationHub::new();
    /// let notification = hub.post(NotificationType::Notification, "Sync paused");
    /// let vm = NotificationVm::without_expiry(notification.clone(), hub.clone(),
    ///     scheduler.clone());
    ///
    /// scheduler.advance_by(Duration::from_secs(120));
    /// assert!(!vm.is_resolved());
    /// assert_eq!(vm.remaining_time_ms(), 60_000);
    /// assert_eq!(vm.opacity(), 1.0);
    /// vm.dismiss();
    /// assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    /// ```
    pub fn without_expiry(
        notification: Notification,
        hub: NotificationHub,
        scheduler: impl Scheduler,
    ) -> Self {
        let state = NotificationState::new(
            notification,
            hub,
            Arc::new(scheduler),
            60_000,
            Expiry::Never,
        );
        let dismiss_command = state.command(NotificationReaction::Approve);
        Self {
            state,
            dismiss_command,
        }
    }

    /// Returns the notification being presented.
    pub fn notification(&self) -> Notification {
        self.state.shared.notification.clone()
    }

    /// Resolves the notification as approved if it is still pending.
    ///
    /// Has no effect after [`dispose`](Self::dispose).
    pub fn dismiss(&self) {
        self.state.resolve(NotificationReaction::Approve);
    }

    /// Reports whether local or hub state has resolved the notification.
    ///
    /// After [`dispose`](Self::dispose), the VM no longer follows the hub and
    /// keeps the value it had when it was disposed.
    pub fn is_resolved(&self) -> bool {
        self.state.is_resolved()
    }

    /// Returns the remaining lifespan in milliseconds.
    ///
    /// It decays with the scheduler's clock and keeps its value from the
    /// first resolution or disposal (ADR-0197). After auto-dismiss it is 0.
    pub fn remaining_time_ms(&self) -> u64 {
        self.state.remaining_time_ms()
    }

    /// Returns the linear remaining-lifetime opacity in the range `0.0..=1.0`.
    pub fn opacity(&self) -> f64 {
        self.state.opacity()
    }

    /// Returns the lifespan in milliseconds that the remaining time decays
    /// over.
    pub fn lifespan_ms(&self) -> u64 {
        self.state.shared.lifespan_ms
    }

    /// Returns a hot stream of the names of the properties that changed:
    /// `"is_resolved"`, `"remaining_time_ms"` and `"opacity"`.
    ///
    /// The first resolution sends all three names in that order. Each decay
    /// tick sends `"remaining_time_ms"` and then `"opacity"`. Disposal
    /// completes the stream. A subscriber receives only the names sent after
    /// it subscribes.
    pub fn property_changes(&self) -> ReadOnlyValueStream<&'static str> {
        self.state.shared.changes.clone().into()
    }

    /// Sets the decay tick interval in milliseconds and returns the VM. The
    /// first tick fires `interval_ms` after this call. An interval of `0`,
    /// the default, sends no ticks. Ticks stop at the first resolution or
    /// disposal.
    pub fn with_tick_interval(self, interval_ms: u64) -> Self {
        self.state.start_ticks(interval_ms);
        self
    }

    /// Returns the command that dismisses this notification.
    ///
    /// Every call returns a clone of the same command, which
    /// [`dispose`](Self::dispose) disposes.
    pub fn dismiss_command(&self) -> RelayCommand {
        self.dismiss_command.clone()
    }

    /// Disposes the VM once and does not resolve the notification.
    ///
    /// The dismiss command, and every clone of it, becomes inert: its
    /// `can_execute` is `false` from the start of disposal and `execute` no
    /// longer resolves the hub (spec/16 §6.2). The lifespan timer is
    /// cancelled, and a pending notification stays pending. A first
    /// resolution stays authoritative, and a second call has no effect
    /// (`DISP-004`). Disposal never disposes the hub or the scheduler.
    pub fn dispose(&self) {
        // R5.7, R16.7: a disposal inside an evaluation frame is refused and
        // changes nothing.
        mutation_or("NotificationVm::dispose", (), || {
            if self.state.claim_dispose() {
                self.dismiss_command.dispose();
                self.state.shared.changes.dispose();
            }
        });
    }
}

impl ReadSource for NotificationVm {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.state
            .shared
            .natives
            .track_read("NotificationVm", NATIVES, name)
    }
}

#[derive(Clone)]
/// A confirmation notification with approve and reject reactions.
///
/// Its remaining time decays on an injected [`Scheduler`], but it arms no
/// timer and stays pending when the lifespan ends (spec/16 §7). Clones share
/// one state and one set of commands. [`dispose`](Self::dispose) makes the VM
/// and every clone of its commands inert.
pub struct ConfirmationVm {
    notification_vm: NotificationVm,
    approve_command: RelayCommand,
    reject_command: RelayCommand,
}

impl ConfirmationVm {
    /// Creates a confirmation with a private hub and a 300-second lifespan on
    /// the [`SystemScheduler`].
    pub fn new(notification: Notification) -> Self {
        Self::with_hub(notification, NotificationHub::new())
    }

    /// Creates a confirmation that resolves through `hub`, with a 300-second
    /// lifespan on the [`SystemScheduler`].
    pub fn with_hub(notification: Notification, hub: NotificationHub) -> Self {
        Self::with_scheduler(notification, hub, SystemScheduler, 300_000)
    }

    /// Creates a confirmation whose lifespan decays on `scheduler`.
    ///
    /// The confirmation stays pending when its lifespan ends.
    ///
    /// ```
    /// use std::time::Duration;
    /// use vmx::{ConfirmationVm, NotificationHub, NotificationType, VirtualTimeScheduler};
    ///
    /// let scheduler = VirtualTimeScheduler::new();
    /// let hub = NotificationHub::new();
    /// let notification = hub.post(NotificationType::Confirmation, "Delete?");
    /// let vm = ConfirmationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000);
    ///
    /// scheduler.advance_by(Duration::from_secs(10));
    /// assert_eq!(vm.remaining_time_ms(), 0);
    /// assert!(!vm.is_resolved());
    /// ```
    pub fn with_scheduler(
        notification: Notification,
        hub: NotificationHub,
        scheduler: impl Scheduler,
        lifespan_ms: u64,
    ) -> Self {
        let state = NotificationState::new(
            notification,
            hub,
            Arc::new(scheduler),
            lifespan_ms,
            Expiry::KeepPending,
        );
        let notification_vm = NotificationVm {
            dismiss_command: state.command(NotificationReaction::Approve),
            state,
        };
        let approve_command = notification_vm.state.command(NotificationReaction::Approve);
        let reject_command = notification_vm.state.command(NotificationReaction::Reject);
        Self {
            notification_vm,
            approve_command,
            reject_command,
        }
    }

    /// Resolves the confirmation with [`NotificationReaction::Approve`].
    ///
    /// Has no effect after [`dispose`](Self::dispose).
    pub fn approve(&self) {
        self.notification_vm
            .state
            .resolve(NotificationReaction::Approve);
    }

    /// Resolves the confirmation with [`NotificationReaction::Reject`].
    ///
    /// Has no effect after [`dispose`](Self::dispose).
    pub fn reject(&self) {
        self.notification_vm
            .state
            .resolve(NotificationReaction::Reject);
    }

    /// Returns the hub's current reaction for this confirmation.
    ///
    /// This reads the hub even after [`Self::dispose`], so it can report a
    /// reaction that arrived after disposal while `is_resolved()` stays frozen.
    pub fn reaction(&self) -> NotificationReaction {
        let shared = &self.notification_vm.state.shared;
        shared.hub.reaction(shared.notification.id)
    }

    /// Reports whether this confirmation has resolved.
    ///
    /// After [`dispose`](Self::dispose), the VM no longer follows the hub and
    /// keeps the value it had when it was disposed.
    pub fn is_resolved(&self) -> bool {
        self.notification_vm.is_resolved()
    }

    /// Returns the command that approves this confirmation.
    ///
    /// Every call returns a clone of the same command, which
    /// [`dispose`](Self::dispose) disposes.
    pub fn approve_command(&self) -> RelayCommand {
        self.approve_command.clone()
    }

    /// Returns the command that rejects this confirmation.
    ///
    /// Every call returns a clone of the same command, which
    /// [`dispose`](Self::dispose) disposes.
    pub fn reject_command(&self) -> RelayCommand {
        self.reject_command.clone()
    }

    /// Returns the confirmation being presented.
    pub fn notification(&self) -> Notification {
        self.notification_vm.notification()
    }

    /// Dismisses the confirmation, which resolves it with
    /// [`NotificationReaction::Approve`] (spec/16 §7).
    ///
    /// Has no effect after [`dispose`](Self::dispose).
    pub fn dismiss(&self) {
        self.approve();
    }

    /// Returns the inherited command that dismisses this confirmation with
    /// [`NotificationReaction::Approve`].
    ///
    /// Every call returns a clone of the same command, which
    /// [`dispose`](Self::dispose) disposes.
    pub fn dismiss_command(&self) -> RelayCommand {
        self.notification_vm.dismiss_command()
    }

    /// Returns the remaining lifespan in milliseconds.
    pub fn remaining_time_ms(&self) -> u64 {
        self.notification_vm.remaining_time_ms()
    }

    /// Returns the linear remaining-lifetime opacity in the range `0.0..=1.0`.
    pub fn opacity(&self) -> f64 {
        self.notification_vm.opacity()
    }

    /// Returns the lifespan in milliseconds that the remaining time decays
    /// over. A confirmation arms no expiry, so the lifespan does not resolve it.
    pub fn lifespan_ms(&self) -> u64 {
        self.notification_vm.lifespan_ms()
    }

    /// Returns a hot stream of the names of the properties that changed, as
    /// [`NotificationVm::property_changes`] does.
    pub fn property_changes(&self) -> ReadOnlyValueStream<&'static str> {
        self.notification_vm.property_changes()
    }

    /// Sets the decay tick interval in milliseconds and returns the
    /// confirmation, as [`NotificationVm::with_tick_interval`] does.
    pub fn with_tick_interval(self, interval_ms: u64) -> Self {
        self.notification_vm.state.start_ticks(interval_ms);
        self
    }

    /// Disposes the confirmation once and does not resolve it.
    ///
    /// The approve, reject and dismiss commands, and every clone of them,
    /// become inert: `can_execute` is `false` from the start of disposal,
    /// also inside the `can_execute_changed` notifications that disposal
    /// raises, and `execute` no longer resolves the hub (spec/16 §6.2). A
    /// pending confirmation stays pending, and its remaining time keeps its
    /// value. A first resolution stays authoritative, and a second call has
    /// no effect (`DISP-004`). Disposal never disposes the hub or the
    /// scheduler.
    pub fn dispose(&self) {
        mutation_or("ConfirmationVm::dispose", (), || {
            if self.notification_vm.state.claim_dispose() {
                self.notification_vm.dismiss_command.dispose();
                self.approve_command.dispose();
                self.reject_command.dispose();
                self.notification_vm.state.shared.changes.dispose();
            }
        });
    }
}

impl ReadSource for ConfirmationVm {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.notification_vm
            .state
            .shared
            .natives
            .track_read("ConfirmationVm", NATIVES, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NotificationType, VirtualTimeScheduler};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn posted(kind: NotificationType) -> (NotificationHub, Notification) {
        let hub = NotificationHub::new();
        let notification = hub.post(kind, "message");
        (hub, notification)
    }

    #[test]
    fn notification_dispose_makes_a_kept_dismiss_command_inert() {
        let (hub, notification) = posted(NotificationType::Notification);
        let vm = NotificationVm::with_hub(notification.clone(), hub.clone(), 10_000);
        let kept = vm.dismiss_command();
        let changes = Arc::new(AtomicUsize::new(0));
        let observed = changes.clone();
        let _subscription = kept.can_execute_changed().subscribe(move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
        });

        vm.dispose();
        drop(vm);
        kept.execute();

        assert!(!kept.can_execute());
        assert_eq!(changes.load(Ordering::SeqCst), 1);
        assert_eq!(hub.pending(), vec![notification.clone()]);
        assert_eq!(hub.reaction(notification.id), NotificationReaction::Pending);
    }

    #[test]
    fn notification_dispose_stops_the_clock_and_the_hub_tracking() {
        let scheduler = VirtualTimeScheduler::new();
        let (hub, notification) = posted(NotificationType::Notification);
        let vm = NotificationVm::with_scheduler(
            notification.clone(),
            hub.clone(),
            scheduler.clone(),
            10_000,
        );
        scheduler.advance_by(Duration::from_millis(4_000));

        vm.dispose();
        scheduler.advance_by(Duration::from_millis(10_000));
        vm.dismiss();

        assert_eq!(vm.remaining_time_ms(), 6_000);
        assert!(!vm.is_resolved());
        assert_eq!(hub.reaction(notification.id), NotificationReaction::Pending);

        hub.resolve(notification.id, NotificationReaction::Reject);
        assert!(!vm.is_resolved(), "a disposed VM no longer follows the hub");
    }

    #[test]
    fn dispose_keeps_an_external_resolution_seen_before_it() {
        let (hub, notification) = posted(NotificationType::Confirmation);
        let vm = ConfirmationVm::with_hub(notification.clone(), hub.clone());
        hub.resolve(notification.id, NotificationReaction::Reject);

        vm.dispose();
        vm.dispose();

        assert!(vm.is_resolved());
        assert_eq!(vm.reaction(), NotificationReaction::Reject);
    }

    #[test]
    fn confirmation_commands_are_stable_and_clones_share_disposal() {
        let scheduler = VirtualTimeScheduler::new();
        let (hub, notification) = posted(NotificationType::Confirmation);
        let vm = ConfirmationVm::with_scheduler(
            notification.clone(),
            hub.clone(),
            scheduler.clone(),
            300_000,
        );
        let commands = [
            vm.approve_command(),
            vm.reject_command(),
            vm.dismiss_command(),
            vm.clone().approve_command(),
        ];

        vm.clone().dispose();
        vm.approve();
        vm.reject();
        scheduler.advance_by(Duration::from_millis(1_000));
        for command in &commands {
            command.execute();
            assert!(!command.can_execute());
        }

        assert!(!vm.approve_command().can_execute());
        assert_eq!(vm.remaining_time_ms(), 300_000);
        assert_eq!(vm.reaction(), NotificationReaction::Pending);
        assert_eq!(hub.pending(), vec![notification]);
    }

    /// Races `dispose()`, `hub.resolve(id)` and `is_resolved()` on three
    /// threads. A passing run does not prove that the race is absent (#1293).
    fn assert_a_seen_resolution_survives_a_racing_dispose<V>(
        make: impl Fn(Notification, NotificationHub) -> V,
        dispose: fn(&V),
        is_resolved: fn(&V) -> bool,
    ) where
        V: Clone + Send + 'static,
    {
        use std::sync::Barrier;

        for iteration in 0..1_000 {
            let (hub, notification) = posted(NotificationType::Confirmation);
            let vm = make(notification.clone(), hub.clone());
            let barrier = Arc::new(Barrier::new(3));
            let disposer = {
                let (vm, barrier) = (vm.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    dispose(&vm);
                })
            };
            let resolver = {
                let barrier = barrier.clone();
                let hub = hub.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    hub.resolve(notification.id, NotificationReaction::Reject);
                })
            };
            let reader = {
                let vm = vm.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    (0..8).any(|_| is_resolved(&vm))
                })
            };
            disposer.join().unwrap();
            resolver.join().unwrap();
            let seen_resolved = reader.join().unwrap();

            if seen_resolved {
                assert!(
                    is_resolved(&vm),
                    "iteration {iteration}: is_resolved() returned true, then false"
                );
            }
        }
    }

    #[test]
    fn notification_is_resolved_never_reverts_when_dispose_races_a_hub_resolution() {
        assert_a_seen_resolution_survives_a_racing_dispose(
            |notification, hub| NotificationVm::with_hub(notification, hub, 10_000),
            NotificationVm::dispose,
            NotificationVm::is_resolved,
        );
    }

    #[test]
    fn confirmation_is_resolved_never_reverts_when_dispose_races_a_hub_resolution() {
        assert_a_seen_resolution_survives_a_racing_dispose(
            ConfirmationVm::with_hub,
            ConfirmationVm::dispose,
            ConfirmationVm::is_resolved,
        );
    }

    #[test]
    fn kept_commands_do_not_keep_the_state_in_a_cycle() {
        let (hub, notification) = posted(NotificationType::Confirmation);
        let vm = ConfirmationVm::with_hub(notification, hub);
        let flags = Arc::downgrade(&vm.notification_vm.state.shared);
        let kept = vm.reject_command();

        drop(vm);
        assert!(flags.upgrade().is_some(), "a kept command holds the state");

        drop(kept);
        assert!(
            flags.upgrade().is_none(),
            "dropping the VM and its commands releases the state"
        );
    }

    #[test]
    fn a_pending_expiry_timer_does_not_keep_a_dropped_vm_alive() {
        let scheduler = VirtualTimeScheduler::new();
        let (hub, notification) = posted(NotificationType::Notification);
        let vm = NotificationVm::with_scheduler(
            notification.clone(),
            hub.clone(),
            scheduler.clone(),
            10_000,
        );
        let shared = Arc::downgrade(&vm.state.shared);

        drop(vm);
        assert!(
            shared.upgrade().is_none(),
            "the timer holds the state weakly"
        );

        scheduler.advance_by(Duration::from_millis(10_000));
        assert_eq!(hub.reaction(notification.id), NotificationReaction::Pending);
    }

    #[test]
    fn auto_dismiss_after_an_observed_resolution_keeps_the_observed_value() {
        let scheduler = VirtualTimeScheduler::new();
        let (hub, notification) = posted(NotificationType::Notification);
        let vm = NotificationVm::with_scheduler(
            notification.clone(),
            hub.clone(),
            scheduler.clone(),
            10_000,
        );

        scheduler.advance_by(Duration::from_millis(1_000));
        hub.resolve(notification.id, NotificationReaction::Reject);
        scheduler.advance_by(Duration::from_millis(10_000));

        assert_eq!(vm.remaining_time_ms(), 9_000);
        assert_eq!(hub.reaction(notification.id), NotificationReaction::Reject);
    }
}
