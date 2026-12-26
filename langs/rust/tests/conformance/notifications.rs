use super::support::eventually;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::thread::{self, ThreadId};
use std::time::Duration;

use vmx::{
    make_confirm, Command, ConfirmationVm, Message, MessageHub, Notification, NotificationHub,
    NotificationHubApi, NotificationReaction, NotificationType, NotificationVm,
    NullNotificationHub, ReadOnlyValueStream, Scheduler, SystemScheduler, ValueSubscription,
    VirtualTimeScheduler,
};

type Snapshots = std::sync::Arc<std::sync::Mutex<Vec<Vec<Notification>>>>;

/// Records each pending snapshot that `hub` commits from now on, in delivery
/// order. The hub keeps no snapshot history (ADR-0211), so a test observes
/// snapshots through `pending_stream()`. The replayed current snapshot is not
/// recorded.
fn record_committed_snapshots(hub: &NotificationHub) -> (ValueSubscription, Snapshots) {
    let snapshots = Snapshots::default();
    let recorded = snapshots.clone();
    let subscription = hub
        .pending_stream()
        .subscribe(move |pending| recorded.lock().unwrap().push(pending));
    snapshots.lock().unwrap().clear();
    (subscription, snapshots)
}

/// NOTIF-001 — Post returns an awaitable that completes when Resolve is called
#[test]
fn post_waiter_yields_resolved_reaction() {
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "info");

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert_eq!(waiter.wait(), NotificationReaction::Approve);
}

#[test]
fn panicking_waiter_waker_does_not_escape_resolution() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct PanicWake;

    impl Wake for PanicWake {
        fn wake(self: Arc<Self>) {
            panic!("waker boom");
        }
    }

    let hub = NotificationHub::new();
    let (notification, waiter) =
        hub.post_with_waiter(NotificationType::Notification, "panic isolation");
    let mut polled_waiter = waiter.clone();
    let waker = Waker::from(Arc::new(PanicWake));
    let mut context = Context::from_waker(&waker);
    assert_eq!(
        Pin::new(&mut polled_waiter).poll(&mut context),
        Poll::Pending
    );

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert_eq!(waiter.wait(), NotificationReaction::Approve);
}

/// NOTIF-028 — a duplicate post of a pending notification joins the first waiter
#[test]
fn reposting_same_notification_reuses_pending_completion() {
    let hub = NotificationHub::new();
    let (_subscription, snapshots) = record_committed_snapshots(&hub);
    let notification = Notification::new(NotificationType::Notification, "info");
    let first = hub.post_notification(notification.clone());
    let second = hub.post_notification(notification.clone());

    assert_eq!(hub.pending().len(), 1);
    assert_eq!(snapshots.lock().unwrap().len(), 1);
    hub.resolve(notification.id, NotificationReaction::Reject);

    assert_eq!(first.wait(), NotificationReaction::Reject);
    assert_eq!(second.wait(), NotificationReaction::Reject);
}

/// NOTIF-002 — Post adds the notification to Pending
#[test]
fn post_adds_notification_to_pending_snapshot() {
    let hub = NotificationHub::new();
    let (_recorder, committed) = record_committed_snapshots(&hub);
    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let values = observed.clone();
    let _subscription = hub
        .pending_stream()
        .subscribe(move |pending| values.lock().unwrap().push(pending));
    let notification = hub.post(NotificationType::Notification, "info");

    assert!(hub.pending().contains(&notification));
    assert_eq!(
        *observed.lock().unwrap(),
        vec![Vec::new(), vec![notification.clone()]]
    );
    let late_values = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let late_observed = late_values.clone();
    let _late = hub
        .pending_stream()
        .subscribe(move |pending| late_observed.lock().unwrap().push(pending));
    assert_eq!(
        *late_values.lock().unwrap(),
        vec![vec![notification.clone()]]
    );
    assert!(committed
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .contains(&notification));
}

#[test]
fn reentrant_pending_mutation_publishes_each_committed_snapshot_once() {
    let hub = NotificationHub::new();
    let first = Notification::new(NotificationType::Notification, "first");
    let second = Notification::new(NotificationType::Notification, "second");
    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let snapshots = observed.clone();
    let reentrant = hub.clone();
    let first_for_callback = first.clone();
    let second_for_callback = second.clone();
    let _subscription = hub.pending_stream().subscribe(move |pending| {
        snapshots.lock().unwrap().push(pending.clone());
        if pending == vec![first_for_callback.clone()] {
            reentrant.post_notification(second_for_callback.clone());
        }
    });
    let (_recorder, committed) = record_committed_snapshots(&hub);

    hub.post_notification(first.clone());

    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            Vec::<Notification>::new(),
            vec![first.clone()],
            vec![first.clone(), second.clone()],
        ]
    );
    assert_eq!(
        *committed.lock().unwrap(),
        vec![vec![first.clone()], vec![first, second]]
    );
}

#[test]
fn concurrent_pending_delivery_matches_committed_snapshot_order() {
    use std::sync::{mpsc, Arc, Mutex};

    let hub = NotificationHub::new();
    let first = Notification::new(NotificationType::Notification, "first");
    let second = Notification::new(NotificationType::Notification, "second");
    let observed = Arc::new(Mutex::new(Vec::new()));
    let snapshots = observed.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let release = release_rx.clone();
    let _subscription = hub.pending_stream().subscribe(move |pending| {
        if pending.len() == 1 {
            entered_tx.send(()).unwrap();
            release.lock().unwrap().recv().unwrap();
        }
        snapshots.lock().unwrap().push(pending);
    });
    let (_recorder, committed) = record_committed_snapshots(&hub);

    let first_poster = {
        let hub = hub.clone();
        let first = first.clone();
        std::thread::spawn(move || hub.post_notification(first))
    };
    entered_rx.recv().unwrap();
    let second_poster = {
        let hub = hub.clone();
        let second = second.clone();
        let (returned_tx, returned_rx) = mpsc::channel();
        (
            std::thread::spawn(move || {
                hub.post_notification(second);
                returned_tx.send(()).unwrap();
            }),
            returned_rx,
        )
    };
    while hub.pending().len() != 2 {
        std::thread::yield_now();
    }
    let returned_before_publication = second_poster
        .1
        .recv_timeout(std::time::Duration::from_millis(50))
        .is_ok();
    release_tx.send(()).unwrap();
    second_poster.0.join().unwrap();
    first_poster.join().unwrap();

    assert!(
        !returned_before_publication,
        "post_notification returned before its committed snapshot was published"
    );
    assert_eq!(second_poster.1.try_recv(), Ok(()));
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            Vec::<Notification>::new(),
            vec![first.clone()],
            vec![first.clone(), second.clone()],
        ]
    );
    assert_eq!(
        *committed.lock().unwrap(),
        vec![vec![first.clone()], vec![first, second]]
    );
}

#[test]
fn concurrent_resolve_returns_after_its_queued_snapshot_and_waiter_completion() {
    use std::sync::{mpsc, Arc, Mutex};

    let hub = NotificationHub::new();
    let (target, waiter) = hub.post_with_waiter(NotificationType::Notification, "resolve-target");
    let blocker = Notification::new(NotificationType::Notification, "blocker");
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let release = release_rx.clone();
    let _subscription = hub.pending_stream().subscribe(move |pending| {
        if pending.len() == 2 {
            entered_tx.send(()).unwrap();
            release.lock().unwrap().recv().unwrap();
        }
    });

    let posting_hub = hub.clone();
    let poster = std::thread::spawn(move || posting_hub.post_notification(blocker));
    entered_rx.recv().unwrap();

    let (returned_tx, returned_rx) = mpsc::channel();
    let resolving_hub = hub.clone();
    let target_id = target.id;
    let resolver = std::thread::spawn(move || {
        resolving_hub.resolve(target_id, NotificationReaction::Approve);
        returned_tx.send(()).unwrap();
    });
    while hub.pending().contains(&target) {
        std::thread::yield_now();
    }
    let returned_before_publication = returned_rx
        .recv_timeout(std::time::Duration::from_millis(50))
        .is_ok();
    assert_eq!(waiter.try_get(), None);

    release_tx.send(()).unwrap();
    poster.join().unwrap();
    resolver.join().unwrap();

    assert!(
        !returned_before_publication,
        "resolve returned before its committed snapshot was published"
    );
    assert_eq!(returned_rx.try_recv(), Ok(()));
    assert_eq!(waiter.try_get(), Some(NotificationReaction::Approve));
}

