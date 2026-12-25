//! The command combinators (R10.7, R10.8) and the library commands (R10.10):
//! ports `fix-r2` L236-L264, `attack-r1-commands` K4, `attack-r2-commands`
//! CM1 to CM4 and `fix-r1` L132-L156; checks that every command of the closed
//! list runs its predicate untracked, and that the `EXP-006` and `FORM-043`
//! counts hold with tracked predicates on.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::commands::{gate, on_hub, signal, Raises};
use super::native::Watch;
use super::support::{observers, serial, Names};
use crate::reactive::activate;
use crate::{
    AsyncRelayCommand, AsyncResourceStatus, AsyncResourceVm, AsyncValue, ChoiceState, Command,
    CommandExt, ComponentVm, CompositeCommand, CompositeVm, ConfirmationDecoratorCommand,
    ExpandableState, FormVm, MessageHub, ModeledCrudCommands, PagedComposition, RelayCommand,
    RelayCommandOf, TokenPagedComposition, NO_HOOK, NO_PREDICATE,
};

// ── R10.8: the combinators ───────────────────────────────────────────────────

#[test]
fn a_decorator_forwards_its_inner_raise_once_and_raises_once_for_its_own_predicate() {
    // R10.8 (prototype: fix-r2 L236-L264)
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let (_other, other_open) = gate("other", true);
    let item = ComponentVm::new("item");
    let save = item
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(open => move || open.get())));
    let guarded = save.wrap_with(
        Some(with!(other_open => move || other_open.get())),
        NO_HOOK,
        NO_HOOK,
    );
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = guarded
        .can_execute_changed()
        .subscribe(with!(guarded, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            guarded.can_execute();
        }));
    assert!(guarded.can_execute());
    other_open.set(false).unwrap();
    assert_eq!(
        raises.load(Ordering::SeqCst),
        1,
        "the decorator's own predicate"
    );
    open.set(false).unwrap();
    assert_eq!(
        raises.load(Ordering::SeqCst),
        2,
        "the inner command's raise, forwarded once"
    );
}

#[test]
fn a_computed_over_a_decorator_reads_its_extra_predicate_but_not_its_inner_command() {
    // R10.8: the inner command is evaluated untracked, so a change of its
    // input reaches the computed once, through the forwarded raise
    let _serial = serial();
    let hub = MessageHub::new();
    let (_inner_gate, inner_open) = gate("inner", true);
    let (_extra_gate, extra_open) = gate("extra", true);
    let inner =
        RelayCommand::noop().with_can_execute(with!(inner_open => move || inner_open.get()));
    let decorator = inner.wrap_with(
        Some(with!(extra_open => move || extra_open.get())),
        NO_HOOK,
        NO_HOOK,
    );
    let watch = Watch::new(&hub, with!(decorator => move || decorator.can_execute()));
    inner_open.set(false).unwrap();
    assert_eq!(watch.runs(), 1);
    assert!(!watch.c.get());
    inner_open.set(true).unwrap();
    assert_eq!(watch.runs(), 1);
    extra_open.set(false).unwrap();
    assert!(watch.runs() >= 1);
    assert!(!watch.c.get());
    assert!(decorator.is_predicate_tracked());
    let plain = RelayCommand::noop().wrap_with(NO_PREDICATE, NO_HOOK, NO_HOOK);
    assert!(
        !plain.is_predicate_tracked(),
        "no extra predicate, no frame"
    );
}

#[test]
fn a_disposed_decorator_raises_nothing_more_and_keeps_no_edge() {
    // R10.9: the extra predicate's set goes with the decorator
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let decorator =
        RelayCommand::noop().wrap_with(Some(with!(open => move || open.get())), NO_HOOK, NO_HOOK);
    let raises = Raises::on(decorator.can_execute_changed());
    assert!(decorator.can_execute());
    assert_eq!(observers(&open.0.node), 1);
    decorator.dispose();
    assert_eq!(raises.take(), 1, "the disposal's own message");
    assert_eq!(observers(&open.0.node), 0);
    open.set(false).unwrap();
    assert_eq!(raises.take(), 0);
}

