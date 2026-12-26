//! Reactions (R12, R16.5 to R16.7): registration timing, the kinds, alive
//! reactions, failures, handles and registration scopes. Ports the
//! prototype's `reactions` file, `fix-r2` L52 to L197, and the failure cases
//! of the ticket, through `vm.reactive()`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::support::{is_write, panic_of, serial, Log};
use crate::reactive::reactions::{Cleanup, ReactionHandle, ReactionOptions};
use crate::reactive::{activate, take_reports, untracked, Reactive, State};
use crate::{ComponentVm, CompositeVm, ConstructionStatus, Dispatcher, GroupVm, VmxError};

/// A cleanup that logs `text`.
pub(super) fn cleanup(log: &Log, text: impl Into<String>) -> Option<Cleanup> {
    let log = log.clone();
    let text = text.into();
    Some(Box::new(move || log.push(text)))
}

/// A view-model `name` with state `n` at `initial`.
pub(super) fn host(name: &str, initial: i32) -> (ComponentVm, State<i32>) {
    let vm = ComponentVm::new(name);
    let n = vm.reactive().observable("n", initial).unwrap();
    (vm, n)
}

/// An effect that logs `<label>:<n>` on each run.
pub(super) fn logging<D: Dispatcher>(
    reactive: &Reactive<D>,
    label: &'static str,
    n: &State<i32>,
    log: &Log,
) -> ReactionHandle {
    reactive.effect(with!(n, log => move || {
        log.push(format!("{label}:{}", n.get()));
        None
    }))
}

/// The number of reactions that the view-model of `reactive` holds.
pub(super) fn reaction_count<D: Dispatcher>(reactive: &Reactive<D>) -> usize {
    let core = reactive.core.upgrade().expect("the view-model is alive");
    let state = core.with_reactive(|reactive| reactive.state.clone());
    state.map_or(0, |state| crate::lock(&state.reactions.list).len())
}

// ── Registration timing (R12.1, R12.2) ───────────────────────────────────────

#[test]
fn a_reaction_registered_before_construct_starts_at_construct() {
    // R12.1, R12.2 (prototype: reactions registration timing case 1)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    logging(&vm.reactive(), "effect", &n, &log).detach();
    n.set(1).unwrap();
    assert!(log.take().is_empty(), "nothing runs before the construct");
    vm.construct().unwrap();
    assert_eq!(log.take(), ["effect:1"]);
}