/// NOTIF-002 — Pending keeps post order, not creation order
#[test]
fn pending_keeps_post_order() {
    let hub = NotificationHub::new();
    let first_created = vmx::Notification::new(NotificationType::Notification, "a");
    let second_created = vmx::Notification::new(NotificationType::Notification, "b");

    hub.post_notification(second_created.clone());
    hub.post_notification(first_created.clone());

    assert_eq!(hub.pending(), vec![second_created, first_created]);
}

/// NOTIF-003 — Resolve removes the notification from Pending
#[test]
fn resolve_removes_notification_from_pending_snapshot() {
    let hub = NotificationHub::new();
    let (notification, waiter) =
        hub.post_with_waiter(NotificationType::Notification, "publish-before-complete");
    let waiter_at_publish = waiter.clone();
    let completion_state = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed_state = completion_state.clone();
    let _subscription = hub.pending_stream().subscribe(move |pending| {
        if pending.is_empty() {
            observed_state
                .lock()
                .unwrap()
                .push(waiter_at_publish.try_get());
        }
    });
    let (_recorder, committed) = record_committed_snapshots(&hub);

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert!(!hub.pending().contains(&notification));
    assert_eq!(*committed.lock().unwrap(), vec![Vec::<Notification>::new()]);
    assert_eq!(
        *completion_state.lock().unwrap(),
        vec![None],
        "pending must publish before its waiter is completed"
    );
    assert_eq!(waiter.try_get(), Some(NotificationReaction::Approve));
}

/// NOTIF-004 — NotificationType has Error / Notification / Confirmation values
#[test]
fn notification_type_values_are_complete() {
    // An exhaustive match without a wildcard arm fails to compile if a variant
    // is added or removed, so this pins the set to exactly these three.
    fn ordinal(kind: NotificationType) -> usize {
        match kind {
            NotificationType::Error => 0,
            NotificationType::Notification => 1,
            NotificationType::Confirmation => 2,
        }
    }
    let all = [
        NotificationType::Error,
        NotificationType::Notification,
        NotificationType::Confirmation,
    ];

    assert_eq!(all.map(ordinal), [0, 1, 2]);
    assert_eq!(
        all.map(|kind| format!("{kind:?}")),
        ["Error", "Notification", "Confirmation"]
    );
}

/// NOTIF-005 — NotificationReaction has Pending / Approve / Reject values
#[test]
fn notification_reaction_values_are_complete() {
    // An exhaustive match without a wildcard arm fails to compile if a variant
    // is added or removed, so this pins the set to exactly these three.
    fn ordinal(reaction: NotificationReaction) -> usize {
        match reaction {
            NotificationReaction::Pending => 0,
            NotificationReaction::Approve => 1,
            NotificationReaction::Reject => 2,
        }
    }
    let all = [
        NotificationReaction::Pending,
        NotificationReaction::Approve,
        NotificationReaction::Reject,
    ];

    assert_eq!(all.map(ordinal), [0, 1, 2]);
    assert_eq!(
        all.map(|reaction| format!("{reaction:?}")),
        ["Pending", "Approve", "Reject"]
    );
}

/// NOTIF-006 — The resolved task carries the reaction value
#[test]
fn waiter_carries_reject_reaction() {
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "info");

    hub.resolve(notification.id, NotificationReaction::Reject);

    assert_eq!(waiter.wait(), NotificationReaction::Reject);
}

/// NOTIF-007 — Confirmation notifications can be resolved Approve or Reject
#[test]
fn confirmation_notifications_resolve_approve_and_reject() {
    let hub = NotificationHub::new();
    let (approve, approve_waiter) =
        hub.post_with_waiter(NotificationType::Confirmation, "approve?");
    let (reject, reject_waiter) = hub.post_with_waiter(NotificationType::Confirmation, "reject?");

    hub.resolve(approve.id, NotificationReaction::Approve);
    hub.resolve(reject.id, NotificationReaction::Reject);

    assert_eq!(approve_waiter.wait(), NotificationReaction::Approve);
    assert_eq!(reject_waiter.wait(), NotificationReaction::Reject);
}

/// NOTIF-008 — Resolving a notification not in Pending is a no-op
#[test]
fn resolving_unknown_notification_is_noop() {
    let hub = NotificationHub::new();
    let posted = hub.post(NotificationType::Confirmation, "posted");
    let before = hub.pending();
    assert_eq!(before, vec![posted.clone()]);
    let never_posted = Notification::new(NotificationType::Confirmation, "fresh");
    assert_ne!(never_posted.id, posted.id);

    hub.resolve(never_posted.id, NotificationReaction::Approve);

    assert_eq!(hub.pending(), before, "Pending is unchanged");
}

/// NOTIF-009 — NullNotificationHub.Post resolves to Approve immediately
#[test]
fn null_notification_hub_resolves_approve() {
    let hub = NullNotificationHub::new();
    let notification = hub.post(NotificationType::Confirmation, "confirm?");
    let waiter = hub.post_notification(notification.clone());

    assert_eq!(waiter.wait(), NotificationReaction::Approve);
    hub.resolve(notification.id, NotificationReaction::Reject);
    assert!(hub.pending().is_empty());

    let values = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = values.clone();
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let completion = completed.clone();
    let _subscription = hub.pending_stream().subscribe_with_completion(
        move |pending| observed.lock().unwrap().push(pending),
        move || completion.store(true, std::sync::atomic::Ordering::SeqCst),
    );

    assert_eq!(*values.lock().unwrap(), vec![Vec::<Notification>::new()]);
    assert!(completed.load(std::sync::atomic::Ordering::SeqCst));
}

/// NOTIF-009 — NullNotificationHub replaces NotificationHub where a caller takes the hub trait
#[test]
fn null_notification_hub_replaces_the_hub_through_the_hub_trait() {
    fn post_and_resolve(hub: &impl NotificationHubApi) -> NotificationReaction {
        let notification = Notification::new(NotificationType::Confirmation, "confirm?");
        let waiter = hub.post_notification(notification.clone());
        hub.resolve(notification.id, NotificationReaction::Approve);
        assert!(hub.pending().is_empty());
        waiter.wait()
    }

    assert_eq!(
        post_and_resolve(&NullNotificationHub),
        NotificationReaction::Approve
    );
    assert_eq!(
        post_and_resolve(&NotificationHub::new()),
        NotificationReaction::Approve
    );
}

/// NOTIF-010 — make_confirm over a NullNotificationHub completes with true
#[test]
fn make_confirm_over_null_hub_completes_true() {
    let confirm = make_confirm(NullNotificationHub, "ok?");

    assert!(confirm().wait());
}

/// NOTIF-010 — make_confirm helper returns true iff resolved Approve
#[test]
fn make_confirm_style_flow_maps_approve_to_true() {
    let hub = NotificationHub::new();
    let confirm = make_confirm(hub.clone(), "ok?");
    let decision = confirm();
    let resolving_thread = std::thread::current().id();
    let continuation_thread = std::sync::Arc::new(std::sync::Mutex::new(None));
    let observed_thread = continuation_thread.clone();
    let completed = decision.map(move |value| {
        *observed_thread.lock().unwrap() = Some(std::thread::current().id());
        value
    });
    let notification = hub.pending().into_iter().next().unwrap();

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert!(completed.wait());
    assert_eq!(*continuation_thread.lock().unwrap(), Some(resolving_thread));

    let rejected = confirm();
    let notification = hub.pending().into_iter().next().unwrap();
    assert_eq!(rejected.try_get(), None);

    hub.resolve(notification.id, NotificationReaction::Reject);

    assert!(!rejected.wait());
}

/// NOTIF-011 — NotificationVM opacity decays linearly from 1.0 to 0.0 over Lifespan
#[test]
fn notification_vm_opacity_decays_linearly() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000);

    assert_eq!(vm.opacity(), 1.0);
    scheduler.advance_by(Duration::from_millis(5_000));
    assert!((vm.opacity() - 0.5).abs() < 0.01);
    scheduler.advance_by(Duration::from_millis(5_000));
    assert_eq!(vm.opacity(), 0.0);
}

/// NOTIF-012 — NotificationVM auto-dismisses when RemainingTime reaches 0
#[test]
fn notification_vm_auto_dismisses_at_expiry() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    scheduler.advance_by(Duration::from_millis(10_000));

    assert!(vm.is_resolved());
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
}

