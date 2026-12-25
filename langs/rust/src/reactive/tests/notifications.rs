//! Native nodes of the notification sub-package (R15.1 decides; #2136 step
//! 11): the view-models' `is_resolved`, `remaining_time_ms` and `opacity`,
//! which `property_changes` announces, and the hub's `pending`, which
//! `pending_changed` and `pending_stream` announce. Their operations inside
//! evaluation frames (R5.7, R16.7).

use std::time::Duration;

use super::library::{assert_released, computed_on};
use super::native::{count, on_hub, Watch};
use super::operations::{assert_refused, case, Case};
use super::support::{serial, Log, Names};
use crate::reactive::activate;
use crate::reactive::native::read;
use crate::{
    ConfirmationVm, MessageHub, NotificationHub, NotificationReaction, NotificationType,
    NotificationVm, VirtualTimeScheduler,
};

/// A notification view-model with a 10-second lifespan and a one-second
/// decay tick on a virtual clock.
fn ticking(hub: &NotificationHub) -> (NotificationVm, VirtualTimeScheduler) {
    let scheduler = VirtualTimeScheduler::new();
    let notification = hub.post(NotificationType::Notification, "Saved");
    let vm = NotificationVm::with_scheduler(notification, hub.clone(), scheduler.clone(), 10_000)
        .with_tick_interval(1_000);
    (vm, scheduler)
}

#[test]
fn a_notification_change_is_read_fresh_by_a_property_changes_subscriber() {
    // R15.1, R15.2: each announced name commits before `property_changes`
    // sends it, at a decay tick and at the first resolution.
    let _serial = serial();
    let hub = MessageHub::new();
    let notifications = NotificationHub::new();
    let (vm, scheduler) = ticking(&notifications);
    let (w, c) = computed_on(
        &hub,
        with!(vm => move || (vm.is_resolved(), vm.remaining_time_ms(), vm.opacity().to_bits())),
    );
    let seen = Log::new();
    let _changes = vm
        .property_changes()
        .subscribe(with!(c, seen => move |name| {
            let (resolved, remaining, _) = c.get();
            seen.push(format!("{name}: {resolved} {remaining}"));
        }));
    activate(&w);
    let names = Names::of(&hub);
    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(
        seen.take(),
        ["remaining_time_ms: false 9000", "opacity: false 9000"]
    );
    assert_eq!(count(&names.take(), "w.c"), 1, "a tick");
    vm.dismiss();
    assert_eq!(
        seen.take(),
        [
            "is_resolved: true 9000",
            "remaining_time_ms: true 9000",
            "opacity: true 9000"
        ]
    );
    assert_eq!(count(&names.take(), "w.c"), 1, "a resolution");
}

#[test]
fn a_computed_over_each_notification_getter_follows_its_announcements() {
    // R15.1: one node per announced name. A tick commits the clock's names
    // only; an expiry, an external hub resolution and a confirmation's
    // reaction each commit all three, once.
    let _serial = serial();
    let hub = MessageHub::new();
    let notifications = NotificationHub::new();
    let (vm, scheduler) = ticking(&notifications);
    let resolved = Watch::new(&hub, with!(vm => move || vm.is_resolved()));
    let remaining = Watch::new(&hub, with!(vm => move || vm.remaining_time_ms()));
    let opacity = Watch::new(&hub, with!(vm => move || vm.opacity().to_bits()));
    let runs = || [resolved.runs(), remaining.runs(), opacity.runs()];
    scheduler.advance_by(Duration::from_secs(1));
    assert_eq!(runs(), [0, 1, 1], "a tick");
    scheduler.advance_by(Duration::from_secs(9));
    assert!(resolved.c.get(), "the lifespan ended");
    assert_eq!(remaining.c.get(), 0);
    assert_eq!(runs()[0], 1, "the expiry resolves once");

    let external = NotificationVm::with_hub(
        notifications.post(NotificationType::Notification, "Synced"),
        notifications.clone(),
        60_000,
    );
    let watch = Watch::new(&hub, with!(external => move || external.is_resolved()));
    notifications.resolve(external.notification().id, NotificationReaction::Reject);
    assert_eq!((watch.runs(), watch.c.get()), (1, true), "a hub resolution");

    let confirmation = ConfirmationVm::with_hub(
        notifications.post(NotificationType::Confirmation, "Delete?"),
        notifications.clone(),
    );
    let watch = Watch::new(
        &hub,
        with!(confirmation => move || confirmation.is_resolved()),
    );
    confirmation.reject();
    assert_eq!((watch.runs(), watch.c.get()), (1, true), "a reaction");
}

