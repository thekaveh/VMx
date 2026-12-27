//! Tracked command predicates (R10.2 to R10.4, R10.6, R10.7, R10.9): ports
//! the prototype's `commands` (tracked predicates and helper commands),
//! `fix-r1` L132-L179, `fix-r2` L214-L234 and L344-L367,
//! `attack-r1-commands` K1 to K3, and the command cases of
//! `attack-r1-cycles` C1, `attack-r2-cycles` CC3 and `attack-r1-reentrancy`
//! R7. It also tests every construction path, the command executions inside
//! an evaluation frame (R5.7, R16.7), the release and the retention (R10.9,
//! R17.2), and `is_executing` across a disposal.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use super::native::Watch;
use super::support::{is_cycle_error, is_write, observers, serial, Log, Names};
use crate::reactive::{
    activate, set_development_diagnostics, take_reports, Computed, OwnedCommand, State,
};
use crate::{
    AsyncRelayCommand, AsyncValue, Command, CommandExt, ComponentVm, CompositeCommand,
    ConfirmationDecoratorCommand, DecoratorCommand, Message, MessageHub, MessageStream,
    NullDispatcher, RelayCommand, RelayCommandOf, Subscription, VmxError, NO_HOOK,
};

const BOUND: Duration = Duration::from_secs(5);

/// The messages on a command's change hub since the last `take`.
pub(super) struct Raises {
    count: Arc<AtomicUsize>,
    _subscription: Subscription,
}

impl Raises {
    pub(super) fn on(changes: MessageStream) -> Self {
        let count = Arc::new(AtomicUsize::new(0));
        let subscription = changes.subscribe(with!(count => move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        }));
        Self {
            count,
            _subscription: subscription,
        }
    }

    pub(super) fn take(&self) -> usize {
        self.count.swap(0, Ordering::SeqCst)
    }
}

/// A view-model `name` with the registered state `open` at `initial`.
pub(super) fn gate(name: &str, initial: bool) -> (ComponentVm, State<bool>) {
    let vm = ComponentVm::new(name);
    let open = vm.reactive().observable("open", initial).unwrap();
    (vm, open)
}

pub(super) fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

pub(super) fn signal(hub: &MessageHub) {
    hub.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger".into(),
        name: "changed".to_string(),
    });
}

/// The editor of the prototype's `commands` file: `text` and `locked`, and a
/// helper command `save` whose predicate counts its evaluations.
struct Editor {
    vm: ComponentVm,
    text: State<String>,
    locked: State<bool>,
    calls: Arc<AtomicUsize>,
    save: RelayCommand,
}

fn editor(hub: &MessageHub) -> Editor {
    let vm = on_hub("editor", hub);
    let text = vm.reactive().observable("text", String::new()).unwrap();
    let locked = vm.reactive().observable("locked", false).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let save = vm
        .reactive()
        .relay_command(
            RelayCommand::builder().can_execute(with!(text, locked, calls => move || {
                calls.fetch_add(1, Ordering::SeqCst);
                !text.get().is_empty() && !locked.get()
            })),
        );
    Editor {
        vm,
        text,
        locked,
        calls,
        save,
    }
}

// ── Tracked predicates (prototype: commands) ─────────────────────────────────

#[test]
fn a_change_of_a_read_node_raises_once_and_the_library_never_evaluates_the_predicate() {
    // R10.2, R10.3 (prototype: commands "raise once per settle that changes a
    // node of the set")
    let _serial = serial();
    let hub = MessageHub::new();
    let e = editor(&hub);
    activate(&e.vm);
    let raises = Raises::on(e.save.can_execute_changed());
    assert!(!e.save.can_execute());
    let evaluated = e.calls.load(Ordering::SeqCst);
    e.vm.reactive()
        .change(|| {
            e.text.set("x".to_string()).unwrap();
            e.locked.set(true).unwrap();
        })
        .unwrap();
    assert_eq!(raises.take(), 1);
    assert_eq!(
        e.calls.load(Ordering::SeqCst),
        evaluated,
        "the settle does not evaluate the predicate"
    );
    // The set was cleared at the raise (spec 04 §4): a second change of a
    // node it read raises nothing before a new evaluation.
    e.text.set("y".to_string()).unwrap();
    e.locked.set(false).unwrap();
    assert_eq!(raises.take(), 0);
    assert!(e.save.can_execute());
    e.text.set("yz".to_string()).unwrap();
    assert_eq!(raises.take(), 1);
}

#[test]
fn a_change_of_an_unread_node_and_a_change_that_changes_back_raise_nothing() {
    // R10.3 (prototype: commands "a write that does not touch the set raises
    // nothing")
    let _serial = serial();
    let hub = MessageHub::new();
    let e = editor(&hub);
    let other = e.vm.reactive().observable("other", 0).unwrap();
    e.text.set("x".to_string()).unwrap();
    assert!(e.save.can_execute());
    let raises = Raises::on(e.save.can_execute_changed());
    e.vm.reactive()
        .change(|| {
            e.locked.set(true).unwrap();
            e.locked.set(false).unwrap();
        })
        .unwrap();
    other.set(1).unwrap();
    assert_eq!(raises.take(), 0, "a change that changed back is no change");
}

#[test]
fn two_writes_in_one_drain_queue_one_raise() {
    // R10.3, R9.3: the first settle queues the raise and clears the set, so
    // the second write of the same drain finds no set
    let _serial = serial();
    let hub = MessageHub::new();
    let e = editor(&hub);
    let (_vm, go) = gate("go", false);
    let writer = RelayCommand::builder()
        .can_execute(with!(go => move || go.get()))
        .build();
    writer.can_execute();
    let _write = writer.can_execute_changed().subscribe(with!(e => move |_| {
        e.text.set("a".to_string()).unwrap();
        e.text.set("ab".to_string()).unwrap();
    }));
    assert!(!e.save.can_execute());
    let raises = Raises::on(e.save.can_execute_changed());
    go.set(true).unwrap();
    assert_eq!(raises.take(), 1);
    assert_eq!(e.text.peek(), "ab");
}

impl Clone for Editor {
    fn clone(&self) -> Self {
        Self {
            vm: self.vm.clone(),
            text: self.text.clone(),
            locked: self.locked.clone(),
            calls: Arc::clone(&self.calls),
            save: self.save.clone(),
        }
    }
}