/// NOTIF-013 — ConfirmationVM exposes ApproveCommand and RejectCommand
#[test]
fn confirmation_vm_commands_resolve_hub() {
    let hub = NotificationHub::new();
    let approve = hub.post(NotificationType::Confirmation, "approve?");
    let approve_vm = vmx::ConfirmationVm::with_hub(approve.clone(), hub.clone());

    approve_vm.approve_command().execute();

    assert!(approve_vm.is_resolved());
    assert_eq!(hub.reaction(approve.id), NotificationReaction::Approve);

    let reject = hub.post(NotificationType::Confirmation, "reject?");
    let reject_vm = vmx::ConfirmationVm::with_hub(reject.clone(), hub.clone());
    reject_vm.reject_command().execute();

    assert!(reject_vm.is_resolved());
    assert_eq!(hub.reaction(reject.id), NotificationReaction::Reject);
}

/// NOTIF-013 — ConfirmationVM inherits DismissCommand, which resolves with Approve
#[test]
fn confirmation_vm_dismiss_command_approves_and_does_not_expire() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Confirmation, "proceed?");
    let vm = vmx::ConfirmationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        300_000,
    );
    assert_eq!(vm.notification().id, notification.id);
    assert_eq!(vm.remaining_time_ms(), 300_000);

    scheduler.advance_by(Duration::from_millis(300_000));
    assert!(
        !vm.is_resolved(),
        "a confirmation does not auto-resolve at expiry"
    );
    assert_eq!(vm.remaining_time_ms(), 0);
    assert_eq!(vm.opacity(), 0.0);

    vm.dismiss_command().execute();

    assert!(vm.is_resolved());
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
}

/// NOTIF-014 — Manual DismissCommand cancels the lifespan timer
#[test]
fn dismiss_command_is_idempotent_against_later_ticks() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    vm.dismiss_command().execute();
    scheduler.advance_by(Duration::from_millis(10_000));

    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert!(vm.is_resolved());
}

/// NOTIF-015 — Hub-side Resolve propagates to VM IsResolved state
#[test]
fn external_hub_resolve_marks_notification_vm_resolved() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    scheduler.advance_by(Duration::from_millis(3_000));

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert!(vm.is_resolved());
    assert_eq!(vm.remaining_time_ms(), 7_000);

    scheduler.advance_by(Duration::from_millis(10_000));

    assert!(vm.is_resolved());
    assert_eq!(
        vm.remaining_time_ms(),
        7_000,
        "the resolution cancels the lifespan timer, so it has no further effect"
    );
}

/// NOTIF-015 — Hub-side Resolve with a Pending reaction still resolves the VM
#[test]
fn external_pending_resolve_marks_notification_vm_resolved() {
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_hub(notification.clone(), hub.clone(), 10_000);
    assert!(!vm.is_resolved());

    hub.resolve(notification.id, NotificationReaction::Pending);

    assert!(hub.pending().is_empty());
    assert!(vm.is_resolved());

    hub.dispose();
    assert!(
        vm.is_resolved(),
        "hub disposal keeps a resolved VM resolved"
    );

    let unresolved_hub = NotificationHub::new();
    let unresolved = unresolved_hub.post(NotificationType::Notification, "open");
    let open_vm = NotificationVm::with_hub(unresolved, unresolved_hub.clone(), 10_000);
    unresolved_hub.dispose();
    assert!(!open_vm.is_resolved(), "hub disposal is not a resolution");

    let repost_hub = NotificationHub::new();
    let reposted = repost_hub.post(NotificationType::Notification, "again");
    repost_hub.resolve(reposted.id, NotificationReaction::Approve);
    repost_hub.post_notification(reposted.clone());
    let reposted_vm = NotificationVm::with_hub(reposted, repost_hub.clone(), 10_000);
    assert!(
        !reposted_vm.is_resolved(),
        "a re-posted notification is pending"
    );
}

/// DISP-004 — a disposed confirmation's kept commands no longer resolve the hub
#[test]
fn disposed_confirmation_kept_commands_do_not_resolve() {
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Confirmation, "delete?");
    let vm = ConfirmationVm::with_hub(notification.clone(), hub.clone());
    let kept = [
        vm.approve_command(),
        vm.reject_command(),
        vm.dismiss_command(),
    ];
    assert!(kept.iter().all(Command::can_execute));

    vm.dispose();
    for command in &kept {
        command.execute();
    }

    assert!(kept.iter().all(|command| !command.can_execute()));
    assert_eq!(vm.reaction(), NotificationReaction::Pending);
    assert_eq!(hub.pending(), vec![notification]);
    assert!(!vm.is_resolved());
    assert_eq!(waiter.try_get(), None);
}

/// DISP-004 — repeated rendering-VM disposal keeps the first reaction
#[test]
fn repeated_rendering_vm_dispose_keeps_the_first_reaction() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let (confirmation, confirmation_waiter) =
        hub.post_with_waiter(NotificationType::Confirmation, "proceed?");
    let confirmation_vm = ConfirmationVm::with_scheduler(
        confirmation.clone(),
        hub.clone(),
        scheduler.clone(),
        300_000,
    );
    let kept_reject = confirmation_vm.reject_command();

    confirmation_vm.approve();
    confirmation_vm.dispose();
    confirmation_vm.dispose();
    kept_reject.execute();
    confirmation_vm.reject();

    assert_eq!(confirmation_vm.reaction(), NotificationReaction::Approve);
    assert!(confirmation_vm.is_resolved());
    assert_eq!(confirmation_waiter.wait(), NotificationReaction::Approve);

    let (notification, notification_waiter) =
        hub.post_with_waiter(NotificationType::Notification, "info");
    let notification_vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    let kept_dismiss = notification_vm.dismiss_command();

    notification_vm.dispose();
    notification_vm.dispose();
    kept_dismiss.execute();
    scheduler.advance_by(Duration::from_millis(10_000));

    assert!(!kept_dismiss.can_execute());
    assert!(!notification_vm.is_resolved());
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Pending);
    assert_eq!(hub.pending(), vec![notification]);

    hub.dispose();
    assert_eq!(notification_waiter.wait(), NotificationReaction::Pending);
}

/// NOTIF-016 — Deterministic behavior under injected TestScheduler / fake clock
#[test]
fn manual_clock_expiry_is_deterministic() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "info");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    let snapshots = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = snapshots.clone();
    let _subscription = hub
        .pending_stream()
        .subscribe(move |pending| observed.lock().unwrap().push(pending.len()));
    let baseline = snapshots.lock().unwrap().len();

    scheduler.advance_by(Duration::from_millis(9_999));
    assert_eq!(vm.remaining_time_ms(), 1);
    assert!(!vm.is_resolved());
    assert_eq!(snapshots.lock().unwrap().len(), baseline);

    scheduler.advance_by(Duration::from_millis(1));

    assert_eq!(vm.remaining_time_ms(), 0);
    assert_eq!(vm.opacity(), 0.0);
    assert!(vm.is_resolved());
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert_eq!(waiter.wait(), NotificationReaction::Approve);
    assert_eq!(
        snapshots.lock().unwrap()[baseline..],
        [0],
        "auto-dismiss fires exactly once at the lifespan"
    );

    scheduler.advance_by(Duration::from_millis(10_000));

    assert_eq!(vm.remaining_time_ms(), 0);
    assert_eq!(vm.opacity(), 0.0);
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert_eq!(
        snapshots.lock().unwrap().len(),
        baseline + 1,
        "no further effects after the lifespan"
    );
}