#[test]
fn the_first_run_reads_constructing_and_false_and_a_second_constructed_and_true() {
    // R12.1: `status` and `is_constructed` are native nodes (attack-r2
    // lifecycle LC6)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("poller");
    vm.reactive()
        .effect(with!(vm, log => move || {
            log.push(format!("{:?}:{}", vm.status(), vm.is_constructed()));
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["Constructing:false", "Constructed:true"]);
}

/// A setup, an immediate handler and an effect of `$container` read its status
/// at a construct and at a reconstruct: the first two read it untracked.
macro_rules! starts_read_constructing {
    ($container:expr) => {{
        let log = Log::new();
        let container = $container;
        container.add(ComponentVm::new("child")).unwrap();
        let read = with!(container => move || {
            format!("{:?}:{}", container.status(), container.is_constructed())
        });
        let reactive = container.reactive();
        reactive
            .while_constructed(with!(read, log => move || {
                log.push(format!("setup {}", read()));
                None
            }))
            .detach();
        let options = ReactionOptions {
            immediate: true,
            ..Default::default()
        };
        reactive
            .reaction(
                || 1,
                with!(read, log => move |_, _| log.push(format!("handler {}", read()))),
                options,
            )
            .detach();
        reactive
            .effect(with!(read, log => move || {
                log.push(format!("effect {}", read()));
                None
            }))
            .detach();
        let expected = [
            "setup Constructing:false",
            "handler Constructing:false",
            "effect Constructing:false",
            "effect Constructed:true",
        ];
        container.construct().unwrap();
        assert_eq!(log.take(), expected);
        container.reconstruct().unwrap();
        assert_eq!(log.take(), expected);
        assert_eq!(container.status(), ConstructionStatus::Constructed);
    }};
}

#[test]
fn the_reactions_of_a_container_start_before_its_commit_step() {
    // R12.1, R13.1 step 5: the commit step of the child walk writes
    // Constructed (spec/06 §5.1) after every start
    let _serial = serial();
    starts_read_constructing!(CompositeVm::<ComponentVm>::new("list"));
    starts_read_constructing!(GroupVm::<ComponentVm>::new("group"));
}

#[test]
fn registered_while_constructed_it_starts_at_once_while_destructed_at_the_next_construct() {
    // R12.2 (prototype: reactions registration timing case 2)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.construct().unwrap();
    logging(&vm.reactive(), "now", &n, &log).detach();
    assert_eq!(log.take(), ["now:0"]);
    vm.destruct().unwrap();
    logging(&vm.reactive(), "later", &n, &log).detach();
    assert!(log.take().is_empty());
    vm.construct().unwrap();
    assert_eq!(log.take(), ["now:0", "later:0"]);
    vm.dispose().unwrap();
    let never = logging(&vm.reactive(), "never", &n, &log);
    assert!(never.is_inert(), "a registration after disposal is ignored");
    assert_eq!(reaction_count(&vm.reactive()), 0);
    assert!(log.take().is_empty());
}

#[test]
fn a_registration_after_the_disposal_started_returns_an_inert_handle() {
    // R12.2, R13.3 step 1: the disposal starts at the call, before Disposed;
    // here a teardown registers
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let late: Arc<std::sync::Mutex<Option<ReactionHandle>>> = Arc::default();
    let reactive = vm.reactive();
    vm.reactive()
        .while_constructed(with!(reactive, n, log, late => move || {
            let (reactive, n, log, late) = (reactive.clone(), n.clone(), log.clone(), late.clone());
            Some(Box::new(move || {
                *crate::lock(&late) = Some(logging(&reactive, "late", &n, &log));
            }) as Cleanup)
        }))
        .detach();
    vm.construct().unwrap();
    vm.dispose().unwrap();
    assert!(crate::lock(&late).as_ref().unwrap().is_inert());
    assert!(log.take().is_empty());
}

// ── effect (R12.3) ───────────────────────────────────────────────────────────

#[test]
fn an_effect_reruns_after_its_cleanup_may_write_and_cleans_up_at_its_stop() {
    // R12.3 (prototype: reactions effect case 1)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let mirror = vm.reactive().signal(0);
    vm.reactive()
        .effect(with!(n, mirror, log => move || {
            let value = n.get();
            log.push(format!("run:{value}"));
            mirror.set(value * 10).unwrap();
            cleanup(&log, format!("cleanup:{value}"))
        }))
        .detach();
    vm.construct().unwrap();
    n.set(1).unwrap();
    assert_eq!(mirror.peek(), 10);
    vm.destruct().unwrap();
    n.set(2).unwrap();
    assert_eq!(log.take(), ["run:0", "cleanup:0", "run:1", "cleanup:1"]);
    vm.construct().unwrap();
    assert_eq!(log.take(), ["run:2"]);
    assert_eq!(mirror.peek(), 20);
}

#[test]
fn effects_run_only_while_constructed() {
    // R12.1, R12.3 (prototype: reactions effect case 2)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.reactive()
        .effect(with!(vm, n, log => move || {
            log.push(format!("run:{}@{:?}", n.get(), untracked(|| vm.status())));
            None
        }))
        .detach();
    n.set(1).unwrap();
    vm.construct().unwrap();
    n.set(2).unwrap();
    vm.destruct().unwrap();
    n.set(3).unwrap();
    assert_eq!(log.take(), ["run:1@Constructing", "run:2@Constructed"]);
}

// ── reaction (R12.4, R12.11) ─────────────────────────────────────────────────

/// A reaction over `n` that logs `(new, old)`.
fn deliveries<D: Dispatcher>(
    reactive: &Reactive<D>,
    select: impl Fn() -> i32 + Send + Sync + 'static,
    log: &Log,
    options: ReactionOptions<i32>,
) -> ReactionHandle {
    reactive.reaction(
        select,
        with!(log => move |new: &i32, old: &i32| log.push(format!("({new}, {old})"))),
        options,
    )
}

#[test]
fn a_reaction_delivers_each_change_with_the_previous_value() {
    // R12.4, R12.11: over n = 1, writes 2, 2 and 3 at top level
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 1);
    deliveries(
        &vm.reactive(),
        with!(n => move || n.get()),
        &log,
        ReactionOptions::default(),
    )
    .detach();
    vm.construct().unwrap();
    for value in [2, 2, 3] {
        n.set(value).unwrap();
    }
    assert_eq!(log.take(), ["(2, 1)", "(3, 2)"]);
}

#[test]
fn a_restart_takes_a_new_reference() {
    // R12.4 (prototype: reactions reaction case 1)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    deliveries(
        &vm.reactive(),
        with!(n => move || n.get() % 10),
        &log,
        ReactionOptions::default(),
    )
    .detach();
    vm.construct().unwrap();
    for value in [1, 11, 2] {
        n.set(value).unwrap();
    }
    vm.destruct().unwrap();
    n.set(3).unwrap();
    vm.construct().unwrap();
    n.set(4).unwrap();
    assert_eq!(log.take(), ["(1, 0)", "(2, 1)", "(4, 3)"]);
}