#[test]
fn a_pending_change_is_read_fresh_by_the_hub_subscribers_and_announced_once() {
    // R15.1, R15.2: `pending`, and `reaction` with it, commit when the change
    // is queued, before `pending_stream` and `pending_changed` deliver it.
    let _serial = serial();
    let hub = MessageHub::new();
    let notifications = NotificationHub::new();
    let (w, c) = computed_on(
        &hub,
        with!(notifications => move || {
            let pending = notifications.pending();
            let reaction = pending.first().map(|first| notifications.reaction(first.id));
            (pending.len(), reaction)
        }),
    );
    let seen = Log::new();
    let _stream = notifications
        .pending_stream()
        .subscribe(with!(c, seen => move |_| seen.push(format!("stream {:?}", c.get()))));
    let _changed = notifications
        .pending_changed()
        .subscribe(with!(c, seen => move |_| seen.push(format!("changed {:?}", c.get()))));
    seen.take();
    activate(&w);
    let names = Names::of(&hub);
    let posted = notifications.post(NotificationType::Notification, "Saved");
    assert_eq!(
        seen.take(),
        ["stream (1, Some(Pending))", "changed (1, Some(Pending))"]
    );
    assert_eq!(count(&names.take(), "w.c"), 1, "a post");
    let reaction = Watch::new(
        &MessageHub::new(),
        with!(notifications => move || notifications.reaction(posted.id)),
    );
    notifications.resolve(posted.id, NotificationReaction::Approve);
    assert_eq!(seen.take(), ["stream (0, None)", "changed (0, None)"]);
    assert_eq!(count(&names.take(), "w.c"), 1, "a resolution");
    assert_eq!(
        (reaction.runs(), reaction.c.get()),
        (1, NotificationReaction::Approve)
    );
}

#[test]
fn a_disposal_releases_the_native_nodes_of_the_notification_classes() {
    // R15.1, R17.1.
    let _serial = serial();
    let hub = MessageHub::new();
    let notifications = NotificationHub::new();
    let notification = notifications.post(NotificationType::Notification, "Saved");
    let vm = NotificationVm::with_hub(notification, notifications.clone(), 60_000);
    assert_released(
        &hub,
        vm,
        "is_resolved",
        NotificationVm::is_resolved,
        NotificationVm::dispose,
    );
    let confirmation = ConfirmationVm::new(notifications.post(NotificationType::Confirmation, "?"));
    assert_released(
        &hub,
        confirmation,
        "opacity",
        |vm| vm.opacity().to_bits(),
        ConfirmationVm::dispose,
    );
    assert_released(
        &hub,
        notifications,
        "pending",
        |hub| hub.pending().len(),
        NotificationHub::dispose,
    );
}

#[test]
fn notification_operations_inside_a_computed_are_refused() {
    // R5.7, R16.7: a resolution, a post and a disposal change nothing.
    let _serial = serial();
    type Op<T> = (&'static str, fn(&T) -> Option<crate::VmxResult<()>>);
    fn cases<T: Clone + Send + Sync + 'static>(
        make: impl Fn() -> T,
        observe: fn(&T) -> String,
        ops: &[Op<T>],
    ) -> Vec<Case> {
        ops.iter()
            .map(|&(name, op)| {
                let subject = make();
                let observed = subject.clone();
                case(name, move || op(&subject), move || observe(&observed))
            })
            .collect()
    }
    let hub = NotificationHub::new();
    let notification_vm = cases::<NotificationVm>(
        || NotificationVm::new(hub.post(NotificationType::Notification, "Saved")),
        |vm| {
            format!(
                "{} {}",
                vm.is_resolved(),
                vm.dismiss_command().can_execute()
            )
        },
        &[
            ("NotificationVm::dismiss", |vm| {
                vm.dismiss();
                None
            }),
            ("NotificationVm::dispose", |vm| {
                vm.dispose();
                None
            }),
        ],
    );
    let confirmation = cases::<ConfirmationVm>(
        || ConfirmationVm::new(hub.post(NotificationType::Confirmation, "Delete?")),
        |vm| {
            format!(
                "{} {}",
                vm.is_resolved(),
                vm.approve_command().can_execute()
            )
        },
        &[
            ("ConfirmationVm::approve", |vm| {
                vm.approve();
                None
            }),
            ("ConfirmationVm::reject", |vm| {
                vm.reject();
                None
            }),
            ("ConfirmationVm::dismiss", |vm| {
                vm.dismiss();
                None
            }),
            ("ConfirmationVm::dispose", |vm| {
                vm.dispose();
                None
            }),
        ],
    );
    let notification_hub = cases::<NotificationHub>(
        || {
            let hub = NotificationHub::new();
            hub.post(NotificationType::Notification, "Saved");
            hub
        },
        |hub| {
            let pending = hub.pending();
            let reaction = pending.first().map(|first| hub.reaction(first.id));
            format!("{} {reaction:?}", pending.len())
        },
        &[
            ("NotificationHub::post", |hub| {
                hub.post(NotificationType::Notification, "More");
                None
            }),
            ("NotificationHub::post_with_waiter", |hub| {
                let (_, waiter) = hub.post_with_waiter(NotificationType::Notification, "More");
                assert_eq!(waiter.try_get(), Some(NotificationReaction::Pending));
                None
            }),
            ("NotificationHub::resolve", |hub| {
                hub.resolve(hub.pending()[0].id, NotificationReaction::Approve);
                None
            }),
            ("NotificationHub::dispose", |hub| {
                hub.dispose();
                None
            }),
        ],
    );
    assert_refused(
        [notification_vm, confirmation, notification_hub]
            .into_iter()
            .flatten(),
    );
}