#[test]
fn a_panicking_predicate_reads_false_and_keeps_the_reads_it_made() {
    // R10.4, R16.4 (prototype: commands "a throwing predicate reads as false
    // and keeps the reads it made")
    let _serial = serial();
    let vm = ComponentVm::new("editor");
    let text = vm.reactive().observable("text", String::new()).unwrap();
    let locked = vm.reactive().observable("locked", true).unwrap();
    let command = vm
        .reactive()
        .relay_command(
            RelayCommand::builder().can_execute(with!(text, locked => move || {
                if locked.get() {
                    panic!("locked");
                }
                text.get() == "go"
            })),
        );
    let raises = Raises::on(command.can_execute_changed());
    assert!(!command.can_execute());
    text.set("go".to_string()).unwrap();
    assert_eq!(raises.take(), 0, "text was not read before the panic");
    locked.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    assert!(command.can_execute());
    assert!(
        take_reports().is_empty(),
        "a predicate panic is not reported"
    );
}

#[test]
fn a_parameterized_command_tracks_the_union_of_its_reads_since_its_last_raise() {
    // R10.2, R10.3 (prototype: commands "a parameterized command tracks the
    // union of the reads since its last raise")
    let _serial = serial();
    let vm = ComponentVm::new("editor");
    let text = vm.reactive().observable("text", String::new()).unwrap();
    let locked = vm.reactive().observable("locked", false).unwrap();
    let pick = vm.reactive().relay_command_of(
        |_: String| {},
        Some(Box::new(with!(text, locked => move |choice: &String| {
            if choice == "a" {
                !text.get().is_empty()
            } else {
                !locked.get()
            }
        }))),
    );
    let raises = Raises::on(pick.can_execute_changed());
    assert!(!pick.can_execute(&"a".to_string()));
    assert!(pick.can_execute(&"b".to_string()));
    assert_eq!(pick.tracking().dependency_count(), 2);
    locked.set(true).unwrap();
    assert_eq!(raises.take(), 1);
    text.set("z".to_string()).unwrap();
    assert_eq!(raises.take(), 0, "the set was cleared at the raise");
}

#[test]
fn the_union_over_many_rows_keeps_one_entry_per_row() {
    // R10.2 (prototype: attack-r1-commands K3): the union is a set, so it
    // grows linearly; one change in it raises once
    let _serial = serial();
    let rows: Vec<crate::reactive::Source<bool>> = (0..8_000)
        .map(|_| crate::reactive::Source::signal(None, "locked", false))
        .collect();
    let rows = Arc::new(rows);
    let remove = RelayCommandOf::<usize>::builder()
        .predicate(with!(rows => move |row: &usize| !rows[*row].get()))
        .build();
    let raises = Raises::on(remove.can_execute_changed());
    for row in 0..rows.len() {
        assert!(remove.can_execute(&row));
    }
    assert_eq!(remove.tracking().dependency_count(), 8_000);
    // The same rows again add nothing.
    for row in 0..rows.len() {
        remove.can_execute(&row);
    }
    assert_eq!(remove.tracking().dependency_count(), 8_000);
    crate::reactive::change(|| {
        rows[1].set(true).unwrap();
        rows[7_999].set(true).unwrap();
    })
    .unwrap();
    assert_eq!(raises.take(), 1);
    assert_eq!(remove.tracking().dependency_count(), 0);
}

#[test]
fn a_computed_that_calls_can_execute_depends_on_the_same_nodes() {
    // R10.2, R10.7 (prototype: commands "a computed that calls canExecute()
    // depends on the same nodes")
    let _serial = serial();
    let hub = MessageHub::new();
    let e = editor(&hub);
    let toolbar = on_hub("toolbar", &hub);
    let save_visible = toolbar
        .reactive()
        .computed("save_visible", with!(e => move || e.save.can_execute()))
        .unwrap();
    activate(&toolbar);
    // The computed reads `text` itself, besides the frame (the empty text
    // ends the predicate before it reads `locked`).
    assert_eq!(observers(&e.text.0.node), 2);
    let names = Names::of(&hub);
    let order = Log::new();
    let _names = hub.subscribe(with!(order => move |message| {
        if let crate::Message::PropertyChanged(message) = message {
            order.push(message.property_name.to_string());
        }
    }));
    let _raises = e
        .save
        .can_execute_changed()
        .subscribe(with!(order => move |_| order.push("raise")));
    e.text.set("a".to_string()).unwrap();
    assert_eq!(names.take(), ["editor.text", "toolbar.save_visible"]);
    // R6.6: the settle that changed `text` announces the computed before
    // the command's raise is delivered.
    assert_eq!(order.take(), ["text", "save_visible", "raise"]);
    assert!(save_visible.get());
}

// ── Helper commands (prototype: commands) ────────────────────────────────────

#[test]
fn disposing_the_view_model_disposes_its_helper_commands() {
    // R10.1, R10.9 (prototype: commands "disposal of the view-model disposes
    // its commands"): `can_execute` is false and `execute` runs nothing
    let _serial = serial();
    let vm = ComponentVm::new("editor");
    let text = vm.reactive().observable("text", "x".to_string()).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let save = vm.reactive().relay_command(
        RelayCommand::builder()
            .action(with!(runs => move || {
                runs.fetch_add(1, Ordering::SeqCst);
            }))
            .can_execute(with!(text => move || !text.get().is_empty())),
    );
    let pick = vm.reactive().relay_command_of(
        with!(runs => move |_: i32| {
            runs.fetch_add(1, Ordering::SeqCst);
        }),
        None,
    );
    let load = vm
        .reactive()
        .async_relay_command(AsyncRelayCommand::builder().task(with!(runs => move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })));
    assert!(save.can_execute() && pick.can_execute(&1) && load.can_execute());
    vm.dispose().unwrap();
    assert!(!save.can_execute());
    assert!(!pick.can_execute(&1));
    assert!(!load.can_execute());
    save.execute();
    pick.execute(1);
    assert_eq!(load.execute_async().join().unwrap(), Ok(()));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn a_helper_passes_the_triggers_and_throw_on_cancel_through() {
    // R10.1 (prototype: commands "explicit triggers and throwOnCancel pass
    // through")
    let _serial = serial();
    let vm = ComponentVm::new("editor");
    let external = MessageHub::new();
    let triggered = vm
        .reactive()
        .relay_command(RelayCommand::builder().trigger(external.clone()));
    let raises = Raises::on(triggered.can_execute_changed());
    signal(&external);
    assert_eq!(raises.take(), 1);

    let (started, entered) = mpsc::channel();
    let running = vm.reactive().async_relay_command(
        AsyncRelayCommand::builder()
            .task(move |token| {
                let _ = started.send(());
                let deadline = std::time::Instant::now() + BOUND;
                while !token.is_cancelled() && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                Ok(())
            })
            .throw_on_cancel(),
    );
    let handle = running.execute_async();
    entered.recv_timeout(BOUND).expect("the task started");
    assert!(running.is_executing());
    running.cancel();
    assert_eq!(handle.join().unwrap(), Err(VmxError::Cancelled));
    vm.dispose().unwrap();
}