/// NOTIF-017 — Hub dispose resolves in-flight waiters with Pending
#[test]
fn hub_dispose_resolves_waiters_pending() {
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "info");
    let recorder = hub.pending_changed().record(16);
    let values = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = values.clone();
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = completed.clone();
    let _subscription = hub.pending_stream().subscribe_with_completion(
        move |pending| seen.lock().unwrap().push(pending),
        move || {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
    );
    let values_before = values.lock().unwrap().len();

    hub.dispose();

    assert_eq!(waiter.wait(), NotificationReaction::Pending);
    assert!(hub.pending().is_empty());
    assert_eq!(completed.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        values.lock().unwrap().len(),
        values_before,
        "dispose sends no final snapshot (ADR-0197)"
    );
    assert!(
        recorder.is_empty(),
        "dispose sends no pending message (ADR-0197)"
    );

    hub.resolve(notification.id, NotificationReaction::Approve);
    hub.dispose();

    assert_eq!(hub.reaction(notification.id), NotificationReaction::Pending);
    assert_eq!(completed.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(
        values.lock().unwrap().len(),
        values_before,
        "a later Resolve and a second dispose send nothing"
    );
}

/// NOTIF-019 — NotificationVM remaining time and opacity stop at resolution or disposal
#[test]
fn notification_vm_render_state_stops_at_resolution_or_disposal() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();

    let dismissed = NotificationVm::with_scheduler(
        hub.post(NotificationType::Notification, "dismissed"),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    dismissed.dismiss_command().execute();
    scheduler.advance_by(Duration::from_millis(10_000));
    assert_eq!(dismissed.remaining_time_ms(), 10_000);
    assert_eq!(dismissed.opacity(), 1.0);

    let disposed = NotificationVm::with_scheduler(
        hub.post(NotificationType::Notification, "disposed"),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    disposed.dispose();
    scheduler.advance_by(Duration::from_millis(10_000));
    assert_eq!(disposed.remaining_time_ms(), 10_000);
    assert_eq!(disposed.opacity(), 1.0);

    let partial = NotificationVm::with_scheduler(
        hub.post(NotificationType::Notification, "partial"),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    scheduler.advance_by(Duration::from_millis(4_000));
    partial.dismiss_command().execute();
    scheduler.advance_by(Duration::from_millis(6_000));
    assert_eq!(partial.remaining_time_ms(), 6_000);
    assert!((partial.opacity() - 0.6).abs() <= 0.01);
}

#[test]
fn confirmation_and_hub_resolution_keep_the_render_state() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let confirmation = ConfirmationVm::with_scheduler(
        hub.post(NotificationType::Confirmation, "confirm?"),
        hub.clone(),
        scheduler.clone(),
        300_000,
    );
    scheduler.advance_by(Duration::from_millis(60_000));
    confirmation.approve();
    scheduler.advance_by(Duration::from_millis(240_000));
    assert_eq!(confirmation.remaining_time_ms(), 240_000);
    assert!((confirmation.opacity() - 0.8).abs() <= 0.01);

    let notification = hub.post(NotificationType::Notification, "external");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );
    scheduler.advance_by(Duration::from_millis(3_000));
    hub.resolve(notification.id, NotificationReaction::Reject);
    scheduler.advance_by(Duration::from_millis(10_000));
    assert_eq!(vm.remaining_time_ms(), 7_000);
    assert!((vm.opacity() - 0.7).abs() <= 0.01);
}

/// NOTIF-020 — A Pending subscription made after hub dispose receives completion only
#[test]
fn pending_subscription_after_dispose_receives_completion_only() {
    let hub = NotificationHub::new();
    hub.post(NotificationType::Notification, "info");
    hub.dispose();

    let values = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<Notification>>::new()));
    let seen = values.clone();
    let completed = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let observed = completed.clone();
    let _subscription = hub.pending_stream().subscribe_with_completion(
        move |pending| seen.lock().unwrap().push(pending),
        move || {
            observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        },
    );
    let plain_values = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<Notification>>::new()));
    let plain_seen = plain_values.clone();
    let _plain = hub
        .pending_stream()
        .subscribe(move |pending| plain_seen.lock().unwrap().push(pending));

    assert!(
        values.lock().unwrap().is_empty(),
        "no snapshot after dispose"
    );
    assert!(plain_values.lock().unwrap().is_empty());
    assert_eq!(completed.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn subscription_inside_a_disposing_callback_receives_completion_only() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    let hub = NotificationHub::new();
    let late_values = Arc::new(Mutex::new(Vec::<Vec<Notification>>::new()));
    let late_completions = Arc::new(AtomicUsize::new(0));
    let late_subscription = Arc::new(Mutex::new(None));
    let fired = Arc::new(AtomicBool::new(false));
    let callback_hub = hub.clone();
    let callback_values = late_values.clone();
    let callback_completions = late_completions.clone();
    let callback_subscription = late_subscription.clone();
    let _subscription = hub.pending_stream().subscribe(move |pending| {
        if pending.is_empty() || fired.swap(true, Ordering::SeqCst) {
            return;
        }
        callback_hub.dispose();
        let values = callback_values.clone();
        let completions = callback_completions.clone();
        let subscription = callback_hub.pending_stream().subscribe_with_completion(
            move |pending| values.lock().unwrap().push(pending),
            move || {
                completions.fetch_add(1, Ordering::SeqCst);
            },
        );
        *callback_subscription.lock().unwrap() = Some(subscription);
    });

    hub.post(NotificationType::Notification, "info");

    assert!(late_values.lock().unwrap().is_empty(), "no replay");
    assert_eq!(late_completions.load(Ordering::SeqCst), 1);
}

#[test]
fn notification_vm_over_a_disposed_hub_constructs_normally() {
    let hub = NotificationHub::new();
    let notification = Notification::new(NotificationType::Notification, "late");
    hub.dispose();

    let vm = NotificationVm::with_hub(notification, hub.clone(), 10_000);
    assert!(!vm.is_resolved());

    vm.dismiss();

    assert!(vm.is_resolved());
    assert!(hub.pending().is_empty());
}

#[test]
fn concurrent_dispose_returns_after_queued_terminal_publication_and_completions() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Mutex};

    let hub = NotificationHub::new();
    let (_target, target_waiter) =
        hub.post_with_waiter(NotificationType::Notification, "dispose-target");
    let blocker = Notification::new(NotificationType::Notification, "blocker");
    let completions = Arc::new(AtomicUsize::new(0));
    let completed = completions.clone();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let release = release_rx.clone();
    let _subscription = hub.pending_stream().subscribe_with_completion(
        move |pending| {
            if pending.len() == 2 {
                entered_tx.send(()).unwrap();
                release.lock().unwrap().recv().unwrap();
            }
        },
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    let posting_hub = hub.clone();
    let poster = std::thread::spawn(move || posting_hub.post_notification(blocker));
    entered_rx.recv().unwrap();

    let (returned_tx, returned_rx) = mpsc::channel();
    let disposing_hub = hub.clone();
    let disposer = std::thread::spawn(move || {
        disposing_hub.dispose();
        returned_tx.send(()).unwrap();
    });
    while !hub.pending().is_empty() {
        std::thread::yield_now();
    }
    let returned_before_terminal = returned_rx
        .recv_timeout(std::time::Duration::from_millis(50))
        .is_ok();
    assert_eq!(target_waiter.try_get(), None);
    assert_eq!(completions.load(Ordering::SeqCst), 0);

    release_tx.send(()).unwrap();
    let blocker_waiter = poster.join().unwrap();
    disposer.join().unwrap();

    assert!(
        !returned_before_terminal,
        "dispose returned before its terminal publication and callbacks"
    );
    assert_eq!(returned_rx.try_recv(), Ok(()));
    assert_eq!(target_waiter.try_get(), Some(NotificationReaction::Pending));
    assert_eq!(
        blocker_waiter.try_get(),
        Some(NotificationReaction::Pending)
    );
    assert_eq!(completions.load(Ordering::SeqCst), 1);
}

/// DISP-003 — concurrent disposal of a thread-safe hub performs terminal work once
///
/// `dispose()` returns `()`, so "exactly one caller claims teardown" is observed
/// through its single-shot effects: one completion and no snapshot.
/// A `pending_stream()` recorder observes the snapshots (ADR-0211).
#[test]
fn concurrent_notification_hub_dispose_completes_once_without_a_snapshot() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::Duration;

    for iteration in 0..100 {
        let hub = NotificationHub::new();
        let (_notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "info");
        let completions = Arc::new(AtomicUsize::new(0));
        let completed = completions.clone();
        let _subscription = hub.pending_stream().subscribe_with_completion(
            |_| {},
            move || {
                completed.fetch_add(1, Ordering::SeqCst);
            },
        );
        let (_recorder, committed) = record_committed_snapshots(&hub);
        let barrier = Arc::new(Barrier::new(32));
        let threads = (0..32)
            .map(|_| {
                let hub = hub.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    hub.dispose();
                })
            })
            .collect::<Vec<_>>();

        for thread in threads {
            thread.join().unwrap();
        }

        assert!(
            committed.lock().unwrap().is_empty(),
            "iteration {iteration}: dispose publishes no snapshot"
        );
        assert_eq!(
            completions.load(Ordering::SeqCst),
            1,
            "iteration {iteration}: completion must publish exactly once"
        );
        let (reaction_tx, reaction_rx) = mpsc::channel();
        std::thread::spawn(move || reaction_tx.send(waiter.wait()).unwrap());
        assert_eq!(
            reaction_rx.recv_timeout(Duration::from_secs(1)),
            Ok(NotificationReaction::Pending),
            "iteration {iteration}: the in-flight waiter must resolve with the safe result"
        );
    }
}