#[test]
fn succeed_with_forwards_each_tracked_raise_of_its_helper_commands() {
    // R10.8 (prototype: attack-r2-commands CM3)
    let _serial = serial();
    let (_first, first) = gate("first", true);
    let (_second, second) = gate("second", true);
    let toolbar = ComponentVm::new("toolbar");
    let a = toolbar
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(first => move || first.get())));
    let b = toolbar
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(second => move || second.get())));
    let both = a.succeed_with(b);
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = both
        .can_execute_changed()
        .subscribe(with!(both, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            both.can_execute();
        }));
    assert!(both.can_execute());
    first.set(false).unwrap();
    second.set(false).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 2);
}

#[test]
fn a_confirmation_decorator_forwards_the_tracked_and_the_imperative_raise() {
    // R10.8: it has no frame and only forwards
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let inner = RelayCommand::noop().with_can_execute(with!(open => move || open.get()));
    let confirmed = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    let raises = Raises::on(confirmed.can_execute_changed());
    assert!(confirmed.can_execute());
    open.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    inner.raise_can_execute_changed();
    assert_eq!(raises.take(), 1);
}

#[test]
fn a_computed_over_a_wrapper_follows_its_forwarded_raises() {
    // R10.7, R10.8: a computed over a composite's `can_execute()` records the
    // composite's raise node, which each forwarded raise commits
    let _serial = serial();
    let hub = MessageHub::new();
    let outside = Arc::new(AtomicBool::new(false));
    let inner = RelayCommand::noop().with_can_execute(with!(outside => move || {
        outside.load(Ordering::SeqCst)
    }));
    let composite = CompositeCommand::from_commands(vec![inner.clone()]);
    let confirmed = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    let over_composite = Watch::new(&hub, with!(composite => move || composite.can_execute()));
    let over_confirmed = Watch::new(&hub, with!(confirmed => move || confirmed.can_execute()));
    let over_reason = Watch::new(&hub, with!(confirmed => move || confirmed.blocked_reason()));
    outside.store(true, Ordering::SeqCst);
    inner.raise_can_execute_changed();
    assert!(over_composite.c.get());
    assert!(over_confirmed.c.get());
    assert_eq!(over_composite.runs(), 1);
    assert_eq!(over_confirmed.runs(), 1);
    assert_eq!(over_reason.runs(), 1);
}

#[test]
fn a_composite_commits_its_own_raise_node_when_it_forwards_and_when_it_is_disposed() {
    // R10.7, R10.8: the second child is not evaluated while the first can
    // execute, so only the composite's raise node reaches the computed
    let _serial = serial();
    let hub = MessageHub::new();
    let first = RelayCommand::noop();
    let second = RelayCommand::noop();
    let composite = CompositeCommand::from_commands(vec![first, second.clone()]);
    let watch = Watch::new(&hub, with!(composite => move || composite.can_execute()));
    second.raise_can_execute_changed();
    assert_eq!(watch.runs(), 1, "the forwarded raise");
    composite.dispose();
    assert_eq!(watch.runs(), 1, "the disposal's message");
    assert!(!watch.c.get());
}

#[test]
fn wrap_with_over_a_reload_command_is_raised_when_its_predicates_state_changes() {
    // R10.8 (prototype: attack-r2-commands CM1)
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let query = AsyncResourceVm::new("query", |_| Ok("data".to_string()));
    query.load_async().join().unwrap().unwrap();
    assert_eq!(query.resource_status(), AsyncResourceStatus::Ready);
    let retry =
        query
            .reload_command()
            .wrap_with(Some(with!(open => move || open.get())), NO_HOOK, NO_HOOK);
    assert!(retry.can_execute());
    let raises = Raises::on(retry.can_execute_changed());
    open.set(false).unwrap();
    assert!(!retry.can_execute());
    assert_eq!(
        raises.take(),
        1,
        "the bound control is told to re-query once"
    );
}

#[test]
fn a_helper_command_over_a_reload_command_and_state_is_raised() {
    // R10.7 (prototype: attack-r2-commands CM2, the control for CM1)
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let item = ComponentVm::new("item");
    let query = AsyncResourceVm::new("query", |_| Ok("data".to_string()));
    query.load_async().join().unwrap().unwrap();
    let reload = query.reload_command();
    let retry = item.reactive().async_relay_command(
        AsyncRelayCommand::builder()
            .task(|_| Ok(()))
            .predicate(with!(reload, open => move || reload.can_execute() && open.get())),
    );
    assert!(retry.can_execute());
    let raises = Raises::on(retry.can_execute_changed());
    open.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    assert!(!retry.can_execute());
}