#[test]
fn a_helper_inside_a_computed_fails_it_and_returns_a_disposed_unowned_command() {
    // R5.7, R16.7: "every reactive helper"; nothing is registered with own()
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::new("owner");
    let owned = vm.core.owned_cleanup_count();
    let made: Arc<Mutex<Vec<bool>>> = Arc::default();
    let watch = Watch::new(
        &hub,
        with!(vm, made => move || {
            let relay = vm.reactive().relay_command(RelayCommand::builder());
            let of = vm.reactive().relay_command_of(|_: i32| {}, None);
            let asynchronous = vm.reactive().async_relay_command(AsyncRelayCommand::builder());
            made.lock().unwrap().push(
                !relay.can_execute() && !of.can_execute(&0) && !asynchronous.can_execute(),
            );
            0
        }),
    );
    assert!(is_write(&watch.c.try_get()));
    assert!(made.lock().unwrap().iter().all(|disposed| *disposed));
    assert_eq!(vm.core.owned_cleanup_count(), owned);
}

#[test]
fn a_forwarding_decorators_helper_commands_are_disposed_in_either_disposal_order() {
    // R3.8, R10.1, R10.9: the decorator's handle is the one of the view-model
    // it wraps, which owns the command
    let _serial = serial();
    for decorator_first in [true, false] {
        let inner = ComponentVm::new("inner");
        let decorator = crate::ForwardingComponentVm::new(inner.clone());
        let command = decorator.reactive().relay_command(RelayCommand::builder());
        assert!(command.can_execute());
        if decorator_first {
            decorator.dispose().unwrap();
        } else {
            inner.dispose().unwrap();
        }
        assert!(!command.can_execute(), "decorator first: {decorator_first}");
    }
}

#[test]
fn a_helper_of_a_disposed_view_model_returns_a_disposed_command() {
    // R10.1, R10.9: `own()` after Disposed runs the disposal at once
    let _serial = serial();
    let vm = ComponentVm::new("owner");
    vm.dispose().unwrap();
    let command = vm.reactive().relay_command(RelayCommand::builder());
    assert!(!command.can_execute());
}

#[test]
fn a_helper_of_a_view_model_that_is_gone_returns_a_disposed_command() {
    // R10.1: nothing owns the command, so it is disposed at once
    let _serial = serial();
    let vm = ComponentVm::new("owner");
    let handle = vm.reactive();
    drop(vm);
    let command = handle.relay_command(RelayCommand::builder());
    assert!(!command.can_execute());
}

#[test]
fn a_builder_trigger_raises_a_helper_command_and_its_raises_reach_a_computed() {
    // R10.1, R10.6, R10.7: a trigger for an input outside the graph
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::new("toolbar");
    let external = MessageHub::new();
    let ready = Arc::new(AtomicBool::new(false));
    let save = vm.reactive().relay_command(
        RelayCommand::builder()
            .can_execute(with!(ready => move || ready.load(Ordering::SeqCst)))
            .trigger(external.clone()),
    );
    let watch = Watch::new(&hub, with!(save => move || save.can_execute()));
    let raises = Raises::on(save.can_execute_changed());
    ready.store(true, Ordering::SeqCst);
    signal(&external);
    assert_eq!(raises.take(), 1);
    assert_eq!(watch.runs(), 1);
    assert!(watch.c.get());
}

// ── Construction paths (R10.2): one test per path ────────────────────────────

/// R10.2: the command that `build` makes over the gate `x` raises once per
/// change of `x` after an evaluation, and not again before the next one.
fn assert_tracks(build: impl FnOnce(State<bool>) -> (MessageStream, Box<dyn Fn() -> bool>)) {
    let _serial = serial();
    let (_vm, x) = gate("gate", true);
    let (changes, can_execute) = build(x.clone());
    let raises = Raises::on(changes);
    can_execute();
    x.set(false).unwrap();
    assert_eq!(raises.take(), 1, "a change of a read node raises once");
    x.set(true).unwrap();
    assert_eq!(raises.take(), 0, "the set was cleared at the raise");
    can_execute();
    x.set(false).unwrap();
    assert_eq!(raises.take(), 1);
}

/// A reason over `x`: blocked while `x` is false.
fn closed(x: State<bool>) -> impl Fn() -> Option<String> + Send + Sync + 'static {
    move || (!x.get()).then(|| "closed".to_string())
}