#[test]
fn post_racing_dispose_never_orphans_its_waiter() {
    use std::sync::{mpsc, Arc, Barrier};
    use std::time::Duration;

    for iteration in 0..200 {
        let hub = NotificationHub::new();
        let notification = Notification::new(NotificationType::Notification, "race");
        let barrier = Arc::new(Barrier::new(3));
        let (waiter_tx, waiter_rx) = mpsc::channel();
        let poster = {
            let hub = hub.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                waiter_tx.send(hub.post_notification(notification)).unwrap();
            })
        };
        let disposer = {
            let hub = hub.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                hub.dispose();
            })
        };
        barrier.wait();
        poster.join().unwrap();
        disposer.join().unwrap();
        let waiter = waiter_rx.recv().unwrap();
        let (reaction_tx, reaction_rx) = mpsc::channel();
        std::thread::spawn(move || reaction_tx.send(waiter.wait()).unwrap());

        assert_eq!(
            reaction_rx.recv_timeout(Duration::from_secs(1)),
            Ok(NotificationReaction::Pending),
            "iteration {iteration} orphaned a waiter"
        );
    }
}

/// NOTIF-017 — a post after dispose keeps a stored terminal reaction
#[test]
fn post_after_dispose_keeps_a_stored_reaction() {
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    hub.resolve(notification.id, NotificationReaction::Approve);
    hub.dispose();

    let waiter = hub.post_notification(notification.clone());

    assert_eq!(waiter.try_get(), Some(NotificationReaction::Pending));
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
}

/// Subscribes a handler to the `can_execute_changed` hub of each command in
/// `observed`. Each handler records `can_execute()` of every command in
/// `read`, then runs `then`.
fn record_command_state(
    observed: &[vmx::RelayCommand],
    read: Vec<vmx::RelayCommand>,
    then: impl Fn() + Send + Sync + Clone + 'static,
) -> (
    std::sync::Arc<std::sync::Mutex<Vec<bool>>>,
    Vec<vmx::Subscription>,
) {
    let reads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscriptions = observed
        .iter()
        .map(|command| {
            let reads = reads.clone();
            let read = read.clone();
            let then = then.clone();
            command.can_execute_changed().subscribe(move |_| {
                reads
                    .lock()
                    .unwrap()
                    .extend(read.iter().map(Command::can_execute));
                then();
            })
        })
        .collect();
    (reads, subscriptions)
}

/// NOTIF-018 — commands report `CanExecute == false` during VM disposal
#[test]
fn confirmation_commands_report_false_during_disposal() {
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Confirmation, "confirm?");
    let vm = ConfirmationVm::with_hub(notification.clone(), hub.clone());
    let commands = vec![
        vm.dismiss_command(),
        vm.approve_command(),
        vm.reject_command(),
    ];
    let reject = vm.reject_command();
    let (reads, _subscriptions) =
        record_command_state(&commands, commands.clone(), move || reject.execute());

    vm.dispose();

    let first = reads.lock().unwrap().clone();
    assert!(!first.is_empty(), "the handlers ran");
    assert!(
        first.iter().all(|can_execute| !can_execute),
        "a command reported can_execute() during disposal: {first:?}"
    );
    assert!(!vm.is_resolved());
    assert_eq!(hub.pending(), vec![notification.clone()]);
    assert_eq!(waiter.try_get(), None, "the posted waiter has not resolved");

    vm.dispose();

    assert_eq!(
        *reads.lock().unwrap(),
        first,
        "a second dispose runs no handler"
    );
    assert_eq!(hub.pending(), vec![notification]);
    assert_eq!(waiter.try_get(), None);
}

/// NOTIF-018 — the dismiss command reports `CanExecute == false` during disposal
#[test]
fn notification_dismiss_command_reports_false_during_disposal() {
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "info");
    let vm = NotificationVm::with_hub(notification, hub, 10_000);
    let dismiss = vec![vm.dismiss_command()];
    let (reads, _subscriptions) = record_command_state(&dismiss, dismiss.clone(), || {});

    vm.dispose();

    let reads = reads.lock().unwrap().clone();
    assert!(!reads.is_empty(), "the handler ran");
    assert!(reads.iter().all(|can_execute| !can_execute));
}

#[test]
fn notification_vm_expires_in_real_time_with_system_scheduler() {
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "real time");
    let vm = NotificationVm::with_scheduler(notification.clone(), hub.clone(), SystemScheduler, 50);

    assert!(
        eventually(Duration::from_secs(2), || hub.reaction(notification.id)
            == NotificationReaction::Approve),
        "the notification expires without a manual advance"
    );
    assert!(vm.is_resolved());
    assert_eq!(vm.remaining_time_ms(), 0);
    assert_eq!(vm.opacity(), 0.0);
}

#[test]
fn notification_vm_with_hub_expires_in_real_time() {
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "with_hub");
    let vm = NotificationVm::with_hub(notification.clone(), hub.clone(), 50);

    assert!(
        eventually(Duration::from_secs(2), || hub.reaction(notification.id)
            == NotificationReaction::Approve),
        "with_hub uses the real-time SystemScheduler"
    );
    assert!(vm.is_resolved());
}

#[test]
fn confirmation_vm_stays_pending_after_lifespan_under_virtual_scheduler() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Confirmation, "decide?");
    let vm = ConfirmationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    scheduler.advance_by(Duration::from_millis(4_000));
    assert_eq!(vm.remaining_time_ms(), 6_000);
    scheduler.advance_by(Duration::from_millis(20_000));

    assert_eq!(vm.remaining_time_ms(), 0);
    assert_eq!(vm.opacity(), 0.0);
    assert!(!vm.is_resolved(), "an expired confirmation stays pending");
    assert_eq!(hub.pending(), vec![notification]);
    assert_eq!(waiter.try_get(), None);
}

#[test]
fn observed_hub_resolution_stops_the_clock_without_a_read() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "external");
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    scheduler.advance_by(Duration::from_millis(2_500));
    hub.resolve(notification.id, NotificationReaction::Reject);
    scheduler.advance_by(Duration::from_millis(20_000));

    assert_eq!(vm.remaining_time_ms(), 7_500);
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Reject);
}

/// NOTIF-021 — The expiry timeline with a panicking Pending subscriber: the clock advance
/// returns, the VM resolves, and the Post waiter completes. The test does not isolate
/// which catch contains the panic (see ADR-0257).
#[test]
fn notification_vm_expiry_timeline_with_a_panicking_pending_subscriber() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "expiry");
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    // Fails when the committed Pending list is empty, that is, at resolution.
    let ran_at_resolution = Arc::new(AtomicBool::new(false));
    let flag = ran_at_resolution.clone();
    let _failing = hub.pending_stream().subscribe(move |pending| {
        if pending.is_empty() {
            flag.store(true, Ordering::SeqCst);
            panic!("the Pending subscriber fails on an empty list");
        }
    });
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    let advanced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scheduler.advance_by(Duration::from_millis(10_000));
    }));

    assert!(
        ran_at_resolution.load(Ordering::SeqCst),
        "the failing subscriber saw the empty list, so the failure was exercised"
    );
    assert!(
        advanced.is_ok(),
        "the failure does not raise into the code that advances the clock"
    );
    assert!(vm.is_resolved(), "the expiry resolves the notification");
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert_eq!(
        waiter.try_get(),
        Some(NotificationReaction::Approve),
        "the awaitable from Post completes"
    );
}