#[test]
fn a_predicate_that_delegates_to_a_reload_command_is_raised_when_it_raises() {
    // R10.7 (prototype: attack-r1-commands K4): Idle to Loading to Ready
    let _serial = serial();
    let item = ComponentVm::new("item");
    let query = AsyncResourceVm::new("query", |_| Ok("data".to_string()));
    let reload = query.reload_command();
    let retry = item.reactive().relay_command(
        RelayCommand::builder().can_execute(with!(reload => move || reload.can_execute())),
    );
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = retry
        .can_execute_changed()
        .subscribe(with!(retry, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            retry.can_execute();
        }));
    assert!(!retry.can_execute(), "Idle: nothing to reload");
    query.load_async().join().unwrap().unwrap();
    assert_eq!(
        raises.load(Ordering::SeqCst),
        2,
        "raised when Loading starts and when it completes"
    );
    assert!(retry.can_execute());
}

#[test]
fn a_predicate_over_a_computed_of_a_view_model_activated_later_keeps_raising() {
    // R10.2, R3.10 (prototype: attack-r2-commands CM4)
    let _serial = serial();
    let source = ComponentVm::new("source");
    let n = source.reactive().observable("n", 0).unwrap();
    let positive = source
        .reactive()
        .computed("positive", with!(n => move || n.get() > 0))
        .unwrap();
    let consumer = ComponentVm::new("consumer");
    let go = consumer.reactive().relay_command(
        RelayCommand::builder().can_execute(with!(positive => move || positive.get())),
    );
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = go
        .can_execute_changed()
        .subscribe(with!(go, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            go.can_execute();
        }));
    assert!(!go.can_execute(), "a plain call: the frame reads n");
    activate(&source);
    n.set(1).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 1);
    n.set(2).unwrap();
    n.set(0).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 2);
    assert!(!go.can_execute());
}

// ── R10.7: computeds over library commands ───────────────────────────────────

#[test]
fn a_computed_over_a_built_in_command_of_another_view_model_follows_its_raises() {
    // R10.7 (prototype: fix-r1 L132-L156): the row becomes Constructed, and
    // its select command raises
    let _serial = serial();
    let hub = MessageHub::new();
    let list = CompositeVm::<ComponentVm>::with_services(
        "list",
        hub.clone(),
        crate::NullDispatcher::new(),
    );
    let row = on_hub("row", &hub);
    list.add(row.clone()).unwrap();
    let picker = on_hub("picker", &hub);
    let can_pick = picker
        .reactive()
        .computed(
            "can_pick",
            with!(row => move || row.select_command().can_execute()),
        )
        .unwrap();
    activate(&picker);
    assert!(!can_pick.get());
    let names = Names::of(&hub);
    list.construct().unwrap();
    let names = names.take();
    assert_eq!(
        names
            .iter()
            .filter(|name| *name == "picker.can_pick")
            .count(),
        1,
        "{names:?}"
    );
    assert!(can_pick.get());
}

#[test]
fn a_computed_over_the_update_command_follows_the_current_changed_trigger() {
    // R10.7, R10.10: the trigger raises through the update command, which
    // commits its raise node
    let _serial = serial();
    let hub = MessageHub::new();
    let current = Arc::new(Mutex::new(None::<i32>));
    let changed = MessageHub::new();
    let crud = ModeledCrudCommands::with_current_changed(
        with!(current => move || *current.lock().unwrap()),
        || {},
        |_| {},
        |_| {},
        Some(changed.clone()),
    );
    let update = crud.update_current_command();
    let watch = Watch::new(&hub, with!(update => move || update.can_execute()));
    assert!(!watch.c.get());
    *current.lock().unwrap() = Some(1);
    signal(&changed);
    assert_eq!(watch.runs(), 1);
    assert!(watch.c.get());
}

#[test]
fn disposing_modeled_crud_commands_inside_a_computed_is_refused_as_one() {
    // R5.7, R16.7: nothing is half disposed; the trigger still raises
    let _serial = serial();
    let hub = MessageHub::new();
    let changed = MessageHub::new();
    let crud = Arc::new(ModeledCrudCommands::with_current_changed(
        || Some(1),
        || {},
        |_| {},
        |_| {},
        Some(changed.clone()),
    ));
    let watch = Watch::new(
        &hub,
        with!(crud => move || {
            crud.dispose();
            0
        }),
    );
    assert!(super::support::is_write(&watch.c.try_get()));
    crate::reactive::take_reports();
    let update = crud.update_current_command();
    assert!(update.can_execute());
    let raises = Raises::on(update.can_execute_changed());
    signal(&changed);
    assert_eq!(raises.take(), 1);
    assert!(crud.create_new_command().can_execute());
}