#[test]
fn an_immediate_reaction_delivers_at_each_start_with_the_last_delivered_value() {
    // R12.4 (prototype: reactions reaction case 2)
    let _serial = serial();
    let log = Log::new();
    let (vm, m) = host("host", 1);
    deliveries(
        &vm.reactive(),
        with!(m => move || m.get()),
        &log,
        ReactionOptions {
            immediate: true,
            equals: Some(Arc::new(|a: &i32, b: &i32| a == b)),
            ..ReactionOptions::default()
        },
    )
    .detach();
    vm.construct().unwrap();
    m.set(5).unwrap();
    vm.destruct().unwrap();
    m.set(7).unwrap();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["(1, 1)", "(5, 1)", "(7, 5)"]);
}

#[test]
fn a_reaction_compares_with_its_equality() {
    // R12.4, R6.10: an `id`-only equality delivers nothing for the same id
    #[derive(Clone, PartialEq)]
    struct Item {
        id: u32,
        label: &'static str,
    }
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let item = vm
        .reactive()
        .observable("item", Item { id: 1, label: "a" })
        .unwrap();
    vm.reactive()
        .reaction(
            with!(item => move || item.get()),
            with!(log => move |new: &Item, old: &Item| {
                log.push(format!("{}{}<-{}{}", new.id, new.label, old.id, old.label));
            }),
            ReactionOptions {
                equals: Some(Arc::new(|a: &Item, b: &Item| a.id == b.id)),
                ..ReactionOptions::default()
            },
        )
        .detach();
    vm.construct().unwrap();
    item.set(Item { id: 1, label: "b" }).unwrap();
    assert!(log.take().is_empty(), "the same id is no change");
    item.set(Item { id: 2, label: "c" }).unwrap();
    assert_eq!(log.take(), ["2c<-1a"]);
}

#[test]
fn an_immediate_select_that_panics_reports_once_and_the_first_successful_run_delivers() {
    // R12.4, R16.5: the start's delivery waits for a select that succeeds
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let ready = vm.reactive().observable("ready", false).unwrap();
    let m = vm.reactive().observable("m", 5).unwrap();
    deliveries(
        &vm.reactive(),
        with!(ready, m => move || {
            assert!(ready.get(), "not ready");
            m.get()
        }),
        &log,
        ReactionOptions {
            immediate: true,
            ..ReactionOptions::default()
        },
    )
    .detach();
    vm.construct().unwrap();
    assert_eq!(take_reports(), ["not ready"]);
    ready.set(true).unwrap();
    m.set(6).unwrap();
    assert_eq!(log.take(), ["(5, 5)", "(6, 5)"]);
    assert!(take_reports().is_empty());
}