/// NOTIF-021 — The auto-dismiss timeline with a panicking Pending-changed subscriber: the
/// clock advance returns, the VM resolves, and the Post waiter completes. The test does not
/// isolate which catch contains the panic (see ADR-0257).
#[test]
fn notification_vm_auto_dismiss_timeline_with_a_panicking_pending_changed_subscriber() {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};

    struct PanicWake;

    impl Wake for PanicWake {
        fn wake(self: Arc<Self>) {
            panic!("the waiter waker fails");
        }
    }

    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let (notification, waiter) =
        hub.post_with_waiter(NotificationType::Notification, "hub failure");
    // Fails on the pending-changed message that the resolution publishes.
    let ran_at_resolution = Arc::new(AtomicBool::new(false));
    let flag = ran_at_resolution.clone();
    let _failing = hub.pending_changed().subscribe(move |_| {
        flag.store(true, Ordering::SeqCst);
        panic!("the pending-changed subscriber fails");
    });
    let mut polled_waiter = waiter.clone();
    let waker = Waker::from(Arc::new(PanicWake));
    let mut context = Context::from_waker(&waker);
    assert_eq!(
        Pin::new(&mut polled_waiter).poll(&mut context),
        Poll::Pending
    );
    let vm = NotificationVm::with_scheduler(
        notification.clone(),
        hub.clone(),
        scheduler.clone(),
        10_000,
    );

    let advanced = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        scheduler.advance_by(Duration::from_millis(10_000));
    }));

    assert!(
        ran_at_resolution.load(Ordering::SeqCst),
        "the failing subscriber ran at resolution, so the failure was exercised"
    );
    assert!(
        advanced.is_ok(),
        "the hub failure does not raise into the code that advances the clock"
    );
    assert!(
        vm.is_resolved(),
        "the auto-dismiss resolves the notification"
    );
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert_eq!(
        waiter.try_get(),
        Some(NotificationReaction::Approve),
        "the awaitable from Post completes"
    );
}

/// NOTIF-022 — a failing Pending subscriber drops no snapshot
#[test]
fn failing_pending_subscriber_drops_no_snapshot() {
    let hub = NotificationHub::new();
    let n1 = hub.post(NotificationType::Notification, "n1");
    let n1_id = n1.id;
    let resolver = hub.clone();
    let _resolve = hub.pending_stream().subscribe(move |pending| {
        if pending.len() == 2 {
            resolver.resolve(n1_id, NotificationReaction::Approve);
        }
    });
    let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let fail = armed.clone();
    let _failing = hub.pending_stream().subscribe(move |pending| {
        if pending.len() == 2 && fail.swap(false, std::sync::atomic::Ordering::SeqCst) {
            panic!("subscriber fails");
        }
    });
    let (_recorder, committed) = record_committed_snapshots(&hub);

    let n2 = hub.post(NotificationType::Notification, "n2");

    assert_eq!(
        *committed.lock().unwrap(),
        vec![vec![n1.clone(), n2.clone()], vec![n2.clone()]]
    );
    assert_eq!(hub.pending(), vec![n2]);
}

/// NOTIF-023 — A failing Pending subscriber takes the call-fed route of Resolve: the call
/// returns, the later subscriber receives the empty list, and the Post waiter completes.
#[test]
fn resolve_with_a_failing_pending_subscriber_returns_and_later_subscribers_see_empty() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "resolve");
    // A fails on the empty list, which only the resolution publishes. It is armed
    // after its replayed snapshot, so the subscription itself does not fail.
    let armed = Arc::new(AtomicBool::new(false));
    let fail = armed.clone();
    let _failing = hub.pending_stream().subscribe(move |pending| {
        if pending.is_empty() && fail.load(Ordering::SeqCst) {
            panic!("the Pending subscriber A fails on the empty list");
        }
    });
    armed.store(true, Ordering::SeqCst);
    // B subscribes after A, so it receives each committed snapshot after A's failure.
    let (_recorder, committed) = record_committed_snapshots(&hub);

    let id = notification.id;
    let resolved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hub.resolve(id, NotificationReaction::Approve);
    }));

    assert!(
        resolved.is_ok(),
        "Resolve returns normally although A fails"
    );
    assert_eq!(
        committed.lock().unwrap().last(),
        Some(&Vec::new()),
        "the later subscriber B receives the empty list"
    );
    assert_eq!(waiter.try_get(), Some(NotificationReaction::Approve));
}

/// NOTIF-023 — A failing Pending subscriber does not stop ConfirmationVM from resolving: the
/// approve call returns normally, and the VM reports the resolution it raised.
#[test]
fn confirmation_approve_with_a_failing_pending_subscriber_still_resolves_the_vm() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let hub = NotificationHub::new();
    let (notification, waiter) = hub.post_with_waiter(NotificationType::Confirmation, "confirm?");
    // Fails on the empty list, which only the approval publishes.
    let ran_at_resolution = Arc::new(AtomicBool::new(false));
    let flag = ran_at_resolution.clone();
    let _failing = hub.pending_stream().subscribe(move |pending| {
        if pending.is_empty() {
            flag.store(true, Ordering::SeqCst);
            panic!("the Pending subscriber fails on the empty list");
        }
    });
    let vm = ConfirmationVm::with_hub(notification.clone(), hub.clone());
    let approve = vm.approve_command();

    let approved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| approve.execute()));

    assert!(
        ran_at_resolution.load(Ordering::SeqCst),
        "the failing subscriber ran on the resolve emission, so the failure was exercised"
    );
    assert!(approved.is_ok(), "the approve call returns normally");
    // Rust exposes no IsResolved change stream. The VM sets its resolved state before it
    // calls the hub, so the state it reports is raised even though A failed.
    assert!(vm.is_resolved(), "the IsResolved state is raised");
    assert_eq!(hub.reaction(notification.id), NotificationReaction::Approve);
    assert_eq!(waiter.try_get(), Some(NotificationReaction::Approve));
}

/// NOTIF-023 — A Pending subscriber whose completion fails does not make Dispose raise, and
/// every open waiter completes with Pending.
#[test]
fn hub_dispose_with_a_failing_pending_completion_returns_and_completes_waiters() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let hub = NotificationHub::new();
    let (_notification, waiter) = hub.post_with_waiter(NotificationType::Notification, "dispose");
    let completions = Arc::new(AtomicUsize::new(0));
    let observed = completions.clone();
    let _failing = hub.pending_stream().subscribe_with_completion(
        |_pending| {},
        move || {
            observed.fetch_add(1, Ordering::SeqCst);
            panic!("the Pending completion fails");
        },
    );

    let disposed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hub.dispose()));

    assert!(
        disposed.is_ok(),
        "Dispose returns normally although the completion fails"
    );
    assert_eq!(completions.load(Ordering::SeqCst), 1, "the completion ran");
    assert_eq!(waiter.try_get(), Some(NotificationReaction::Pending));
}

/// The bound on each step of a cycle test. A cycle that is not refused blocks
/// forever, so the bound turns the hang into a failure.
const CYCLE_BOUND: Duration = Duration::from_secs(3);

/// The bound on thread B's poll of the wait-for-graph seam (#2749).
#[cfg(feature = "test-seams")]
const SEAM_BOUND: Duration = Duration::from_secs(5);

/// Returns once the drainer that `drainer` names waits to send on thread B's message hub
/// batch, so B's next call waits for that drainer and closes a cycle (#2749). Only the
/// `test-seams` feature exports the wait-for-graph seam, so a build without it sleeps.
fn await_drainer_send_wait(drainer: Result<ThreadId, RecvTimeoutError>) {
    #[cfg(feature = "test-seams")]
    assert!(
        drainer.is_ok_and(|id| eventually(SEAM_BOUND, || vmx::wait_registered_for_testing(id))),
        "the drainer's send waits on thread B's batch"
    );
    #[cfg(not(feature = "test-seams"))]
    {
        let _ = drainer;
        thread::sleep(Duration::from_millis(300));
    }
}

/// The message that a notification subscriber sends on a message hub.
fn cycle_ping() -> Message {
    Message::Custom {
        sender_id: 0,
        sender_name: "NotificationCycle".into(),
        name: "ping".to_string(),
    }
}