// ── R10.10: the library commands ─────────────────────────────────────────────

/// The five built-in commands of a view-model (spec 05 §5).
fn built_ins(commands: [RelayCommand; 5]) -> bool {
    commands
        .iter()
        .all(|command| !command.is_predicate_tracked())
}

#[test]
fn the_built_in_commands_of_every_view_model_run_their_predicates_untracked() {
    // R10.10: spec 05 §5, through `ComponentCommands::new` and
    // `with_liveness`
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    assert!(built_ins([
        vm.select_command(),
        vm.deselect_command(),
        vm.select_next_command(),
        vm.select_previous_command(),
        vm.reconstruct_command(),
    ]));
    let list = CompositeVm::<ComponentVm>::new("list");
    assert!(built_ins([
        list.select_command(),
        list.deselect_command(),
        list.select_next_command(),
        list.select_previous_command(),
        list.reconstruct_command(),
    ]));
}

#[test]
fn the_commands_of_a_form_run_their_predicates_untracked() {
    // R10.10: `approve_command` and `deny_command`
    let _serial = serial();
    let form = FormVm::new("form", 1);
    assert!(!form.approve_command().is_predicate_tracked());
    assert!(!form.deny_command().is_predicate_tracked());
}

#[test]
fn the_commands_of_expandable_state_run_their_predicates_untracked() {
    // R10.10
    let _serial = serial();
    let state = ExpandableState::new();
    assert!(!state.expand_command().is_predicate_tracked());
    assert!(!state.collapse_command().is_predicate_tracked());
    assert!(!state.toggle_expansion_command().is_predicate_tracked());
}

#[test]
fn the_select_command_of_choice_state_runs_its_predicate_untracked() {
    // R10.10
    let _serial = serial();
    let choice = ChoiceState::new(vec![1, 2]).unwrap();
    assert!(!choice.select_command().is_predicate_tracked());
}

#[test]
fn the_commands_of_modeled_crud_commands_run_their_predicates_untracked() {
    // R10.10: create, and the relays of update and delete
    let _serial = serial();
    let crud = ModeledCrudCommands::new(|| Some(1), || {}, |_| {}, |_| {});
    assert!(!crud.create_new_command().is_predicate_tracked());
    let (update, delete) = crud.relays();
    assert!(!update.is_predicate_tracked());
    assert!(!delete.is_predicate_tracked());
}

#[test]
fn the_commands_of_an_async_resource_run_their_predicates_untracked() {
    // R10.10: load, reload and cancel
    let _serial = serial();
    let resource = AsyncResourceVm::new("resource", |_| Ok(1));
    assert!(!resource.load_command().is_predicate_tracked());
    assert!(!resource.reload_command().is_predicate_tracked());
    assert!(!resource.cancel_command().is_predicate_tracked());
}

#[test]
fn the_commands_of_a_token_paged_composition_run_their_predicates_untracked() {
    // R10.10: load more and refresh
    let _serial = serial();
    let pager = TokenPagedComposition::<i32, i32>::new(None);
    assert!(!pager.load_more_command().is_predicate_tracked());
    assert!(!pager.refresh_command().is_predicate_tracked());
}

#[test]
fn the_page_commands_of_a_paged_composition_run_their_predicates_untracked() {
    // R10.10: the four page commands, built on their first read (ADR-0308)
    let _serial = serial();
    let pager = PagedComposition::new(vec![1, 2, 3], 1);
    assert!(!pager.move_to_first_page_command().is_predicate_tracked());
    assert!(!pager.move_to_previous_page_command().is_predicate_tracked());
    assert!(!pager.move_to_next_page_command().is_predicate_tracked());
    assert!(!pager.move_to_last_page_command().is_predicate_tracked());
}