#[test]
fn a_select_whose_frame_a_write_failed_reports_the_write_error_and_delivers_nothing() {
    // R16.5, R16.7: a select is an evaluation frame
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let other = vm.reactive().observable("other", 0).unwrap();
    deliveries(
        &vm.reactive(),
        with!(n, other => move || {
            let value = n.get();
            if value == 1 {
                let _refused = other.set(9);
            }
            value
        }),
        &log,
        ReactionOptions::default(),
    )
    .detach();
    vm.construct().unwrap();
    n.set(1).unwrap();
    let reports = take_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].contains("inside an evaluation frame"));
    assert_eq!(other.peek(), 0);
    n.set(2).unwrap();
    assert_eq!(log.take(), ["(2, 0)"], "the failed run kept its reads");
}

// ── Alive reactions (R12.5) ──────────────────────────────────────────────────

#[test]
fn an_alive_reaction_runs_from_activation_in_every_status_until_the_disposal_starts() {
    // R12.5 (prototype: reactions alive reactions)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.reactive()
        .reaction(
            with!(n => move || n.get()),
            with!(vm, log => move |value: &i32, _: &i32| {
                log.push(format!("alive:{value}@{:?}", untracked(|| vm.status())));
            }),
            ReactionOptions {
                alive: true,
                immediate: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    n.set(1).unwrap();
    assert!(log.take().is_empty(), "not active before activation");
    activate(&vm);
    assert!(log.take().is_empty(), "no immediate run");
    n.set(2).unwrap();
    vm.construct().unwrap();
    vm.destruct().unwrap();
    n.set(3).unwrap();
    vm.dispose().unwrap();
    n.set(4).unwrap();
    assert_eq!(log.take(), ["alive:2@Destructed", "alive:3@Destructed"]);
}

#[test]
fn an_alive_reaction_registered_on_an_activated_view_model_starts_at_once() {
    // R12.2, R12.5
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    activate(&vm);
    deliveries(
        &vm.reactive(),
        with!(n => move || n.get()),
        &log,
        ReactionOptions {
            alive: true,
            ..ReactionOptions::default()
        },
    )
    .detach();
    n.set(1).unwrap();
    assert_eq!(log.take(), ["(1, 0)"]);
}

#[test]
fn the_alive_reactions_of_a_member_start_at_the_owners_activation() {
    // R4.1 steps 2 and 4, R12.5: the cascade activates the member, and its
    // alive reaction starts once the activation returned; its handler may
    // write
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    let (member, n) = host("member", 0);
    let mirror = member.reactive().observable("mirror", 0).unwrap();
    member
        .reactive()
        .reaction(
            with!(n => move || n.get()),
            with!(mirror, log => move |value: &i32, _: &i32| {
                log.push(format!("{:?}", mirror.set(*value)));
            }),
            ReactionOptions {
                alive: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    owner.reactive().member(&member).unwrap();
    activate(&owner);
    n.set(3).unwrap();
    assert_eq!(log.take(), ["Ok(())"]);
    assert_eq!(mirror.peek(), 3);
}

// ── Failures (R16.5, R12.12, R12.8) ──────────────────────────────────────────

#[test]
fn a_panicking_rerun_is_reported_once_and_runs_again_at_the_next_change() {
    // R16.5: the effect stays active with the reads it made before the panic
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.reactive()
        .effect(with!(n, log => move || {
            let value = n.get();
            log.push(format!("run:{value}"));
            if value == 1 {
                panic!("run failed");
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    n.set(1).unwrap();
    assert_eq!(take_reports(), ["run failed"]);
    n.set(2).unwrap();
    assert_eq!(log.take(), ["run:0", "run:1", "run:2"]);
    assert!(take_reports().is_empty());
}

#[test]
fn a_panicking_handler_runs_once_per_change() {
    // R16.5: the reference is updated before the handler runs, so a run that
    // selects the same value again calls nothing
    let _serial = serial();
    let calls = Arc::new(AtomicUsize::new(0));
    let (vm, n) = host("host", 0);
    let tick = vm.reactive().observable("tick", 0).unwrap();
    vm.reactive()
        .reaction(
            with!(n, tick => move || {
                tick.get();
                n.get()
            }),
            with!(calls => move |_: &i32, _: &i32| {
                calls.fetch_add(1, Ordering::SeqCst);
                panic!("handler failed");
            }),
            ReactionOptions::default(),
        )
        .detach();
    vm.construct().unwrap();
    n.set(1).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(take_reports(), ["handler failed"]);
    tick.set(1).unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "the same value is no change"
    );
    n.set(2).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn a_first_run_that_panics_while_constructed_panics_from_the_registration() {
    // R12.12, R16.6: the reaction stays registered and active, with its reads
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.construct().unwrap();
    let text = panic_of(|| {
        vm.reactive()
            .effect(with!(n, log => move || {
                let value = n.get();
                log.push(format!("run:{value}"));
                if value == 0 {
                    panic!("first run failed");
                }
                None
            }))
            .detach();
    });
    assert_eq!(text, "first run failed");
    assert_eq!(reaction_count(&vm.reactive()), 1);
    n.set(1).unwrap();
    assert_eq!(log.take(), ["run:0", "run:1"]);
    assert!(take_reports().is_empty());
}

#[test]
fn an_effects_first_run_that_panics_fails_the_construct() {
    // R12.1, R16.6 (prototype: reactions construct and destruct failures case 4)
    let _serial = serial();
    let (vm, n) = host("host", 0);
    vm.reactive()
        .effect(with!(n => move || {
            if n.get() == 0 {
                panic!("first run failed");
            }
            None
        }))
        .detach();
    assert_eq!(panic_of(|| drop(vm.construct())), "first run failed");
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    n.set(1).unwrap();
    vm.construct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert!(take_reports().is_empty());
}

#[test]
fn a_panicking_cleanup_stops_neither_a_destruct_nor_a_dispose() {
    // R12.8, R16.12: isolated and swallowed
    fn fail_teardown() {
        panic!("teardown failed");
    }
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    for label in ["a", "b"] {
        vm.reactive()
            .while_constructed(with!(log => move || {
                let log = log.clone();
                Some(Box::new(move || {
                    log.push(format!("teardown:{label}"));
                    fail_teardown();
                }) as Cleanup)
            }))
            .detach();
    }
    vm.construct().unwrap();
    vm.destruct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    vm.construct().unwrap();
    vm.dispose().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(
        log.take(),
        ["teardown:b", "teardown:a", "teardown:b", "teardown:a"]
    );
    assert!(take_reports().is_empty(), "swallowed, not reported");
}

// ── Handles and registration scopes (R12.10, R16.7) ──────────────────────────

#[test]
fn each_handle_removes_its_reaction_for_good() {
    // R12.10 (prototype: fix-r2 L52)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let effect = vm.reactive().effect(with!(n, log => move || {
        log.push(format!("effect:{}", n.get()));
        cleanup(&log, "cleanup")
    }));
    let reaction = deliveries(
        &vm.reactive(),
        with!(n => move || n.get()),
        &log,
        ReactionOptions::default(),
    );
    let setup = vm
        .reactive()
        .while_constructed(with!(log => move || cleanup(&log, "teardown")));
    vm.construct().unwrap();
    n.set(1).unwrap();
    effect.dispose();
    effect.dispose();
    drop(reaction);
    drop(setup);
    n.set(2).unwrap();
    vm.destruct().unwrap();
    vm.construct().unwrap();
    n.set(3).unwrap();
    assert_eq!(
        log.take(),
        ["effect:0", "cleanup", "effect:1", "(1, 0)", "cleanup", "teardown"]
    );
    assert_eq!(reaction_count(&vm.reactive()), 0);
    drop(effect);
}

#[test]
fn dropping_a_handle_removes_the_reaction_and_a_detached_one_keeps_it() {
    // R12.10, ADR-0237 §2.1 rule 4: the handle is a guard
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.construct().unwrap();
    let _ = logging(&vm.reactive(), "dropped", &n, &log);
    logging(&vm.reactive(), "detached", &n, &log).detach();
    n.set(1).unwrap();
    assert_eq!(log.take(), ["dropped:0", "detached:0", "detached:1"]);
    assert_eq!(reaction_count(&vm.reactive()), 1);
}

#[test]
fn a_reaction_that_a_run_registered_ends_with_that_run_and_the_next_start_registers_it_again() {
    // R12.10 (prototype: fix-r2 L83): exactly one inner effect at any time
    let _serial = serial();
    let inner = Log::<i32>::default();
    let (vm, tick) = host("host", 0);
    let reactive = vm.reactive();
    vm.reactive()
        .effect(with!(reactive, tick, inner => move || {
            reactive
                .effect(with!(tick, inner => move || {
                    inner.push(tick.get());
                    None
                }))
                .detach();
            None
        }))
        .detach();
    vm.construct().unwrap();
    tick.set(1).unwrap();
    vm.destruct().unwrap();
    tick.set(2).unwrap();
    vm.construct().unwrap();
    tick.set(3).unwrap();
    assert_eq!(inner.take(), [0, 1, 2, 3]);
    assert_eq!(reaction_count(&vm.reactive()), 2);
}

#[test]
fn an_effect_that_registers_an_effect_on_each_run_keeps_only_the_inner_effect_of_its_latest_run() {
    // R12.10 (prototype: attack-r2 reentrancy RR5)
    let _serial = serial();
    let inner = Log::new();
    let vm = ComponentVm::new("host");
    let mode = vm.reactive().observable("mode", "a").unwrap();
    let tick = vm.reactive().observable("tick", 0).unwrap();
    let reactive = vm.reactive();
    vm.reactive()
        .effect(with!(reactive, mode, tick, inner => move || {
            let mode = mode.get();
            reactive
                .effect(with!(tick, inner => move || {
                    tick.get();
                    inner.push(mode);
                    None
                }))
                .detach();
            None
        }))
        .detach();
    vm.construct().unwrap();
    mode.set("b").unwrap();
    mode.set("c").unwrap();
    inner.take();
    tick.set(1).unwrap();
    assert_eq!(inner.take(), ["c"]);
}

#[test]
fn a_removal_removes_what_its_runs_registered_the_deepest_and_the_last_first() {
    // R12.7, R12.10: the children's cleanups run before the parent's
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let reactive = vm.reactive();
    let outer = vm.reactive().effect(with!(reactive, log => move || {
        for child in ["a", "b"] {
            reactive
                .effect(with!(reactive, log => move || {
                    reactive
                        .effect(with!(log => move || cleanup(&log, format!("{child}.inner"))))
                        .detach();
                    cleanup(&log, child)
                }))
                .detach();
        }
        cleanup(&log, "outer")
    }));
    vm.construct().unwrap();
    assert_eq!(reaction_count(&vm.reactive()), 5);
    outer.dispose();
    assert_eq!(log.take(), ["b.inner", "b", "a.inner", "a", "outer"]);
    assert_eq!(reaction_count(&vm.reactive()), 0);
}

#[test]
fn a_deep_chain_of_run_scoped_reactions_is_removed_with_an_explicit_stack() {
    // R12.10: a removal walks the reactions that runs registered without
    // recursion; 10,000 levels on a small stack
    let _serial = serial();
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let vm = ComponentVm::new("host");
            let reactive = vm.reactive();
            vm.construct().unwrap();
            let root = reactive.effect(|| None);
            let state = vm
                .core
                .with_reactive(|reactive| reactive.state.clone())
                .unwrap();
            let mut parent = crate::lock(&state.reactions.list)[0].clone();
            for _ in 0..10_000 {
                let child = crate::reactive::reactions::chain_for_tests(&state, &parent);
                parent = child;
            }
            drop(parent);
            assert_eq!(reaction_count(&reactive), 10_001);
            root.dispose();
            assert_eq!(reaction_count(&reactive), 0);
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_cleanup_that_a_run_returns_after_removing_its_reaction_runs_at_once() {
    // R12.3, R12.10 (prototype: fix-r2 L110): every cleanup runs once
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let handle: Arc<std::sync::Mutex<Option<ReactionHandle>>> = Arc::default();
    let effect = vm.reactive().effect(with!(n, log, handle => move || {
        let value = n.get();
        if value == 1 {
            if let Some(handle) = crate::lock(&handle).as_ref() {
                handle.dispose();
            }
        }
        cleanup(&log, format!("cleanup:{value}"))
    }));
    *crate::lock(&handle) = Some(effect);
    vm.construct().unwrap();
    n.set(1).unwrap();
    n.set(2).unwrap();
    assert_eq!(log.take(), ["cleanup:0", "cleanup:1"]);
    assert_eq!(reaction_count(&vm.reactive()), 0);
}

#[test]
fn a_setup_that_removes_its_own_reaction_has_its_resource_released_at_once() {
    // R12.6
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let handle: Arc<std::sync::Mutex<Option<ReactionHandle>>> = Arc::default();
    let setup = vm
        .reactive()
        .while_constructed(with!(log, handle => move || {
            log.push("setup");
            if let Some(handle) = crate::lock(&handle).as_ref() {
                handle.dispose();
            }
            cleanup(&log, "release")
        }));
    *crate::lock(&handle) = Some(setup);
    vm.construct().unwrap();
    assert_eq!(log.take(), ["setup", "release"]);
    vm.destruct().unwrap();
    assert!(log.take().is_empty());
}

#[test]
fn a_registration_or_a_handle_call_inside_a_computed_fails_the_computed_and_changes_nothing() {
    // R16.7: the write error from `try_get`; the reaction list is unchanged
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.construct().unwrap();
    let handle = Arc::new(logging(&vm.reactive(), "kept", &n, &log));
    let reactive = vm.reactive();
    let registers = vm
        .reactive()
        .computed(
            "registers",
            with!(reactive => move || {
                reactive.effect(|| None).detach();
                1
            }),
        )
        .unwrap();
    let disposes = vm
        .reactive()
        .computed(
            "disposes",
            with!(handle => move || {
                handle.dispose();
                2
            }),
        )
        .unwrap();
    activate(&vm);
    assert!(is_write(&registers.try_get()));
    assert!(is_write(&disposes.try_get()));
    assert_eq!(reaction_count(&vm.reactive()), 1);
    n.set(1).unwrap();
    assert_eq!(log.take(), ["kept:0", "kept:1"]);
}

#[test]
fn a_reaction_registered_in_the_construct_hook_survives_a_rollback_and_a_destruct_removes_it() {
    // R12.10 (prototype: fix-r2 L140, attack-r2 lifecycle LC7)
    let _serial = serial();
    let runs = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (vm, tick) = host("host", 0);
    let reactive = vm.reactive();
    vm.on_construct(with!(reactive, tick, runs => move || {
        reactive
            .effect(with!(tick, runs => move || {
                tick.get();
                runs.fetch_add(1, Ordering::SeqCst);
                None
            }))
            .detach();
        Ok(())
    }));
    vm.on_destruct(with!(fail => move || {
        if fail.load(Ordering::SeqCst) {
            return Err(VmxError::Other("destruct failed".to_string()));
        }
        Ok(())
    }));
    vm.construct().unwrap();
    assert!(vm.destruct().is_err());
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    runs.store(0, Ordering::SeqCst);
    tick.set(1).unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the rollback restarted one effect"
    );
    fail.store(false, Ordering::SeqCst);
    vm.destruct().unwrap();
    vm.construct().unwrap();
    vm.reconstruct().unwrap();
    runs.store(0, Ordering::SeqCst);
    tick.set(2).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1, "one copy runs");
    assert_eq!(reaction_count(&vm.reactive()), 1);
}

#[test]
fn a_detached_construct_scoped_reaction_lives_until_destructed_and_an_instance_one_until_disposal()
{
    // R12.10: the registration scope decides without a handle call
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    let reactive = vm.reactive();
    vm.on_construct(with!(reactive, n, log => move || {
        if n.peek() == 0 {
            logging(&reactive, "scoped", &n, &log).detach();
        }
        Ok(())
    }));
    logging(&vm.reactive(), "instance", &n, &log).detach();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["instance:0", "scoped:0"]);
    vm.destruct().unwrap();
    n.set(1).unwrap();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["instance:1"]);
    assert_eq!(reaction_count(&vm.reactive()), 1);
    vm.dispose().unwrap();
    assert_eq!(reaction_count(&vm.reactive()), 0);
}

#[test]
fn an_alive_reaction_that_a_run_registered_ends_when_that_runs_effect_stops() {
    // R12.5, R12.10: an alive reaction can be run-scoped, never
    // construct-scoped
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    activate(&vm);
    let reactive = vm.reactive();
    vm.reactive()
        .effect(with!(reactive, n, log => move || {
            deliveries(
                &reactive,
                with!(n => move || n.get()),
                &log,
                ReactionOptions {
                    alive: true,
                    ..ReactionOptions::default()
                },
            )
            .detach();
            None
        }))
        .detach();
    vm.construct().unwrap();
    n.set(1).unwrap();
    vm.destruct().unwrap();
    n.set(2).unwrap();
    assert_eq!(log.take(), ["(1, 0)"]);
}

#[test]
fn a_registration_on_a_gone_view_model_installs_nothing() {
    // R12.10: the handle holds the view-model weakly
    let _serial = serial();
    let reactive = {
        let vm = ComponentVm::new("gone");
        vm.reactive()
    };
    assert!(reactive.effect(|| None).is_inert());
    assert!(reactive
        .reaction(|| 0, |_: &i32, _: &i32| {}, ReactionOptions::default())
        .is_inert());
    assert!(reactive.while_constructed(|| None).is_inert());
}

#[test]
fn a_registration_whose_drain_overflows_reports_it_and_keeps_the_reaction() {
    // R9.6, R12.9: the start succeeded, so the registration returns the
    // handle and the overflow goes to the stream-fed route (R16.10)
    let _serial = serial();
    crate::reactive::set_development_diagnostics(Some(true));
    let (vm, n) = host("host", 0);
    vm.construct().unwrap();
    let handle = vm.reactive().effect(with!(n => move || {
        n.set(n.get() + 1).unwrap();
        None
    }));
    assert!(!handle.is_inert());
    let reports = take_reports();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].contains("(host):effect#"), "{reports:?}");
    assert_eq!(reaction_count(&vm.reactive()), 1);
    handle.dispose();
    assert_eq!(reaction_count(&vm.reactive()), 0);
}