#[test]
fn relay_command_new_with_can_execute_tracks() {
    assert_tracks(|x| {
        let command = RelayCommand::new(|| {}).with_can_execute(move || x.get());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_noop_with_can_execute_tracks() {
    assert_tracks(|x| {
        let command = RelayCommand::noop().with_can_execute(move || x.get());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_new_shared_with_can_execute_tracks() {
    assert_tracks(|x| {
        let command = RelayCommand::new_shared(|| {}).with_can_execute(move || x.get());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_builder_can_execute_tracks() {
    assert_tracks(|x| {
        let command = RelayCommand::builder().can_execute(move || x.get()).build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_of_new_with_can_execute_tracks() {
    assert_tracks(|x| {
        let command = RelayCommandOf::<i32>::new(|_| {}).with_can_execute(move |_| x.get());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute(&1)),
        )
    });
}

#[test]
fn relay_command_of_builder_predicate_tracks() {
    assert_tracks(|x| {
        let command = RelayCommandOf::<i32>::builder()
            .predicate(move |_| x.get())
            .build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute(&1)),
        )
    });
}

#[test]
fn async_relay_command_new_with_can_execute_tracks() {
    assert_tracks(|x| {
        let command = AsyncRelayCommand::new(|_| Ok(())).with_can_execute(move || x.get());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn async_relay_command_builder_predicate_tracks() {
    assert_tracks(|x| {
        let command = AsyncRelayCommand::builder()
            .predicate(move || x.get())
            .build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_with_blocked_reason_tracks() {
    // The reason function is tracked with the predicate (inference, R10.2).
    assert_tracks(|x| {
        let command = RelayCommand::noop().with_blocked_reason(closed(x));
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_builder_blocked_reason_tracks() {
    assert_tracks(|x| {
        let command = RelayCommand::builder().blocked_reason(closed(x)).build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn relay_command_of_with_blocked_reason_tracks() {
    assert_tracks(|x| {
        let reason = closed(x);
        let command = RelayCommandOf::<i32>::noop().with_blocked_reason(move |_| reason());
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute(&1)),
        )
    });
}

#[test]
fn relay_command_of_builder_blocked_reason_tracks() {
    assert_tracks(|x| {
        let reason = closed(x);
        let command = RelayCommandOf::<i32>::builder()
            .blocked_reason(move |_| reason())
            .build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute(&1)),
        )
    });
}

#[test]
fn async_relay_command_with_blocked_reason_tracks() {
    assert_tracks(|x| {
        let command = AsyncRelayCommand::noop().with_blocked_reason(closed(x));
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn async_relay_command_builder_blocked_reason_tracks() {
    assert_tracks(|x| {
        let command = AsyncRelayCommand::builder()
            .blocked_reason(closed(x))
            .build();
        (
            command.can_execute_changed(),
            Box::new(move || command.can_execute()),
        )
    });
}

#[test]
fn the_check_inside_execute_runs_in_the_frame() {
    // R10.2: an `execute` that no `can_execute` preceded arms the set
    let _serial = serial();
    let (_vm, x) = gate("gate", true);
    let runs = Arc::new(AtomicUsize::new(0));
    let command = RelayCommand::new(with!(runs => move || {
        runs.fetch_add(1, Ordering::SeqCst);
    }))
    .with_can_execute(with!(x => move || x.get()));
    let raises = Raises::on(command.can_execute_changed());
    command.execute();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    x.set(false).unwrap();
    assert_eq!(raises.take(), 1);
}

// ── The reason function (R10.2, R10.7) ───────────────────────────────────────

#[test]
fn a_node_that_only_the_reason_read_raises_the_command_once() {
    // R10.2 (inference: the reason's reads join the dependency set)
    let _serial = serial();
    let (_vm, p) = gate("p", true);
    let (_other, r) = gate("r", true);
    let command = RelayCommand::builder()
        .can_execute(with!(p => move || p.get()))
        .blocked_reason(closed(r.clone()))
        .build();
    let raises = Raises::on(command.can_execute_changed());
    assert!(command.can_execute());
    r.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    assert!(!command.can_execute());
    assert_eq!(command.blocked_reason().as_deref(), Some("closed"));
}

#[test]
fn a_computed_over_blocked_reason_follows_the_command() {
    // R10.7 (inference: `blocked_reason()` records the raise node too)
    let _serial = serial();
    let hub = MessageHub::new();
    let outside = Arc::new(Mutex::new(None::<String>));
    let command = RelayCommand::noop()
        .with_blocked_reason(with!(outside => move || outside.lock().unwrap().clone()));
    let watch = Watch::new(&hub, with!(command => move || command.blocked_reason()));
    assert_eq!(watch.c.get(), None);
    *outside.lock().unwrap() = Some("offline".to_string());
    command.raise_can_execute_changed();
    assert_eq!(watch.runs(), 1);
    assert_eq!(watch.c.get().as_deref(), Some("offline"));
}

// ── Failing predicates (R16.4, R16.7, R16.8) ─────────────────────────────────

#[test]
fn a_predicate_that_writes_applies_nothing_and_reads_false() {
    // R16.7: the write fails the predicate frame, not the caller
    let _serial = serial();
    let (_vm, y) = gate("y", false);
    let command = RelayCommand::noop().with_can_execute(with!(y => move || {
        let _ = y.set(true);
        true
    }));
    assert!(!command.can_execute());
    assert!(!y.peek());
    assert!(take_reports().is_empty());
}

#[test]
fn a_cycle_between_a_computed_and_a_command_predicate_is_the_cycle_error() {
    // R10.4, R16.8 (prototype: attack-r1-cycles C1): the predicate reads
    // false, and the computed's evaluation fails with the cycle error
    let _serial = serial();
    let vm = ComponentVm::new("sharer");
    let enabled = vm.reactive().observable("enabled", true).unwrap();
    let slot: Arc<OnceLock<Computed<bool>>> = Arc::default();
    let share = vm
        .reactive()
        .relay_command(
            RelayCommand::builder().can_execute(with!(enabled, slot => move || {
                enabled.get() && slot.get().expect("the computed").get()
            })),
        );
    let shows_share = vm
        .reactive()
        .computed("shows_share", with!(share => move || share.can_execute()))
        .unwrap();
    assert!(slot.set(shows_share.clone()).is_ok());
    activate(&vm);
    assert!(is_cycle_error(&shows_share.try_get()));
    enabled.set(false).unwrap();
    enabled.set(true).unwrap();
    assert!(is_cycle_error(&shows_share.try_get()));
    take_reports();
}

#[test]
fn a_cycle_through_a_parameterized_predicate_surfaces_and_recovers() {
    // R16.8 (prototype: attack-r2-cycles CC3)
    let _serial = serial();
    let hub = MessageHub::new();
    let row = ComponentVm::new("row");
    let locked = row.reactive().observable("locked", false).unwrap();
    let looped = row.reactive().observable("looped", false).unwrap();
    let listing = on_hub("listing", &hub);
    let slot: Arc<OnceLock<Computed<bool>>> = Arc::default();
    let remove = listing.reactive().relay_command_of(
        |_: i32| {},
        Some(Box::new(with!(locked, looped, slot => move |_: &i32| {
            !locked.get() && (!looped.get() || slot.get().expect("the computed").get())
        }))),
    );
    let can_remove = listing
        .reactive()
        .computed(
            "can_remove",
            with!(remove => move || remove.can_execute(&1)),
        )
        .unwrap();
    assert!(slot.set(can_remove.clone()).is_ok());
    activate(&listing);
    assert!(can_remove.get());
    looped.set(true).unwrap();
    assert!(is_cycle_error(&can_remove.try_get()));
    let names = Names::of(&hub);
    looped.set(false).unwrap();
    assert!(can_remove.get());
    assert_eq!(names.take(), ["listing.can_remove"]);
    locked.set(true).unwrap();
    assert!(!can_remove.get());
    take_reports();
}

// ── R10.6: a task is no change scope ─────────────────────────────────────────

#[test]
fn an_action_that_writes_two_states_makes_two_settles() {
    // R10.6, R15.2: a command's action is no library write
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = on_hub("vm", &hub);
    let a = vm.reactive().observable("a", 0).unwrap();
    let b = vm.reactive().observable("b", 0).unwrap();
    vm.reactive()
        .computed("sum", with!(a, b => move || a.get() + b.get()))
        .unwrap();
    activate(&vm);
    let command =
        vm.reactive()
            .relay_command(RelayCommand::builder().action(with!(a, b => move || {
                a.set(1).unwrap();
                b.set(2).unwrap();
            })));
    let names = Names::of(&hub);
    command.execute();
    assert_eq!(names.take(), ["vm.a", "vm.sum", "vm.b", "vm.sum"]);
}

#[test]
fn an_execution_inside_an_effect_runs_untracked() {
    // R5.7: the check and the action of an execution are no reads of the
    // effect that runs it
    let _serial = serial();
    let (vm, go) = gate("vm", false);
    let x = vm.reactive().observable("x", 0).unwrap();
    let command = RelayCommand::new(with!(x => move || {
        x.get();
    }))
    .with_can_execute(with!(x => move || x.get() >= 0));
    let runs = Arc::new(AtomicUsize::new(0));
    vm.reactive()
        .effect(with!(go, command, runs => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            go.get();
            command.execute();
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    x.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1, "x is no read of the effect");
    go.set(true).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

// ── R10.7: the raise node ────────────────────────────────────────────────────

#[test]
fn a_computed_over_can_execute_follows_every_raise_kind() {
    // R10.7 (prototype: fix-r1 L157-L178): a predicate input change, a
    // trigger and `raise_can_execute_changed()` each evaluate it again
    let _serial = serial();
    let hub = MessageHub::new();
    let (_vm, x) = gate("gate", false);
    let outside = Arc::new(AtomicBool::new(true));
    let trigger = MessageHub::new();
    let save = RelayCommand::builder()
        .can_execute(with!(x, outside => move || x.get() && outside.load(Ordering::SeqCst)))
        .trigger(trigger.clone())
        .build();
    let watch = Watch::new(&hub, with!(save => move || save.can_execute()));
    let names = Names::of(&hub);
    x.set(true).unwrap();
    assert!(watch.runs() >= 1);
    assert!(watch.c.get());
    assert_eq!(names.take(), ["w.c"]);

    outside.store(false, Ordering::SeqCst);
    signal(&trigger);
    assert_eq!(watch.runs(), 1);
    assert!(!watch.c.get());
    assert_eq!(names.take(), ["w.c"]);

    outside.store(true, Ordering::SeqCst);
    save.raise_can_execute_changed();
    assert_eq!(watch.runs(), 1);
    assert!(watch.c.get());
    assert_eq!(names.take(), ["w.c"]);
}

#[test]
fn a_computed_follows_the_triggers_and_raises_of_the_other_command_types() {
    // R10.7: the trigger relays of `RelayCommandOf` and `AsyncRelayCommand`,
    // and their `raise_can_execute_changed()`, commit the raise node
    let _serial = serial();
    let hub = MessageHub::new();
    let trigger = MessageHub::new();
    let of = RelayCommandOf::<i32>::builder()
        .trigger(trigger.clone())
        .build();
    let asynchronous = AsyncRelayCommand::builder()
        .trigger(trigger.clone())
        .build();
    let over_of = Watch::new(&hub, with!(of => move || of.can_execute(&1)));
    let over_async = Watch::new(
        &hub,
        with!(asynchronous => move || asynchronous.can_execute()),
    );
    signal(&trigger);
    assert_eq!((over_of.runs(), over_async.runs()), (1, 1));
    of.raise_can_execute_changed();
    asynchronous.raise_can_execute_changed();
    assert_eq!((over_of.runs(), over_async.runs()), (1, 1));
}

#[test]
fn the_reads_of_an_untracked_predicate_count_for_no_frame() {
    // R10.10: a library command's predicate runs untracked, also inside a
    // computed, which follows the command through its raise node only
    let _serial = serial();
    let hub = MessageHub::new();
    let (_vm, x) = gate("gate", true);
    let command = RelayCommand::noop()
        .with_can_execute(with!(x => move || x.get()))
        .untracked_predicate();
    let watch = Watch::new(&hub, with!(command => move || command.can_execute()));
    assert!(watch.c.get());
    assert_eq!(observers(&x.0.node), 0);
    x.set(false).unwrap();
    assert_eq!(watch.runs(), 0);
    command.raise_can_execute_changed();
    assert_eq!(watch.runs(), 1);
    assert!(!watch.c.get());
}

#[test]
fn a_raise_commits_before_delivery_so_a_listener_that_subscribed_first_reads_fresh() {
    // R10.7, R15.2 (prototype: fix-r2 L344-L367), for each raise kind
    let _serial = serial();
    let hub = MessageHub::new();
    let (_vm, x) = gate("gate", false);
    let outside = Arc::new(AtomicBool::new(true));
    let trigger = MessageHub::new();
    let toolbar = on_hub("toolbar", &hub);
    let save = toolbar.reactive().relay_command(
        RelayCommand::builder()
            .can_execute(with!(x, outside => move || x.get() && outside.load(Ordering::SeqCst)))
            .trigger(trigger.clone()),
    );
    let save_visible = toolbar
        .reactive()
        .computed("save_visible", with!(save => move || save.can_execute()))
        .unwrap();
    let seen = Log::<bool>::default();
    let _listener = save
        .can_execute_changed()
        .subscribe(with!(seen, save_visible => move |_| seen.push(save_visible.get())));
    activate(&toolbar);
    x.set(true).unwrap();
    outside.store(false, Ordering::SeqCst);
    signal(&trigger);
    outside.store(true, Ordering::SeqCst);
    save.raise_can_execute_changed();
    assert_eq!(seen.take(), [true, false, true]);
}

#[test]
fn a_predicate_that_delegates_to_another_command_follows_its_raises() {
    // R10.7: a frame that calls `can_execute()` of another command records
    // its raise node
    let _serial = serial();
    let outside = Arc::new(AtomicBool::new(false));
    let inner = RelayCommand::noop().with_can_execute(with!(outside => move || {
        outside.load(Ordering::SeqCst)
    }));
    let outer = RelayCommand::noop().with_can_execute(with!(inner => move || inner.can_execute()));
    let raises = Raises::on(outer.can_execute_changed());
    assert!(!outer.can_execute());
    outside.store(true, Ordering::SeqCst);
    inner.raise_can_execute_changed();
    assert_eq!(raises.take(), 1);
    assert!(outer.can_execute());
}

#[test]
fn a_raise_inside_a_computed_delivers_but_commits_nothing() {
    // R16.7: a library publication inside an evaluation frame commits no
    // native node and reports the write error, so a computed that raises the
    // command it reads does not evaluate itself again
    let _serial = serial();
    let command = RelayCommand::noop();
    let raises = Raises::on(command.can_execute_changed());
    let vm = ComponentVm::new("vm");
    let runs = Arc::new(AtomicUsize::new(0));
    let c = vm
        .reactive()
        .computed(
            "c",
            with!(command, runs => move || {
                let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
                let allowed = command.can_execute();
                if run < 5 {
                    command.raise_can_execute_changed();
                }
                allowed
            }),
        )
        .unwrap();
    activate(&vm);
    assert!(c.get());
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(raises.take(), 1, "the message is delivered");
    let reports = take_reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains("a command's raise"), "{reports:?}");
}

// ── attack-r1-commands K1, K2; attack-r1-reentrancy R7 ───────────────────────

#[test]
fn a_predicate_over_another_view_model_stops_raising_once_it_is_disposed() {
    // R10.3, R5.6 (prototype: attack-r1-commands K1): no raise and no error
    // after that view-model is disposed; the predicate reads its last value
    let _serial = serial();
    let (gate_vm, open) = gate("gate", true);
    let door = ComponentVm::new("door");
    let pass = door
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(open => move || open.get())));
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = pass
        .can_execute_changed()
        .subscribe(with!(pass, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            pass.can_execute();
        }));
    assert!(pass.can_execute());
    open.set(false).unwrap();
    open.set(true).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 2);
    gate_vm.dispose().unwrap();
    open.set(false).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 2);
    assert!(pass.can_execute(), "the last value of the disposed gate");
    assert!(take_reports().is_empty());
}

#[test]
fn an_async_commands_predicate_re_arms_after_its_execution_completes() {
    // R10.2, R10.5 (prototype: attack-r1-commands K2): in flight the command
    // answers false without its predicate; the completion's raise re-arms it
    let _serial = serial();
    let (_vm, open) = gate("gate", true);
    let job = ComponentVm::new("job");
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (started, entered) = mpsc::channel();
    let start = job.reactive().async_relay_command(
        AsyncRelayCommand::builder()
            .task(move |_| {
                let _ = started.send(());
                let _ = released.lock().unwrap().recv();
                Ok(())
            })
            .predicate(with!(open => move || open.get())),
    );
    let raises = Arc::new(AtomicUsize::new(0));
    let _requery = start
        .can_execute_changed()
        .subscribe(with!(start, raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
            start.can_execute();
        }));
    assert!(start.can_execute());
    let done = start.execute_async();
    entered.recv_timeout(BOUND).expect("the task started");
    open.set(false).unwrap();
    release.send(()).unwrap();
    assert_eq!(done.join().unwrap(), Ok(()));
    let after_completion = raises.load(Ordering::SeqCst);
    open.set(true).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), after_completion + 1);
    assert!(start.can_execute());
}

#[test]
fn a_listener_that_writes_what_the_predicate_reads_converges_without_recursion() {
    // R9.3, R10.3 (prototype: attack-r1-reentrancy R7)
    let _serial = serial();
    let vm = ComponentVm::new("counter");
    let n = vm.reactive().observable("n", 0).unwrap();
    let step = vm
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(n => move || n.get() < 3)));
    let depth = Arc::new(AtomicUsize::new(0));
    let deepest = Arc::new(AtomicUsize::new(0));
    let raises = Arc::new(AtomicUsize::new(0));
    let _listener =
        step.can_execute_changed()
            .subscribe(with!(step, n, depth, deepest, raises => move |_| {
                let entered = depth.fetch_add(1, Ordering::SeqCst) + 1;
                deepest.fetch_max(entered, Ordering::SeqCst);
                raises.fetch_add(1, Ordering::SeqCst);
                if step.can_execute() {
                    n.set(n.peek() + 1).unwrap();
                }
                depth.fetch_sub(1, Ordering::SeqCst);
            }));
    step.can_execute();
    n.set(1).unwrap();
    assert_eq!(n.peek(), 3);
    assert_eq!(raises.load(Ordering::SeqCst), 3);
    assert_eq!(
        deepest.load(Ordering::SeqCst),
        1,
        "no listener ran inside another"
    );
}

#[test]
fn a_listener_that_keeps_changing_the_predicates_input_overflows_naming_the_command() {
    // R9.6: the raise entries count toward the bound, by the command's frame.
    // The bound applies in development only (R19.11): a hub's switch follows
    // `debug_assertions`, so without the override this never-converging
    // listener would loop for ever in a release build. The guard resets it.
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = ComponentVm::new("flipper");
    let n = vm.reactive().observable("n", 0).unwrap();
    let flip = vm
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(n => move || n.get() >= 0)));
    let _listener = flip
        .can_execute_changed()
        .subscribe(with!(flip, n => move |_| {
            flip.can_execute();
            let _ = n.set(n.peek() + 1);
        }));
    flip.can_execute();
    let error = n.set(1).expect_err("the drain overflows");
    assert!(
        error.to_string().contains("ComponentVm(flipper):command#"),
        "{error}"
    );
    take_reports();
}

// ── R9.2, R10.9: release and retention ───────────────────────────────────────

#[test]
fn a_disposed_command_keeps_no_edge_and_queues_no_raise() {
    // R10.9 (prototype: fix-r2 L214-L234)
    let _serial = serial();
    let (_vm, open) = gate("gate", true);
    let command = RelayCommand::builder()
        .can_execute(with!(open => move || open.get()))
        .build();
    let raises = Raises::on(command.can_execute_changed());
    assert!(command.can_execute());
    open.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    open.set(true).unwrap();
    assert_eq!(
        raises.take(),
        0,
        "the set was cleared at the raise (spec 04 §4)"
    );
    assert!(command.can_execute());
    open.set(false).unwrap();
    assert_eq!(raises.take(), 1);
    assert!(!command.can_execute());
    assert_eq!(observers(&open.0.node), 1);
    command.dispose();
    raises.take();
    assert_eq!(
        observers(&open.0.node),
        0,
        "a disposed command keeps no edge"
    );
    open.set(true).unwrap();
    assert_eq!(raises.take(), 0);
    assert!(!command.can_execute());
}

#[test]
fn a_dropped_command_raises_nothing_and_its_tracking_is_freed() {
    // R17.2: a node's dependents hold a command frame weakly, and a trigger
    // relay holds no command
    let _serial = serial();
    let (_vm, open) = gate("gate", true);
    let trigger = MessageHub::new();
    let command = RelayCommand::builder()
        .can_execute(with!(open => move || open.get()))
        .trigger(trigger.clone())
        .build();
    let raises = Raises::on(command.can_execute_changed());
    assert!(command.can_execute());
    let tracking = command.tracking().downgrade();
    let clone = command.clone();
    drop(command);
    assert!(tracking.upgrade().is_some(), "a clone shares the tracking");
    drop(clone);
    assert!(tracking.upgrade().is_none());
    open.set(false).unwrap();
    assert_eq!(raises.take(), 0);
    assert_eq!(observers(&open.0.node), 0);
}

#[test]
fn a_helper_commands_raises_are_dropped_once_its_view_models_disposal_started() {
    // R9.2: a write in a teardown (R13.3 step 2) queues no raise of the
    // view-model's helper command, which is disposed only at step 8
    let _serial = serial();
    let (_settings, online) = gate("settings", true);
    let vm = ComponentVm::new("item");
    let save = vm
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(online => move || online.get())));
    let raises = Raises::on(save.can_execute_changed());
    vm.reactive()
        .while_constructed(with!(online => move || {
            let online = online.clone();
            Some(Box::new(move || online.set(false).unwrap()) as crate::reactive::reactions::Cleanup)
        }))
        .detach();
    vm.construct().unwrap();
    assert!(save.can_execute());
    vm.dispose().unwrap();
    assert!(!online.peek(), "the teardown ran");
    assert_eq!(raises.take(), 1, "only the disposal's own message");
}

#[test]
fn the_owners_graph_release_forgets_a_helpers_set_before_its_owned_resources() {
    // R10.9, R13.3 steps 7 and 8, R17.1: the frame is in `command_frames`
    let _serial = serial();
    let (_settings, online) = gate("settings", true);
    let vm = ComponentVm::new("item");
    let save = vm
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(online => move || online.get())));
    assert!(save.can_execute());
    let frames = {
        let state = vm.core.with_reactive(|reactive| reactive.state.clone());
        crate::lock(&state.expect("registrations").registry)
            .command_frames
            .len()
    };
    assert_eq!(frames, 1);
    let released = Arc::new(AtomicUsize::new(usize::MAX));
    vm.own(with!(online, released => move || {
        released.store(observers(&online.0.node), Ordering::SeqCst);
    }));
    vm.dispose().unwrap();
    assert_eq!(released.load(Ordering::SeqCst), 0);
}

#[test]
fn a_disposal_whose_commit_settles_later_still_reaches_the_readers_of_the_raise_node() {
    // R10.9, R15.2 (the Swift review's finding): inside a change scope the
    // disposal's commit settles when the scope ends, and the raise node keeps
    // its edges until then
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::new("vm");
    let save = RelayCommand::noop();
    let watch = Watch::new(&hub, with!(save => move || save.can_execute()));
    let delegate = RelayCommand::noop().with_can_execute(with!(save => move || save.can_execute()));
    let raises = Raises::on(delegate.can_execute_changed());
    assert!(delegate.can_execute());
    vm.reactive().change(|| save.dispose()).unwrap();
    assert!(!watch.c.get());
    assert_eq!(watch.runs(), 1);
    assert_eq!(raises.take(), 1, "the delegating command is raised");
}

// ── R5.7, R16.7: executions inside an evaluation frame ───────────────────────

/// Runs `op` inside a computed; true when the computed failed with the
/// write error (R16.7).
fn refused(op: impl Fn() + Send + Sync + 'static) -> bool {
    let hub = MessageHub::new();
    let watch = Watch::new(&hub, move || {
        op();
        0
    });
    let failed = is_write(&watch.c.try_get());
    take_reports();
    failed
}

fn counting(runs: &Arc<AtomicUsize>) -> impl FnMut() + Send + 'static {
    let runs = Arc::clone(runs);
    move || {
        runs.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn relay_command_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let command = RelayCommand::new(counting(&runs));
    assert!(refused(with!(command => move || command.execute())));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn relay_command_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let command = RelayCommand::noop();
    let raises = Raises::on(command.can_execute_changed());
    assert!(!refused(with!(command => move || command.dispose())));
    assert!(!command.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
}

#[test]
fn relay_command_of_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let mut run = counting(&runs);
    let command = RelayCommandOf::<i32>::new(move |_| run());
    assert!(refused(with!(command => move || command.execute(1))));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn relay_command_of_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let command = RelayCommandOf::<i32>::noop();
    let raises = Raises::on(command.can_execute_changed());
    assert!(!refused(with!(command => move || command.dispose())));
    assert!(!command.can_execute(&1));
    assert_eq!(raises.take(), 1, "the final notification");
}

#[test]
fn async_relay_command_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::new(with!(runs => move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }));
    assert!(refused(with!(command => move || command.execute())));
    assert!(!command.is_executing());
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn async_relay_command_execute_async_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::new(with!(runs => move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }));
    let handles: Arc<Mutex<Vec<JoinHandle<crate::VmxResult<()>>>>> = Arc::default();
    assert!(refused(with!(command, handles => move || {
        handles.lock().unwrap().push(command.execute_async());
    })));
    let handles = std::mem::take(&mut *handles.lock().unwrap());
    assert!(!handles.is_empty());
    for handle in handles {
        assert!(is_write(&handle.join().unwrap()));
    }
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn the_awaitable_entry_points_inside_a_computed_are_refused() {
    // R5.7, R16.7: `as_async()` starts the same execution as `execute_async`
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::new(with!(runs => move |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }));
    let confirmed = command.clone().confirm(|| AsyncValue::ready(true));
    let outcomes = Arc::new(Mutex::new(Vec::new()));
    assert!(refused(with!(command, confirmed, outcomes => move || {
        let start = command.as_async().expect("an entry point");
        outcomes.lock().unwrap().push(start().wait());
        let start = confirmed.as_async().expect("an entry point");
        outcomes.lock().unwrap().push(start().wait());
    })));
    let outcomes = std::mem::take(&mut *outcomes.lock().unwrap());
    assert!(!outcomes.is_empty());
    assert!(outcomes.iter().all(is_write));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn async_relay_command_cancel_inside_a_computed_is_refused() {
    let _serial = serial();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let command = AsyncRelayCommand::new(move |token| {
        let _ = released.lock().unwrap().recv();
        assert!(!token.is_cancelled());
        Ok(())
    });
    let running = command.execute_async();
    assert!(refused(with!(command => move || command.cancel())));
    release.send(()).unwrap();
    assert_eq!(running.join().unwrap(), Ok(()));
}

#[test]
fn async_relay_command_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let command = AsyncRelayCommand::noop();
    let raises = Raises::on(command.can_execute_changed());
    assert!(!refused(with!(command => move || command.dispose())));
    assert!(!command.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
}

#[test]
fn composite_command_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let composite = RelayCommand::new(counting(&runs)).succeed_with(RelayCommand::noop());
    assert!(refused(with!(composite => move || composite.execute())));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn composite_command_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let composite = CompositeCommand::from_commands(vec![RelayCommand::noop()]);
    let raises = Raises::on(composite.can_execute_changed());
    assert!(!refused(with!(composite => move || composite.dispose())));
    assert!(!composite.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
}

#[test]
fn decorator_command_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let decorator = RelayCommand::new(counting(&runs)).wrap_with(Some(|| true), NO_HOOK, NO_HOOK);
    assert!(refused(with!(decorator => move || decorator.execute())));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn decorator_command_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let decorator = RelayCommand::noop().wrap_with(Some(|| true), NO_HOOK, NO_HOOK);
    let raises = Raises::on(decorator.can_execute_changed());
    assert!(!refused(with!(decorator => move || decorator.dispose())));
    assert!(!decorator.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
}

#[test]
fn confirmation_command_execute_inside_a_computed_is_refused() {
    let _serial = serial();
    let asked = Arc::new(AtomicUsize::new(0));
    let confirmed = ConfirmationDecoratorCommand::new(
        RelayCommand::noop(),
        with!(asked => move || {
            asked.fetch_add(1, Ordering::SeqCst);
            AsyncValue::ready(true)
        }),
    );
    assert!(refused(with!(confirmed => move || confirmed.execute())));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[test]
fn confirmation_command_execute_async_inside_a_computed_is_refused() {
    let _serial = serial();
    let asked = Arc::new(AtomicUsize::new(0));
    let confirmed = ConfirmationDecoratorCommand::new(
        RelayCommand::noop(),
        with!(asked => move || {
            asked.fetch_add(1, Ordering::SeqCst);
            AsyncValue::ready(true)
        }),
    );
    let executions = Arc::new(Mutex::new(Vec::new()));
    assert!(refused(with!(confirmed, executions => move || {
        executions.lock().unwrap().push(confirmed.execute_async());
    })));
    let executions = std::mem::take(&mut *executions.lock().unwrap());
    assert!(!executions.is_empty());
    for execution in executions {
        let payload = execution.join().expect_err("the refusal");
        let error = payload.downcast::<VmxError>().expect("a VmxError");
        assert!(is_write::<()>(&Err(*error)));
    }
    assert_eq!(asked.load(Ordering::SeqCst), 0);
}

#[test]
fn confirmation_command_dispose_inside_a_computed_takes_effect() {
    let _serial = serial();
    let confirmed =
        ConfirmationDecoratorCommand::new(RelayCommand::noop(), || AsyncValue::ready(true));
    let raises = Raises::on(confirmed.can_execute_changed());
    assert!(!refused(with!(confirmed => move || confirmed.dispose())));
    assert!(!confirmed.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
}

/// A command whose predicate disposes that command and then allows it; the
/// disposal waits until `armed` is set.
fn disposing_itself(armed: &Arc<AtomicBool>) -> RelayCommand {
    let slot: Arc<OnceLock<RelayCommand>> = Arc::default();
    let command = RelayCommand::noop().with_can_execute(with!(slot, armed => move || {
        if armed.load(Ordering::SeqCst) {
            slot.get().expect("the command").dispose();
        }
        true
    }));
    assert!(slot.set(command.clone()).is_ok());
    command
}

#[test]
fn a_predicate_that_disposes_its_own_command_reads_false_and_disposes_it() {
    // R5.7, R10.9, spec 04 §8.4: the disposal takes effect inside the
    // predicate's own frame, and the command keeps nothing of that run
    let _serial = serial();
    let command = disposing_itself(&Arc::new(AtomicBool::new(true)));
    let raises = Raises::on(command.can_execute_changed());
    assert!(!command.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
    assert!(take_reports().is_empty());
    command.raise_can_execute_changed();
    assert_eq!(raises.take(), 0, "the command is disposed");
    assert!(!command.tracking().has_frame());
}

#[test]
fn an_extra_predicate_that_disposes_its_decorator_disposes_it() {
    // R5.7: `CMDD-013` with tracked predicates
    let _serial = serial();
    type Decorator = DecoratorCommand<RelayCommand>;
    let slot: Arc<OnceLock<Decorator>> = Arc::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let decorator = RelayCommand::new(counting(&runs)).wrap_with(
        Some(with!(slot => move || {
            slot.get().expect("the decorator").dispose();
            true
        })),
        NO_HOOK,
        NO_HOOK,
    );
    assert!(slot.set(decorator.clone()).is_ok());
    let raises = Raises::on(decorator.can_execute_changed());
    decorator.execute();
    assert!(!decorator.can_execute());
    assert_eq!(raises.take(), 1, "the final notification");
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn a_computed_over_a_command_follows_a_disposal_that_its_predicate_makes() {
    // R10.9: inside the frame the commit of the raise node waits until the
    // evaluation returns, and it then reaches the computed
    let _serial = serial();
    let hub = MessageHub::new();
    let armed = Arc::new(AtomicBool::new(false));
    let command = disposing_itself(&armed);
    let watch = Watch::new(&hub, with!(command => move || command.can_execute()));
    assert!(watch.c.get());
    armed.store(true, Ordering::SeqCst);
    assert!(!command.can_execute());
    assert_eq!(watch.runs(), 1);
    assert!(!watch.c.get());
    assert!(take_reports().is_empty());
}

#[test]
fn a_computed_that_disposes_the_command_it_reads_settles() {
    // R10.9: a disposed command raises nothing more, so the commit causes
    // one more evaluation and no loop
    let _serial = serial();
    let hub = MessageHub::new();
    let armed = Arc::new(AtomicBool::new(false));
    let command = RelayCommand::noop();
    let watch = Watch::new(
        &hub,
        with!(command, armed => move || {
            let allowed = command.can_execute();
            if armed.load(Ordering::SeqCst) {
                command.dispose();
            }
            allowed
        }),
    );
    armed.store(true, Ordering::SeqCst);
    command.raise_can_execute_changed();
    assert_eq!(watch.runs(), 2);
    assert!(!watch.c.get());
}

#[test]
fn a_computed_over_an_async_commands_can_execute_follows_its_completion() {
    // R10.7: a call in flight records the raise node too, so the
    // completion's raise reaches the computed
    let _serial = serial();
    let hub = MessageHub::new();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (started, entered) = mpsc::channel();
    let command = AsyncRelayCommand::new(move |_| {
        let _ = started.send(());
        let _ = released.lock().unwrap().recv();
        Ok(())
    });
    let watch = Watch::new(&hub, with!(command => move || command.can_execute()));
    assert!(watch.c.get());
    let running = command.execute_async();
    entered.recv_timeout(BOUND).expect("the task started");
    assert!(!watch.c.get(), "the start's raise reached the computed");
    release.send(()).unwrap();
    assert_eq!(running.join().unwrap(), Ok(()));
    assert!(watch.c.get(), "the completion's raise reached the computed");
}

// ── R10.5: `is_executing` across a disposal ──────────────────────────────────

#[test]
fn a_computed_over_is_executing_follows_a_completion_after_a_disposal() {
    // R10.5, R15.1: a disposal during an execution leaves `is_executing` to
    // the completion's commit, which then drops the table
    let _serial = serial();
    let hub = MessageHub::new();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (started, entered) = mpsc::channel();
    let command = AsyncRelayCommand::new(move |_| {
        let _ = started.send(());
        let _ = released.lock().unwrap().recv();
        Ok(())
    });
    let watch = Watch::new(&hub, with!(command => move || command.is_executing()));
    let running = command.execute_async();
    entered.recv_timeout(BOUND).expect("the task started");
    assert!(watch.c.get());
    command.dispose();
    assert!(!command.natives().is_released(), "kept for the completion");
    release.send(()).unwrap();
    assert_eq!(running.join().unwrap(), Ok(()));
    assert!(
        !watch.c.get(),
        "the completion's commit reached the computed"
    );
    assert!(
        command.natives().is_released(),
        "released after that commit"
    );

    // An idle command releases its table at the disposal.
    let idle = AsyncRelayCommand::noop();
    idle.dispose();
    assert!(idle.natives().is_released());
}