/// NOTIF-024 — A Resolve on a second thread that waits for the hub's drainer records its wait
/// in the wait-for graph, so a cycle through a message hub batch is refused: the Resolve
/// returns, both threads finish, and the snapshots are delivered in order.
#[test]
fn resolve_waiting_on_the_drainer_through_a_message_batch_cycle_is_refused() {
    let hub = NotificationHub::new();
    let messages = MessageHub::new();
    let n1 = hub.post(NotificationType::Notification, "n1");
    let n2 = hub.post(NotificationType::Notification, "n2");
    let recorded = Snapshots::default();
    let seen = recorded.clone();
    let observer_messages = messages.clone();
    let observer_n2 = n2.clone();
    let (delivering_tx, delivering_rx) = channel();
    // The observer runs on the drainer. On [n2] it signals B, then sends on the message hub.
    let _observer = hub.pending_stream().subscribe(move |pending| {
        seen.lock().unwrap().push(pending.clone());
        if pending == [observer_n2.clone()] {
            let _ = delivering_tx.send(thread::current().id());
            observer_messages.send(cycle_ping());
        }
    });

    let (batch_open_tx, batch_open_rx) = channel();
    let (b_done_tx, b_done_rx) = channel();
    let b_hub = hub.clone();
    let b_messages = messages.clone();
    let b_id = n2.id;
    let b = thread::spawn(move || {
        b_messages.batch(|| {
            let _ = batch_open_tx.send(());
            await_drainer_send_wait(delivering_rx.recv_timeout(CYCLE_BOUND));
            b_hub.resolve(b_id, NotificationReaction::Approve);
        });
        let _ = b_done_tx.send(());
    });

    let a_hub = hub.clone();
    let a_id = n1.id;
    let (a_done_tx, a_done_rx) = channel();
    let a = thread::spawn(move || {
        let _ = batch_open_rx.recv_timeout(CYCLE_BOUND);
        a_hub.resolve(a_id, NotificationReaction::Approve);
        let _ = a_done_tx.send(());
    });

    let a_finished = a_done_rx.recv_timeout(CYCLE_BOUND).is_ok();
    let b_finished = b_done_rx.recv_timeout(CYCLE_BOUND).is_ok();
    assert!(
        a_finished,
        "thread A's Resolve of n1 returns within the bound"
    );
    assert!(
        b_finished,
        "thread B's batch and Resolve of n2 return within the bound"
    );
    a.join().expect("thread A finished without panicking");
    b.join().expect("thread B finished without panicking");
    assert_eq!(
        *recorded.lock().unwrap(),
        vec![vec![n1.clone(), n2.clone()], vec![n2.clone()], Vec::new()],
        "the snapshots are delivered in order: the subscription, then [n2], then the empty list"
    );
}

/// NOTIF-024 — A second Dispose on a thread that waits for the hub's drainer records its wait,
/// so a cycle through a message hub batch is refused: the second Dispose returns at once.
#[test]
fn second_dispose_waiting_on_the_drainer_through_a_message_batch_cycle_is_refused() {
    let hub = NotificationHub::new();
    let messages = MessageHub::new();
    let n1 = hub.post(NotificationType::Notification, "n1");
    let recorded = Snapshots::default();
    let seen = recorded.clone();
    let observer_hub = hub.clone();
    let observer_messages = messages.clone();
    let (disposed_tx, disposed_rx) = channel();
    // The observer runs on the drainer. On the empty list it disposes the hub, which
    // queues the terminal publication behind this delivery, then sends on the message hub.
    let _observer = hub.pending_stream().subscribe(move |pending| {
        seen.lock().unwrap().push(pending.clone());
        if pending.is_empty() {
            observer_hub.dispose();
            let _ = disposed_tx.send(thread::current().id());
            observer_messages.send(cycle_ping());
        }
    });

    let (batch_open_tx, batch_open_rx) = channel();
    let (b_done_tx, b_done_rx) = channel();
    let b_hub = hub.clone();
    let b_messages = messages.clone();
    let b = thread::spawn(move || {
        b_messages.batch(|| {
            let _ = batch_open_tx.send(());
            await_drainer_send_wait(disposed_rx.recv_timeout(CYCLE_BOUND));
            b_hub.dispose();
        });
        let _ = b_done_tx.send(());
    });

    let a_hub = hub.clone();
    let a_id = n1.id;
    let (a_done_tx, a_done_rx) = channel();
    let a = thread::spawn(move || {
        let _ = batch_open_rx.recv_timeout(CYCLE_BOUND);
        a_hub.resolve(a_id, NotificationReaction::Approve);
        let _ = a_done_tx.send(());
    });

    let a_finished = a_done_rx.recv_timeout(CYCLE_BOUND).is_ok();
    let b_finished = b_done_rx.recv_timeout(CYCLE_BOUND).is_ok();
    assert!(
        a_finished,
        "thread A's Resolve of n1 returns within the bound"
    );
    assert!(
        b_finished,
        "thread B's batch and second Dispose return within the bound"
    );
    a.join().expect("thread A finished without panicking");
    b.join().expect("thread B finished without panicking");
    assert_eq!(
        *recorded.lock().unwrap(),
        vec![vec![n1.clone()], Vec::new()],
        "the subscription replays [n1], then the resolution delivers the empty list"
    );
}

/// NOTIF-024 — An expiry on the VMx timer thread delivers a snapshot whose subscriber sends on a
/// message hub batch that another thread holds, and that thread's Resolve would wait for the
/// timer. The cycle is refused, so the timer finishes its delivery and runs a later action.
#[test]
fn notification_expiry_on_the_timer_survives_a_message_batch_cycle() {
    let hub = NotificationHub::new();
    let messages = MessageHub::new();
    let n1 = hub.post(NotificationType::Notification, "expiring");
    let n2 = hub.post(NotificationType::Notification, "n2");
    let recorded = Snapshots::default();
    let seen = recorded.clone();
    let observer_messages = messages.clone();
    let observer_n2 = n2.clone();
    let (delivering_tx, delivering_rx) = channel();
    // The expiry resolves n1, so the timer thread drains [n2] and runs this observer.
    let _observer = hub.pending_stream().subscribe(move |pending| {
        seen.lock().unwrap().push(pending.clone());
        if pending == [observer_n2.clone()] {
            let _ = delivering_tx.send(thread::current().id());
            observer_messages.send(cycle_ping());
        }
    });

    let (batch_open_tx, batch_open_rx) = channel();
    let (b_done_tx, b_done_rx) = channel();
    let b_hub = hub.clone();
    let b_messages = messages.clone();
    let b_id = n2.id;
    let b = thread::spawn(move || {
        b_messages.batch(|| {
            let _ = batch_open_tx.send(());
            await_drainer_send_wait(delivering_rx.recv_timeout(CYCLE_BOUND));
            b_hub.resolve(b_id, NotificationReaction::Approve);
        });
        let _ = b_done_tx.send(());
    });

    // The batch is open before the lifespan starts, so the expiry happens inside the cycle.
    batch_open_rx
        .recv_timeout(CYCLE_BOUND)
        .expect("thread B opened its batch");
    let _vm = NotificationVm::with_scheduler(n1.clone(), hub.clone(), SystemScheduler::new(), 50);
    let (later_tx, later_rx) = channel();
    let _later = SystemScheduler::new().schedule(
        Duration::from_millis(100),
        Box::new(move || {
            let _ = later_tx.send(());
        }),
    );

    let later_ran = later_rx.recv_timeout(CYCLE_BOUND).is_ok();
    let b_finished = b_done_rx.recv_timeout(CYCLE_BOUND).is_ok();
    assert!(
        later_ran,
        "a later scheduled action runs on the VMx timer thread within the bound"
    );
    assert!(
        b_finished,
        "thread B's batch and Resolve of n2 return within the bound"
    );
    b.join().expect("thread B finished without panicking");
    assert_eq!(
        *recorded.lock().unwrap(),
        vec![vec![n1.clone(), n2.clone()], vec![n2.clone()], Vec::new()],
        "the snapshots are delivered in order: the subscription, then [n2], then the empty list"
    );
}

/// The names that a first resolution sends, in order.
const RESOLUTION_NAMES: [&str; 3] = ["is_resolved", "remaining_time_ms", "opacity"];
/// The names that one decay tick sends, in order.
const TICK_NAMES: [&str; 2] = ["remaining_time_ms", "opacity"];

type PropertyNames = std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>;

/// Records the property names that `changes` sends from now on.
fn record_property_names(
    changes: &ReadOnlyValueStream<&'static str>,
) -> (ValueSubscription, PropertyNames) {
    let names = PropertyNames::default();
    let recorded = names.clone();
    let subscription = changes.subscribe(move |name| recorded.lock().unwrap().push(name));
    (subscription, names)
}

#[test]
fn dismiss_sends_the_resolution_names_once() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler, 10_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());

    vm.dismiss();
    vm.dismiss();

    assert_eq!(vm.lifespan_ms(), 10_000);
    assert_eq!(*names.lock().unwrap(), RESOLUTION_NAMES);
}

#[test]
fn a_hub_resolution_sends_the_resolution_names() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification.clone(), hub.clone(), scheduler, 10_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());

    hub.resolve(notification.id, NotificationReaction::Approve);

    assert_eq!(*names.lock().unwrap(), RESOLUTION_NAMES);
}