#[test]
fn a_handle_removes_a_run_scoped_reaction_from_the_run_that_registered_it() {
    // R12.10: the removal also leaves the run that registered the reaction,
    // so nothing keeps it; the run's next pass registers a new one
    let _serial = serial();
    let log = Log::new();
    let (vm, tick) = host("host", 0);
    let reactive = vm.reactive();
    let slot: Arc<std::sync::Mutex<Option<ReactionHandle>>> = Arc::default();
    vm.reactive()
        .effect(with!(reactive, tick, log, slot => move || {
            tick.get();
            let handle = reactive.effect(with!(log => move || {
                log.push("inner:start");
                cleanup(&log, "inner:stop")
            }));
            let previous = crate::lock(&slot).replace(handle);
            drop(previous);
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert_eq!(reaction_count(&vm.reactive()), 2);
    let inner = {
        let state = vm
            .core
            .with_reactive(|reactive| reactive.state.clone())
            .unwrap();
        let list = crate::lock(&state.reactions.list);
        Arc::downgrade(&list[1])
    };
    let handle = crate::lock(&slot).take().unwrap();
    handle.dispose();
    assert!(
        inner.upgrade().is_none(),
        "nothing keeps the removed reaction"
    );
    assert_eq!(reaction_count(&vm.reactive()), 1);
    tick.set(1).unwrap();
    assert_eq!(reaction_count(&vm.reactive()), 2);
    assert_eq!(log.take(), ["inner:start", "inner:stop", "inner:start"]);
    drop(handle);
}