#[test]
fn every_notification_source_resolves_its_native_node_names_and_rejects_others() {
    // R15.3: the names that `property_changes` and `pending_changed`
    // announce; any other name is the usage error.
    let _serial = serial();
    let hub = NotificationHub::new();
    let vm = NotificationVm::new(hub.post(NotificationType::Notification, "Saved"));
    let confirmation = ConfirmationVm::new(hub.post(NotificationType::Confirmation, "Delete?"));
    for name in ["is_resolved", "remaining_time_ms", "opacity"] {
        assert!(read(&vm, name, || ()).is_ok(), "{name}");
        assert!(read(&confirmation, name, || ()).is_ok(), "{name}");
    }
    assert!(read(&hub, "pending", || ()).is_ok());
    for unknown in [
        read(&vm, "pending", || ()),
        read(&confirmation, "reaction", || ()),
        read(&hub, "reaction", || ()),
    ] {
        assert!(matches!(unknown, Err(crate::VmxError::InvalidArgument(_))));
    }
}

#[test]
fn the_hub_and_a_resolution_hold_the_drain_until_their_sends_return() {
    // R15.2: a write that a subscriber makes during the library's own sends
    // is announced after them.
    let _serial = serial();
    let hub = MessageHub::new();
    let w = on_hub("w", &hub);
    let s = w.reactive().observable("s", 0).unwrap();
    let log = Log::new();
    let _announced = hub.subscribe(with!(log => move |message| {
        if let crate::Message::PropertyChanged(message) = message {
            log.push(format!("{}.{}", message.sender_name, message.property_name));
        }
    }));
    let notifications = NotificationHub::new();
    let _stream = notifications
        .pending_stream()
        .subscribe(with!(s => move |pending| s.set(pending.len()).unwrap()));
    let _changed = notifications
        .pending_changed()
        .subscribe(with!(log => move |_| log.push("pending_changed")));
    let posted = notifications.post(NotificationType::Notification, "Saved");
    assert_eq!(log.take(), ["pending_changed", "w.s"]);

    let vm = NotificationVm::with_hub(posted, notifications.clone(), 60_000);
    let _changes = vm
        .property_changes()
        .subscribe(with!(s, log => move |name| {
            if name == "is_resolved" {
                s.set(10).unwrap();
            }
            log.push(name);
        }));
    vm.dismiss();
    assert_eq!(
        log.take(),
        [
            "pending_changed",
            "w.s",
            "is_resolved",
            "remaining_time_ms",
            "opacity",
            "w.s"
        ]
    );
}

#[test]
fn a_notification_command_executed_inside_a_computed_resolves_nothing() {
    // R5.7, R16.7 (review P2): the resolution itself is refused, so a
    // command keeps the view-model and the hub in step.
    let _serial = serial();
    let hub = MessageHub::new();
    let notifications = NotificationHub::new();
    let notification = notifications.post(NotificationType::Notification, "Saved");
    let vm = NotificationVm::with_hub(notification.clone(), notifications.clone(), 60_000);
    let confirmation = ConfirmationVm::new(notifications.post(NotificationType::Confirmation, "?"));
    let commands = [
        vm.dismiss_command(),
        confirmation.approve_command(),
        confirmation.reject_command(),
        confirmation.dismiss_command(),
    ];
    for command in commands {
        let watch = Watch::new(
            &hub,
            with!(command => move || {
                command.execute();
                0
            }),
        );
        assert!(super::support::is_write(&watch.c.try_get()));
    }
    assert!(!vm.is_resolved() && !confirmation.is_resolved());
    assert_eq!(
        notifications.reaction(notification.id),
        NotificationReaction::Pending
    );
    assert_eq!(notifications.pending().len(), 2);
    assert_eq!(confirmation.reaction(), NotificationReaction::Pending);
    crate::reactive::take_reports();
}