#[test]
fn lifespan_expiry_sends_the_resolution_names() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());

    scheduler.advance_by(Duration::from_secs(10));

    assert_eq!(*names.lock().unwrap(), RESOLUTION_NAMES);
}

#[test]
fn decay_ticks_send_a_pair_each_interval_until_the_resolution() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000)
        .with_tick_interval(1_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());

    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(*names.lock().unwrap(), TICK_NAMES);

    scheduler.advance_by(Duration::from_secs(9));
    let mut expected = TICK_NAMES.repeat(9);
    expected.extend(RESOLUTION_NAMES);
    assert_eq!(*names.lock().unwrap(), expected);

    scheduler.advance_by(Duration::from_secs(5));
    assert_eq!(*names.lock().unwrap(), expected);
}

#[test]
fn no_tick_interval_sends_nothing_before_the_lifespan_ends() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());

    scheduler.advance_by(Duration::from_secs(1));

    assert!(names.lock().unwrap().is_empty());
}

#[test]
fn dispose_completes_the_property_stream_once_and_sends_nothing_after() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000)
        .with_tick_interval(1_000);
    let names = PropertyNames::default();
    let sink = names.clone();
    let completions = std::sync::Arc::new(AtomicUsize::new(0));
    let completed = completions.clone();
    let _subscription = vm.property_changes().subscribe_with_completion(
        move |name| sink.lock().unwrap().push(name),
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    scheduler.advance_by(Duration::from_secs(1));
    vm.dispose();
    vm.dispose();
    scheduler.advance_by(Duration::from_secs(10));
    vm.dismiss();

    assert_eq!(completions.load(Ordering::SeqCst), 1);
    assert_eq!(*names.lock().unwrap(), TICK_NAMES);
}

#[test]
fn a_confirmation_sends_the_names_for_ticks_and_approval_and_nothing_after() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Confirmation, "Delete?");
    let vm = ConfirmationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000)
        .with_tick_interval(1_000);
    let (_subscription, names) = record_property_names(&vm.property_changes());
    assert_eq!(vm.lifespan_ms(), 10_000);

    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(*names.lock().unwrap(), TICK_NAMES);

    vm.approve();
    let mut expected = TICK_NAMES.to_vec();
    expected.extend(RESOLUTION_NAMES);
    assert_eq!(*names.lock().unwrap(), expected);

    scheduler.advance_by(Duration::from_secs(10));
    assert_eq!(*names.lock().unwrap(), expected);
}

#[test]
fn a_panicking_property_subscriber_does_not_stop_the_resolution() {
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "n");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler, 10_000);
    let calls = std::sync::Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let _subscription = vm.property_changes().subscribe(move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("the first property change fails");
        }
    });

    vm.dismiss();

    assert!(vm.is_resolved());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "the failing subscriber still receives all three names"
    );
}

/// NOTIF-025 — `property_changes()` sends `is_resolved`, `remaining_time_ms`, `opacity` on the
/// first resolution and `remaining_time_ms`, `opacity` on each decay tick; no tick interval sends
/// no tick name; a VM built after the hub resolved its notification reports `is_resolved() == true`.
#[test]
fn notif_025_change_stream_tick_interval_and_late_construction() {
    // First resolution: the names come in this order.
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "resolve");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler, 10_000);
    let (_resolve_subscription, resolve_names) = record_property_names(&vm.property_changes());

    vm.dismiss();

    assert_eq!(
        *resolve_names.lock().unwrap(),
        RESOLUTION_NAMES,
        "NOTIF-025: the first resolution sends is_resolved, remaining_time_ms, opacity"
    );

    // Each decay tick: remaining_time_ms, then opacity.
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "tick");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000)
        .with_tick_interval(1_000);
    let (_tick_subscription, tick_names) = record_property_names(&vm.property_changes());

    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(
        *tick_names.lock().unwrap(),
        TICK_NAMES,
        "NOTIF-025: the first decay tick sends remaining_time_ms, then opacity"
    );
    scheduler.advance_by(Duration::from_secs(2));
    assert_eq!(
        *tick_names.lock().unwrap(),
        TICK_NAMES.repeat(3),
        "NOTIF-025: each later decay tick sends remaining_time_ms, then opacity"
    );

    // No tick interval (the default): no change before the lifespan ends.
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "poll");
    let vm = NotificationVm::with_scheduler(notification, hub, scheduler.clone(), 10_000);
    let (_poll_subscription, poll_names) = record_property_names(&vm.property_changes());

    scheduler.advance_by(Duration::from_secs(3));
    assert!(
        poll_names.lock().unwrap().is_empty(),
        "NOTIF-025: no tick interval sends no tick change"
    );

    // Late construction: the hub resolved the notification before the VM was built.
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "late");
    hub.resolve(notification.id, NotificationReaction::Approve);
    let scheduler = VirtualTimeScheduler::new();
    let late_vm = NotificationVm::with_scheduler(notification, hub, scheduler, 10_000);

    assert!(
        late_vm.is_resolved(),
        "NOTIF-025: a VM built after the hub resolved reports is_resolved() == true"
    );
}

/// NOTIF-026 — a no-expiry NotificationVM never auto-dismisses and keeps full opacity.
#[test]
fn notif_026_no_expiry_notification_vm_never_auto_dismisses() {
    // Dismissed: still pending at 120 s, then resolved with the lifespan kept.
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "sticky");
    let vm = NotificationVm::without_expiry(notification.clone(), hub.clone(), scheduler.clone());
    assert_eq!(vm.lifespan_ms(), 60_000);

    scheduler.advance_by(Duration::from_secs(120));
    assert!(
        !vm.is_resolved(),
        "NOTIF-026: a no-expiry VM is not resolved at 120 s"
    );
    assert_eq!(
        hub.pending(),
        vec![notification.clone()],
        "NOTIF-026: the notification is still pending at 120 s"
    );
    assert_eq!(
        vm.remaining_time_ms(),
        60_000,
        "NOTIF-026: remaining time equals the 60 s lifespan at 120 s"
    );
    assert_eq!(vm.opacity(), 1.0, "NOTIF-026: opacity is 1.0 at 120 s");

    vm.dismiss_command().execute();
    assert!(
        vm.is_resolved(),
        "NOTIF-026: DismissCommand resolves the VM"
    );
    assert_eq!(
        hub.reaction(notification.id),
        NotificationReaction::Approve,
        "NOTIF-026: DismissCommand resolves the hub with Approve"
    );
    assert_eq!(
        vm.remaining_time_ms(),
        60_000,
        "NOTIF-026: remaining time keeps the lifespan after resolution"
    );
    assert_eq!(
        vm.opacity(),
        1.0,
        "NOTIF-026: opacity keeps 1.0 after resolution"
    );

    // Disposed: still pending after 120 s, and opacity stays 1.0.
    let scheduler = VirtualTimeScheduler::new();
    let hub = NotificationHub::new();
    let notification = hub.post(NotificationType::Notification, "sticky disposed");
    let disposed =
        NotificationVm::without_expiry(notification.clone(), hub.clone(), scheduler.clone());
    disposed.dispose();
    scheduler.advance_by(Duration::from_secs(120));
    assert_eq!(
        hub.pending(),
        vec![notification],
        "NOTIF-026: disposal leaves the notification pending"
    );
    assert_eq!(
        disposed.remaining_time_ms(),
        60_000,
        "NOTIF-026: remaining time keeps the lifespan after disposal"
    );
    assert_eq!(
        disposed.opacity(),
        1.0,
        "NOTIF-026: opacity keeps 1.0 after disposal"
    );
}

/// NOTIF-027 — a post from synchronous code needs no event loop or async runtime.
#[test]
fn notif_027_post_from_synchronous_code_needs_no_async_runtime() {
    let hub = NotificationHub::new();
    let latest = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = latest.clone();
    let _subscription = hub
        .pending_stream()
        .subscribe(move |pending| *observed.lock().unwrap() = pending);

    let notification = hub.post(NotificationType::Notification, "info");

    assert!(
        latest.lock().unwrap().contains(&notification),
        "NOTIF-027: the latest Pending value holds the notification when post returns"
    );
    assert!(hub.pending().contains(&notification));
    let null_waiter = NullNotificationHub::new().post_notification(notification);
    assert_eq!(
        null_waiter.wait(),
        NotificationReaction::Approve,
        "NOTIF-027: the null hub post returns an approved waiter"
    );
}