#[cfg(feature = "notifications")]
#[test]
fn the_commands_of_the_notification_view_models_run_their_predicates_untracked() {
    // R10.10
    use crate::{ConfirmationVm, NotificationHub, NotificationType, NotificationVm};
    let _serial = serial();
    let notifications = NotificationHub::new();
    let vm = NotificationVm::new(notifications.post(NotificationType::Notification, "Saved"));
    let confirmation = ConfirmationVm::new(notifications.post(NotificationType::Confirmation, "?"));
    assert!(!vm.dismiss_command().is_predicate_tracked());
    assert!(!confirmation.approve_command().is_predicate_tracked());
    assert!(!confirmation.reject_command().is_predicate_tracked());
    assert!(!confirmation.dismiss_command().is_predicate_tracked());
}

#[test]
fn the_command_of_with_parameter_runs_its_predicate_untracked() {
    // R10.10 (inference): a parameter change does not raise the result
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let parameter = Arc::new(AtomicBool::new(true));
    let command =
        RelayCommandOf::<bool>::noop().with_can_execute(with!(open => move |value: &bool| {
            *value && open.get()
        }));
    let bound =
        command.with_parameter(with!(parameter => move || parameter.load(Ordering::SeqCst)));
    assert!(!bound.is_predicate_tracked());
    let raises = Raises::on(bound.can_execute_changed());
    assert!(bound.can_execute());
    open.set(false).unwrap();
    assert_eq!(
        raises.take(),
        1,
        "the parameterized command's raise is forwarded"
    );
}

#[test]
fn a_consumer_command_tracks_its_predicate() {
    // R10.2: the probe's control, and `untracked_predicate` on the builder of
    // a parameterized command
    let _serial = serial();
    assert!(RelayCommand::noop().is_predicate_tracked());
    assert!(RelayCommand::builder().build().is_predicate_tracked());
    assert!(RelayCommandOf::<i32>::noop().is_predicate_tracked());
    assert!(AsyncRelayCommand::noop().is_predicate_tracked());
    assert!(!RelayCommandOf::<i32>::builder()
        .untracked_predicate()
        .build()
        .is_predicate_tracked());
    assert!(!AsyncRelayCommand::builder()
        .untracked_predicate()
        .build()
        .is_predicate_tracked());
}

#[test]
fn an_expand_command_raises_once_per_expansion_change() {
    // R10.10: the EXP-006 counts hold with tracked predicates on (the
    // predicate reads the flag, not the native node; the probe test above
    // checks that it runs untracked)
    let _serial = serial();
    let state = ExpandableState::new();
    let expand = state.expand_command();
    let raises = Raises::on(expand.can_execute_changed());
    assert!(expand.can_execute());
    state.expand();
    assert_eq!(raises.take(), 1);
    assert!(!expand.can_execute());
    state.expand();
    assert_eq!(raises.take(), 0, "a no-op verb is not an expansion change");
    state.collapse();
    assert_eq!(raises.take(), 1);
}

#[test]
fn an_approve_command_raises_once_per_gate_change() {
    // R10.10 with tracked predicates on (the FORM-043 shape)
    let _serial = serial();
    let form = FormVm::builder()
        .persister(|_: &i32| Ok(()))
        .validator("value", |model: &i32| {
            (*model < 0).then(|| "bad".to_string())
        })
        .initial(1)
        .strict(true)
        .hub(MessageHub::new())
        .build()
        .unwrap();
    let command = form.approve_command();
    form.set_model(-1);
    assert!(!command.can_execute());
    let raises = Raises::on(command.can_execute_changed());
    // Dirty and invalid to clean and valid: both gates change.
    form.set_model(1);
    assert_eq!(raises.take(), 1);
    assert!(!command.can_execute());
    // Clean to dirty, still valid.
    form.set_model(2);
    assert_eq!(raises.take(), 1);
    assert!(command.can_execute());
    // Neither gate changes.
    form.set_model(3);
    assert_eq!(raises.take(), 0);
}

#[test]
fn composite_command_has_no_frame() {
    // R10.8: the composite only forwards, and keeps no set of its own
    let _serial = serial();
    let (_gate, open) = gate("gate", true);
    let child = RelayCommand::noop().with_can_execute(with!(open => move || open.get()));
    let composite = CompositeCommand::from_commands(vec![child]);
    let raises = Raises::on(composite.can_execute_changed());
    assert!(composite.can_execute());
    assert_eq!(
        observers(&open.0.node),
        1,
        "only the child's frame reads it"
    );
    open.set(false).unwrap();
    assert_eq!(raises.take(), 1, "the child's raise, forwarded once");
}
