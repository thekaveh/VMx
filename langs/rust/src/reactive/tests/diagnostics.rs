//! Development diagnostics (R19): the prototype's `diagnostics` file, the
//! report cases of its `fix-r1`, `fix-r2`, `attack-r1-memo`, `attack-r2-memo`
//! and `attack-r1-misc` files, and the rules that only Rust has. The report of
//! an equal key (R19.8) is in `keyed_tests`, with the loader that it needs.
//!
//! "A task passes" is `Bench::pass`: it advances the diagnostics scheduler by
//! zero. Each test names the rules it checks.

use std::collections::BTreeSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::support::{is_cycle_error, is_write, observers, serial, Log, Names, ReactiveTestGuard};
use crate::reactive::diagnostics::{
    explain, later, reset_reports, set_diagnostics_scheduler, set_report_sink, waiting_checks,
    DEFAULT_DELAY,
};
use crate::reactive::native::read;
use crate::reactive::reactions::ReactionOptions;
use crate::reactive::{
    activate, lock, set_development_diagnostics, take_reports, untracked, Computed, NodeValue,
    OwnedCommand, State, VmClass,
};
use crate::{
    Command, CommandExt, ComponentVm, CompositeVm, ConstructionStatus, ForwardingComponentVm,
    HierarchicalVm, Message, MessageHub, NullDispatcher, ObservableList, RelayCommand,
    RelayCommandOf, ScheduledAction, Scheduler, VirtualTimeScheduler, NO_HOOK, NO_PREDICATE,
};

/// A scheduler that counts what is scheduled on it (R19.13).
#[derive(Clone)]
struct CountingScheduler {
    inner: VirtualTimeScheduler,
    scheduled: Arc<AtomicUsize>,
}

impl Scheduler for CountingScheduler {
    fn now(&self) -> Duration {
        self.inner.now()
    }

    fn schedule(&self, delay: Duration, action: Box<dyn FnOnce() + Send>) -> ScheduledAction {
        assert_eq!(delay, Duration::ZERO);
        self.scheduled.fetch_add(1, Ordering::SeqCst);
        self.inner.schedule(delay, action)
    }
}

/// The diagnostics turned on, with a capturing sink and a counting scheduler.
struct Bench {
    scheduler: CountingScheduler,
    reports: Log,
    hub: MessageHub,
    _guard: ReactiveTestGuard,
}

impl Bench {
    fn new() -> Self {
        let guard = serial();
        let scheduler = CountingScheduler {
            inner: guard.scheduler.clone(),
            scheduled: Arc::default(),
        };
        set_diagnostics_scheduler(Some(Arc::new(scheduler.clone())));
        set_development_diagnostics(Some(true));
        let reports = Log::new();
        capture(&reports);
        Self {
            scheduler,
            reports,
            hub: MessageHub::new(),
            _guard: guard,
        }
    }

    /// A task passes.
    fn pass(&self) {
        self.scheduler.inner.advance_by(Duration::ZERO);
    }

    fn scheduled(&self) -> usize {
        self.scheduler.scheduled.load(Ordering::SeqCst)
    }

    fn vm(&self, name: &str) -> ComponentVm {
        on_hub(name, &self.hub)
    }

    /// An activated view-model with one computed `value`.
    fn boxed<T: NodeValue>(
        &self,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
    ) -> (ComponentVm, Computed<T>) {
        let vm = self.vm("box");
        let value = vm.reactive().computed("value", evaluate).unwrap();
        activate(&vm);
        (vm, value)
    }
}

fn capture(reports: &Log) {
    set_report_sink(Some(Box::new(
        with!(reports => move |message: &str| reports.push(message)),
    )));
}

fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

fn stale(name: &str) -> String {
    format!("ComponentVm.{name} changed without a tracked dependency")
}

fn entries(vm: &impl VmClass, name: &str) -> Vec<(String, String)> {
    explain(vm, name)
        .into_iter()
        .map(|entry| (entry.owner, entry.name))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(owner, name)| (owner.to_string(), name.to_string()))
        .collect()
}

/// The prototype's `Listing`: `total_text` reads an atomic counter that
/// `add()` changes outside the graph, and `width_text` reads registered state.
struct Listing {
    vm: ComponentVm,
    wide: State<bool>,
    total_text: Computed<String>,
    width_text: Computed<&'static str>,
    untracked_count: Arc<AtomicUsize>,
    /// The evaluations of `total_text`.
    evaluations: Arc<AtomicUsize>,
}

impl Listing {
    fn new(name: &str, hub: &MessageHub) -> Self {
        let vm = on_hub(name, hub);
        let reactive = vm.reactive();
        let wide = reactive.observable("wide", false).unwrap();
        let untracked_count = Arc::new(AtomicUsize::new(0));
        let evaluations = Arc::new(AtomicUsize::new(0));
        let total_text = reactive
            .computed(
                "total_text",
                with!(untracked_count, evaluations => move || {
                    evaluations.fetch_add(1, Ordering::SeqCst);
                    format!("{} items", untracked_count.load(Ordering::SeqCst))
                }),
            )
            .unwrap();
        let width_text = reactive
            .computed(
                "width_text",
                with!(wide => move || if wide.get() { "Narrow" } else { "Widen" }),
            )
            .unwrap();
        Self {
            vm,
            wide,
            total_text,
            width_text,
            untracked_count,
            evaluations,
        }
    }

    fn add(&self) {
        self.untracked_count.fetch_add(1, Ordering::SeqCst);
    }

    fn evaluations(&self) -> usize {
        self.evaluations.load(Ordering::SeqCst)
    }
}

// ── R19.1 Staleness ──────────────────────────────────────────────────────────

#[test]
fn a_computed_that_changed_without_a_tracked_dependency_is_reported_once_on_a_later_task() {
    // R19.1, R19.12 (prototype: diagnostics R19.1)
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    assert_eq!(listing.total_text.get(), "0 items");
    assert_eq!(bench.scheduled(), 1);
    bench.pass();
    assert_eq!(bench.reports.take(), [""; 0], "nothing changed");
    assert_eq!(listing.evaluations(), 2, "the baseline and the check");

    listing.add();
    for _ in 0..3 {
        assert_eq!(listing.total_text.get(), "0 items", "the memoized value");
    }
    assert_eq!(listing.width_text.get(), "Widen");
    assert_eq!(bench.reports.take(), [""; 0], "no check runs inside a read");
    assert_eq!(listing.evaluations(), 2);
    assert_eq!(bench.scheduled(), 2, "one task for every waiting check");
    assert_eq!(waiting_checks(), 2, "one check per node");
    bench.pass();
    assert_eq!(bench.reports.take(), [stale("total_text")]);

    listing.add();
    assert_eq!(listing.total_text.try_get().unwrap(), "0 items");
    bench.pass();
    assert_eq!(bench.reports.take(), [""; 0], "once per class and name");
    assert_eq!(bench.scheduled(), 2, "and no further check");
    assert_eq!(
        listing.total_text.get(),
        "0 items",
        "the check stored nothing"
    );
}

#[test]
fn a_value_that_never_equals_the_next_one_is_not_reported() {
    // R19.1 (prototype: attack-r1-memo M2, attack-r2-memo MM1 and MM2, with
    // an identity equality for `Object.is`): a fresh object, one that holds a
    // fresh closure, one with a back reference, one that a plain computed
    // makes, and a NaN
    struct Menu {
        _label: String,
        _run: Box<dyn Fn() + Send + Sync>,
        _back: OnceLock<std::sync::Weak<Menu>>,
    }
    #[derive(Clone)]
    struct Shared(Arc<Menu>);
    impl PartialEq for Shared {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    let bench = Bench::new();
    let vm = bench.vm("menu");
    let reactive = vm.reactive();
    let label = reactive.observable("label", "Share".to_string()).unwrap();
    let make = with!(label => move || {
        let menu = Arc::new(Menu {
            _label: label.get(),
            _run: Box::new(|| {}),
            _back: OnceLock::new(),
        });
        let _ = menu._back.set(Arc::downgrade(&menu));
        Shared(menu)
    });
    let item = reactive.computed("item", make.clone()).unwrap();
    let ratio = reactive.computed("ratio", || f64::NAN).unwrap();
    let plain = bench.vm("plain").reactive().computed("item", make).unwrap();
    let nested = reactive.computed("nested", move || plain.get()).unwrap();
    activate(&vm);
    let _ = (item.get(), ratio.get(), nested.get());
    assert_eq!(waiting_checks(), 3);
    bench.pass();
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn a_custom_equality_decides_the_check_and_its_panic_is_not_reported_again() {
    // R19.1, R16.11: the node's equality compares
    let bench = Bench::new();
    let plain = Arc::new(AtomicI32::new(1));
    let vm = bench.vm("signs");
    let reactive = vm.reactive();
    let sign = reactive
        .computed_with(
            "sign",
            with!(plain => move || plain.load(Ordering::SeqCst)),
            |a: &i32, b: &i32| a.signum() == b.signum(),
        )
        .unwrap();
    let failing = reactive
        .computed_with(
            "failing",
            with!(plain => move || plain.load(Ordering::SeqCst)),
            |_, _| panic!("equality failed"),
        )
        .unwrap();
    activate(&vm);
    plain.store(2, Ordering::SeqCst);
    let (_, _) = (sign.get(), failing.get());
    bench.pass();
    assert_eq!(bench.reports.take(), [""; 0], "2 has the sign of 1");
    assert_eq!(
        take_reports(),
        [""; 0],
        "the stream-fed route hears nothing"
    );

    plain.store(-2, Ordering::SeqCst);
    let _ = sign.get();
    bench.pass();
    assert_eq!(bench.reports.take(), [stale("sign")]);
}

#[test]
fn only_a_consumer_read_of_an_activated_computed_queues_a_check() {
    // R19.1: a read in a frame, or by an equality that a settle calls, is no
    // consumer read; `peek` is none; a computed that is not activated memoizes
    // nothing (R3.10)
    #[derive(Clone)]
    struct Copy(Computed<String>, &'static str);
    impl PartialEq for Copy {
        fn eq(&self, other: &Self) -> bool {
            self.1 == other.1 && self.0.get() == other.0.get()
        }
    }
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    let _ = listing.total_text.get();
    assert_eq!(bench.scheduled(), 0, "not activated");
    activate(&listing.vm);
    let _ = listing.total_text.peek();
    let (_failing, value) = bench.boxed(|| -> i32 { panic!("the function failed") });
    assert!(value.try_get().is_err());
    assert_eq!(bench.scheduled(), 0, "an error is no memoized value");

    let reader = bench.vm("reader");
    let reactive = reader.reactive();
    let copy = reactive
        .computed("copy", {
            let total = listing.total_text.clone();
            move || Copy(total.clone(), "copy")
        })
        .unwrap();
    activate(&reader);
    let effect = reactive.effect({
        let (total, copy) = (listing.total_text.clone(), copy.clone());
        move || {
            let _ = (total.get(), copy.get());
            None
        }
    });
    reader.construct().unwrap();
    // The settle compares two copies of one text.
    reactive.invalidate(&["copy"]).unwrap();
    assert_eq!(bench.scheduled(), 0, "a baseline, an effect, an equality");
    assert_eq!(waiting_checks(), 0);

    // A delivery runs outside every frame: an observer's read is one.
    let seen = listing.total_text.clone();
    let _observer = listing.vm.property_changed().subscribe(move |_| {
        let _ = seen.get();
    });
    listing.wide.set(true).unwrap();
    assert_eq!(bench.scheduled(), 1);
    effect.dispose();
    bench.pass();
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn a_waiting_check_that_cannot_decide_reports_nothing() {
    // R19.1: a function that panics, a frame that a write failed, a node that
    // is dirty, a switch that is off when the task runs, and a disposed
    // view-model
    struct Subject {
        vm: ComponentVm,
        n: State<i32>,
        value: Computed<String>,
        calls: Arc<AtomicUsize>,
        mode: Arc<AtomicUsize>,
    }
    const PANICS: usize = 1;
    const WRITES: usize = 2;
    let bench = Bench::new();
    // A subject whose plain input changed after a consumer read.
    let subject = || {
        let vm = bench.vm("subject");
        let reactive = vm.reactive();
        let n = reactive.observable("n", 1).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let mode = Arc::new(AtomicUsize::new(0));
        let plain = Arc::new(AtomicI32::new(0));
        let value = reactive
            .computed(
                "value",
                with!(n, calls, mode, plain => move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    match mode.load(Ordering::SeqCst) {
                        PANICS => panic!("the function failed"),
                        WRITES => drop(n.set(9)),
                        _ => {}
                    }
                    format!("{}{}", n.get(), plain.load(Ordering::SeqCst))
                }),
            )
            .unwrap();
        activate(&vm);
        let _ = value.get();
        plain.store(1, Ordering::SeqCst);
        Subject {
            vm,
            n,
            value,
            calls,
            mode,
        }
    };
    let calls_of = |subject: &Subject| subject.calls.load(Ordering::SeqCst);

    for mode in [PANICS, WRITES] {
        let failing = subject();
        failing.mode.store(mode, Ordering::SeqCst);
        bench.pass();
        assert_eq!(calls_of(&failing), 2, "the check ran");
        assert_eq!(failing.n.get(), 1);
        assert_eq!(failing.value.get(), "10", "still memoized");
        failing.vm.dispose().unwrap();
        bench.pass();
    }
    assert_eq!(take_reports(), [""; 0]);

    let disposed = subject();
    let scheduler = bench.scheduler.inner.clone();
    disposed.vm.on_dispose(move || {
        scheduler.advance_by(Duration::ZERO);
        Ok(())
    });
    disposed.vm.dispose().unwrap();
    assert_eq!(calls_of(&disposed), 1, "its disposal started");
    let _ = disposed.value.get();
    assert_eq!(waiting_checks(), 0, "a read after the disposal");

    let Subject {
        vm, value, calls, ..
    } = subject();
    drop(vm);
    bench.pass();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "its view-model is gone");
    assert_eq!(value.get(), "10");

    let dirty = subject();
    dirty
        .vm
        .reactive()
        .change(|| {
            dirty.n.set(2).unwrap();
            bench.pass();
            assert_eq!(calls_of(&dirty), 1, "the node is dirty");
        })
        .unwrap();
    assert_eq!(dirty.value.get(), "21");
    bench.pass();

    let open = subject();
    let reactive = open.vm.reactive();
    reactive.change(|| bench.pass()).unwrap();
    assert_eq!(calls_of(&open), 1, "a change scope is open");

    let quiet = subject();
    set_development_diagnostics(Some(false));
    bench.pass();
    set_development_diagnostics(Some(true));
    assert_eq!(
        calls_of(&quiet),
        1,
        "the switch is read before the function"
    );
    assert_eq!(bench.reports.take(), [""; 0]);

    // The control: the same change is reported when nothing intervenes.
    let _control = subject();
    bench.pass();
    assert_eq!(bench.reports.take(), [stale("value")]);
}

#[test]
fn a_node_that_another_thread_changes_during_its_check_is_not_reported() {
    // R19.1: the memoized value that the check compares is not the current one
    let bench = Bench::new();
    let vm = bench.vm("race");
    let n = vm.reactive().observable("n", 1).unwrap();
    let writes = Arc::new(AtomicBool::new(false));
    let value = vm
        .reactive()
        .computed(
            "value",
            with!(n, writes => move || {
                if writes.swap(false, Ordering::SeqCst) {
                    let n = n.clone();
                    thread::spawn(move || n.set(2).unwrap()).join().unwrap();
                }
                n.get()
            }),
        )
        .unwrap();
    activate(&vm);
    let _ = value.get();
    writes.store(true, Ordering::SeqCst);
    bench.pass();
    assert!(
        !writes.load(Ordering::SeqCst),
        "the check called the function"
    );
    assert_eq!(value.get(), 2);
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn a_check_beside_an_open_write_of_another_thread_decides_nothing() {
    // R19.1: a settle stored the new state, and the computed keeps its old
    // value until its equality returned; also when the write starts while the
    // check runs
    const WRITER: &str = "a writer";
    let bench = Bench::new();
    let vm = bench.vm("race");
    let n = vm.reactive().observable("n", 1).unwrap();
    let writes = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (inside, settling) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let (settling, released) = (Mutex::new(settling), Mutex::new(released));
    let write = Arc::new(with!(n => move || {
        let n = n.clone();
        let writer = thread::Builder::new().name(WRITER.to_string());
        let _detached = writer.spawn(move || n.set(n.peek() + 1).unwrap()).unwrap();
        lock(&settling).recv_timeout(Duration::from_secs(10)).unwrap();
    }));
    let value = vm
        .reactive()
        .computed_with(
            "value",
            with!(n, writes, write, calls => move || {
                calls.fetch_add(1, Ordering::SeqCst);
                if writes.swap(false, Ordering::SeqCst) {
                    write();
                }
                n.get()
            }),
            move |a: &i32, b: &i32| {
                if thread::current().name() == Some(WRITER) {
                    let _ = inside.send(());
                    let _ = lock(&released).recv_timeout(Duration::from_secs(10));
                }
                a == b
            },
        )
        .unwrap();
    activate(&vm);
    for during_the_check in [false, true] {
        let before = value.get();
        if during_the_check {
            writes.store(true, Ordering::SeqCst);
        } else {
            write();
        }
        let evaluations = calls.load(Ordering::SeqCst);
        bench.pass();
        if !during_the_check {
            assert_eq!(calls.load(Ordering::SeqCst), evaluations);
        }
        assert_eq!(value.peek(), before, "the settle is open");
        let names = Names::of(&bench.hub);
        release.send(()).unwrap();
        // The announcement ends the write.
        let deadline = Instant::now() + Duration::from_secs(10);
        while names.take().is_empty() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert_eq!(value.peek(), before + 1);
        assert_eq!(bench.reports.take(), [""; 0], "{during_the_check}");
    }
}

#[test]
fn a_waiting_check_keeps_no_view_model_alive_and_the_list_is_bounded() {
    // R19.12, R17.2: a scheduler that never runs its task keeps no more checks
    // than live view-models
    let bench = Bench::new();
    let mut last = None;
    for index in 0..500 {
        let listing = Listing::new(&format!("row {index}"), &bench.hub);
        activate(&listing.vm);
        let _ = listing.total_text.get();
        let waiting = Listing::new(&format!("idle {index}"), &bench.hub);
        waiting.wide.set(true).unwrap();
        last = Some((
            listing.vm.core.downgrade(),
            waiting.vm.core.downgrade(),
            Arc::downgrade(&listing.total_text.0.node),
        ));
    }
    let (read, written, node) = last.unwrap();
    assert!(read.upgrade().is_none() && written.upgrade().is_none());
    assert!(node.upgrade().is_none());
    assert!(waiting_checks() <= 64, "{}", waiting_checks());

    // The pruning drops no live check.
    let live: Vec<Listing> = (0..200)
        .map(|index| Listing::new(&format!("live {index}"), &bench.hub))
        .collect();
    for listing in &live {
        activate(&listing.vm);
        let _ = (listing.total_text.get(), listing.total_text.get());
    }
    bench.pass();
    assert!(live.iter().all(|listing| listing.evaluations() == 2));
    assert_eq!(waiting_checks(), 0);
    assert_eq!(bench.scheduled(), 1);
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn a_comparison_that_reads_a_computed_queues_no_further_check() {
    // R19.1, R6.10: `PartialEq` runs outside every frame, and one that reads a
    // computed would otherwise queue a check in each check
    #[derive(Clone)]
    struct Card(Computed<&'static str>);
    impl PartialEq for Card {
        fn eq(&self, other: &Self) -> bool {
            self.0.get() == other.0.get()
        }
    }
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    let width = listing.width_text.clone();
    let (_deck, top) = bench.boxed(move || Card(width.clone()));
    let _ = top.get();
    bench.pass();
    assert_eq!(bench.scheduled(), 1);
    assert_eq!(waiting_checks(), 0);
    assert_eq!(bench.reports.take(), [""; 0]);
}

// ── What a check leaves as it is (R19.1, ADR-0234 §2.7 rule 1) ───────────────

type Route = Arc<dyn Fn() -> String + Send + Sync>;

/// A computed that calls the plain function `route`: after `route` changed,
/// the check is the first to read what it reads now.
struct Router {
    vm: ComponentVm,
    route: Arc<Mutex<Route>>,
    target: Computed<String>,
}

impl Router {
    fn new(bench: &Bench) -> Self {
        let route: Arc<Mutex<Route>> = Arc::new(Mutex::new(Arc::new(|| "none".to_string())));
        let (vm, target) = bench.boxed(with!(route => move || {
            let route = lock(&route).clone();
            route()
        }));
        Self { vm, route, target }
    }

    fn set(&self, route: &Route) {
        *lock(&self.route) = Arc::clone(route);
    }

    /// Reads the memoized value, changes the route and lets a task pass:
    /// whether the check found the change.
    fn check(&self, bench: &Bench, route: &Route) -> bool {
        reset_reports();
        assert_eq!(self.target.get(), "none");
        self.set(route);
        bench.pass();
        let found = bench.reports.take();
        assert!(found.is_empty() || found == [stale("value")], "{found:?}");
        !found.is_empty()
    }

    /// A normal evaluation, as a write would cause it, and back.
    fn evaluate(&self, route: &Route) {
        self.set(route);
        self.vm.reactive().invalidate(&["value"]).unwrap();
        self.set(&(Arc::new(|| "none".to_string()) as Route));
        self.vm.reactive().invalidate(&["value"]).unwrap();
    }
}

#[test]
fn a_check_leaves_every_node_command_and_tree_that_it_reads_as_it_is() {
    // R19.1: if a check stored a value, armed a command or attached children,
    // a later settle would announce, raise or order its entries differently
    let bench = Bench::new();
    let gate = bench.vm("gate");
    let open = gate.reactive().signal(true);
    let command = |open: &State<bool>| {
        let builder = RelayCommand::builder();
        gate.reactive()
            .relay_command(builder.can_execute(with!(open => move || open.get())))
    };
    let raised = command(&open);
    assert!(raised.can_execute());
    open.set(false).unwrap();
    open.set(true).unwrap();
    let fresh = RelayCommand::builder()
        .can_execute(with!(open => move || open.get()))
        .build();
    let memo = gate.reactive().memo(with!(open => move |_| open.get()));

    let writes = Arc::new(AtomicBool::new(true));
    let failing = {
        let vm = bench.vm("failing");
        let n = vm.reactive().observable("n", 1).unwrap();
        let value = vm
            .reactive()
            .computed(
                "value",
                with!(n, writes => move || {
                    if writes.load(Ordering::SeqCst) {
                        let _ = n.set(9);
                    }
                    n.get()
                }),
            )
            .unwrap();
        activate(&vm);
        writes.store(false, Ordering::SeqCst);
        (vm, value)
    };
    let failure = lock(&failing.1 .0.node.data).error.clone();
    assert!(failure.is_some());

    let leaf = HierarchicalVm::new("leaf", 1);
    let root = HierarchicalVm::with_children_factory(
        "root",
        0,
        with!(leaf => move |_| vec![leaf.clone()]),
        false,
        bench.hub.clone(),
    );

    type IsUnchanged = Box<dyn Fn() -> bool>;
    let routes: Vec<(&str, Route, IsUnchanged)> = vec![
        (
            // Its frame would take its index now, which orders the raises.
            "a new command",
            Arc::new(with!(fresh => move || fresh.can_execute().to_string())),
            Box::new(with!(fresh => move || !fresh.tracking().has_frame())),
        ),
        (
            "a raised command",
            Arc::new(with!(raised => move || raised.can_execute().to_string())),
            Box::new(with!(raised => move || raised.tracking().dependency_count() == 0)),
        ),
        (
            "a memo",
            Arc::new(with!(memo => move || memo.get().to_string())),
            Box::new(with!(memo => move || !lock(&memo.0.node.data).evaluated)),
        ),
        (
            "a node in error state",
            Arc::new({
                let value = failing.1.clone();
                move || value.get().to_string()
            }),
            Box::new({
                let value = failing.1.clone();
                move || {
                    let data = lock(&value.0.node.data);
                    data.error == failure && data.version == 1
                }
            }),
        ),
        (
            "a lazy tree",
            Arc::new(with!(root => move || root.children().len().to_string())),
            Box::new(with!(root, leaf => move || {
                !root.is_children_materialized() && leaf.parent().is_none()
            })),
        ),
    ];
    let router = Router::new(&bench);
    for (label, route, is_unchanged) in &routes {
        assert!(is_unchanged(), "before: {label}");
        assert!(router.check(&bench, route), "the check read it: {label}");
        assert!(is_unchanged(), "after: {label}");
        // The control: a normal evaluation changes it.
        router.evaluate(route);
        assert!(!is_unchanged() || *label == "a raised command", "{label}");
    }
}

#[test]
fn a_check_evaluates_a_plain_computed_and_a_cycle_as_a_read_does() {
    // R19.1, R3.10, R16.7, R16.8
    let bench = Bench::new();
    let router = Router::new(&bench);
    let idle = Listing::new("idle", &bench.hub);
    idle.add();
    let total = idle.total_text.clone();
    let plain: Route = Arc::new(move || total.get());
    assert!(router.check(&bench, &plain), "a computed not activated");

    // A computed that reads itself, activated and not: the caller catches the
    // error, and each frame of the cycle still fails.
    for activated in [false, true] {
        let vm = bench.vm("loop");
        let slot: Arc<OnceLock<Computed<i32>>> = Arc::default();
        let looping = vm
            .reactive()
            .computed(
                "value",
                with!(slot => move || slot.get().map_or(0, |own| own.try_get().unwrap_or(7))),
            )
            .unwrap();
        if activated {
            activate(&vm);
        }
        assert!(slot.set(looping.clone()).is_ok());
        let found = Log::<bool>::default();
        let route: Route = Arc::new(with!(looping, found => move || {
            let read = looping.try_get();
            found.push(is_cycle_error(&read));
            "read".to_string()
        }));
        assert!(router.check(&bench, &route));
        // An activated node keeps the value of its baseline.
        assert_eq!(found.take(), [!activated; 2], "activated {activated}");
        router.set(&(Arc::new(|| "none".to_string()) as Route));
    }

    // A write in a plain call belongs to the caller's frame, which fails; a
    // write in the own frame of an activated computed fails that one only.
    for activated in [false, true] {
        let writer = bench.vm("writer");
        let n = writer.reactive().observable("n", 1).unwrap();
        let writes = writer
            .reactive()
            .computed("value", with!(n => move || n.set(2).is_ok()))
            .unwrap();
        if activated {
            activate(&writer);
        }
        let route: Route = Arc::new(move || format!("{:?}", writes.try_get().ok()));
        assert_eq!(router.check(&bench, &route), activated);
        assert_eq!(n.get(), 1);
        router.set(&(Arc::new(|| "none".to_string()) as Route));
    }
}

#[test]
fn a_comparison_that_writes_decides_nothing() {
    // R19.1, R16.7: `PartialEq` runs in the probe frame, which its write fails
    #[derive(Clone)]
    struct Marks(State<i32>, i32);
    impl PartialEq for Marks {
        fn eq(&self, other: &Self) -> bool {
            let _ = self.0.set(self.0.peek() + 1);
            self.1 == other.1
        }
    }
    let bench = Bench::new();
    let n = bench.vm("counter").reactive().signal(0);
    let plain = Arc::new(AtomicI32::new(0));
    let (_box, marks) =
        bench.boxed(with!(n, plain => move || Marks(n.clone(), plain.load(Ordering::SeqCst))));
    let _ = marks.get();
    plain.store(1, Ordering::SeqCst);
    bench.pass();
    assert_eq!(n.get(), 0);
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn a_check_keeps_what_a_real_evaluation_on_another_thread_reads() {
    // R19.1: the check may run beside the threads that use the view-models, so
    // it leaves no mark on a node that it evaluates
    let bench = Bench::new();
    let router = Router::new(&bench);
    let vm = bench.vm("shared");
    let entered = Arc::new(AtomicUsize::new(0));
    let slot: Arc<OnceLock<Computed<i32>>> = Arc::default();
    let shared = vm
        .reactive()
        .computed(
            "value",
            with!(entered, slot => move || {
                // The first call, the check's, reads the node on a thread.
                if entered.fetch_add(1, Ordering::SeqCst) == 0 {
                    let own = slot.get().expect("the computed").clone();
                    let read = thread::spawn(move || own.try_get()).join().unwrap();
                    assert_eq!(read.unwrap(), 1, "no false cycle");
                }
                1
            }),
        )
        .unwrap();
    assert!(slot.set(shared.clone()).is_ok());
    let route: Route = Arc::new(move || shared.get().to_string());
    assert!(router.check(&bench, &route));
    assert_eq!(entered.load(Ordering::SeqCst), 3, "with the thread's call");
}

#[test]
fn a_check_reads_the_children_of_a_lazy_node_as_a_read_does_and_attaches_none() {
    // R19.1, HIER-002: the function finds the parent links, the depth and the
    // validation of a normal read, the factory runs once per evaluation, and
    // another thread sees no children and no parent link meanwhile
    type Tree = HierarchicalVm<&'static str>;
    let bench = Bench::new();
    let node = |name: &'static str, children: Vec<Tree>| {
        let hub = bench.hub.clone();
        Tree::with_children_factory(name, name, move |_| children.clone(), false, hub)
    };
    let leaf = node("leaf", vec![]);
    let branch = node("branch", vec![leaf.clone()]);
    let built = Arc::new(AtomicUsize::new(0));
    let root = Tree::with_children_factory(
        "root",
        "root",
        with!(branch, built => move |_| {
            built.fetch_add(1, Ordering::SeqCst);
            vec![branch.clone()]
        }),
        false,
        bench.hub.clone(),
    );
    let twins = node("twins", vec![leaf.clone(), leaf.clone()]);
    let paths: Route = Arc::new(with!(root => move || {
        let leaves = root.children().iter().flat_map(Tree::children).collect::<Vec<_>>();
        assert!(root.children() == root.children());
        let elsewhere = (root.clone(), leaves[0].clone());
        let seen = thread::spawn(move || {
            elsewhere.0.is_children_materialized() || elsewhere.1.parent().is_some()
        });
        assert!(!seen.join().unwrap());
        let describe = |leaf: &Tree| {
            let path: Vec<String> = leaf.path().iter().map(Tree::name).collect();
            format!("{} {} {}", path.join("/"), leaf.depth(), leaf.is_last())
        };
        leaves.iter().map(describe).collect()
    }));
    let refused: Route =
        Arc::new(with!(twins => move || twins.try_children().is_err().to_string()));
    // Two nodes that live for the call only, the second perhaps at the address
    // of the first.
    let temporary: Route = Arc::new(|| {
        let leaf = Tree::new("leaf", "leaf");
        let count = |children: Vec<Tree>| {
            let make = move |_: &Tree| children.clone();
            Tree::with_children_factory("temporary", "", make, false, MessageHub::new())
                .children()
                .len()
        };
        format!("{} {}", count(vec![]), count(vec![leaf]))
    });
    let is_untouched = || {
        [&root, &branch, &twins]
            .iter()
            .all(|node| !node.is_children_materialized())
            && [&branch, &leaf].iter().all(|node| node.parent().is_none())
            && leaf.path().len() == 1
    };
    let router = Router::new(&bench);
    assert!(router.check(&bench, &paths));
    assert_eq!(
        built.load(Ordering::SeqCst),
        2,
        "once for each of the two evaluations of the check"
    );
    assert!(is_untouched());
    router.set(&(Arc::new(|| "none".to_string()) as Route));
    assert!(router.check(&bench, &refused));
    assert!(is_untouched());

    let counted = Log::new();
    let counts: Route = Arc::new(with!(counted => move || {
        counted.push(temporary());
        String::new()
    }));
    router.set(&(Arc::new(|| "none".to_string()) as Route));
    assert!(router.check(&bench, &counts));
    assert_eq!(counted.take(), ["0 1"; 2]);

    // The control: a normal evaluation gives what the check saw.
    let seen = Log::new();
    let route: Route = Arc::new(with!(root, seen => move || {
        let leaf = root.children()[0].children()[0].clone();
        seen.push(format!("{} {}", leaf.depth(), leaf.is_last()));
        String::new()
    }));
    router.set(&(Arc::new(|| "none".to_string()) as Route));
    assert!(router.check(&bench, &route));
    router.evaluate(&route);
    assert_eq!(seen.take(), ["2 true"; 3]);
    assert!(root.is_children_materialized() && leaf.path().len() == 3);
}

#[test]
fn a_check_finds_a_factory_invalid_as_a_read_does() {
    // R19.1, HIER-002: a duplicate, an ancestor, a child with a parent, and a
    // factory that reads its own node
    type Tree = HierarchicalVm<&'static str>;
    type Factory = Box<dyn Fn(&Tree) -> Vec<Tree> + Send + Sync>;
    let bench = Bench::new();
    let node = |name: &'static str, make: Factory| {
        Tree::with_children_factory(name, name, make, false, bench.hub.clone())
    };
    let leaf = Tree::new("leaf", "leaf");
    let twins = node(
        "twins",
        Box::new(with!(leaf => move |_: &Tree| vec![leaf.clone(), leaf.clone()])),
    );
    let ancestor: Arc<OnceLock<Tree>> = Arc::default();
    let branch = node(
        "branch",
        Box::new(with!(ancestor => move |_: &Tree| vec![ancestor.get().unwrap().clone()])),
    );
    let root = node(
        "root",
        Box::new(with!(branch => move |_: &Tree| vec![branch.clone()])),
    );
    assert!(ancestor.set(root.clone()).is_ok());
    let own = node(
        "own",
        Box::new(|node| node.try_children().unwrap_or_default()),
    );
    let own_panics = node("own_panics", Box::new(|node| node.children()));
    let adopted = Tree::new("adopted", "adopted");
    let parent = Tree::new("parent", "parent");
    parent.add_child(adopted.clone()).unwrap();
    let thief = node(
        "thief",
        Box::new(with!(adopted => move |_: &Tree| vec![adopted.clone()])),
    );
    let seen = Log::<Vec<Option<&'static str>>>::default();
    let route: Route = Arc::new(with!(root, seen => move || {
        let branch = root.children()[0].clone();
        let read = [&twins, &branch, &own, &own_panics, &thief].map(|node| {
            let error = node.try_children().err()?.to_string();
            let kinds = ["duplicate", "ancestors", "re-entered", "already-parented"];
            kinds.into_iter().find(|kind| error.contains(kind))
        });
        seen.push(read.to_vec());
        String::new()
    }));
    let router = Router::new(&bench);
    assert!(router.check(&bench, &route));
    assert!(!root.is_children_materialized());
    router.evaluate(&route);
    let expected = [
        "duplicate",
        "ancestors",
        "re-entered",
        "re-entered",
        "already-parented",
    ];
    assert_eq!(seen.take(), vec![expected.map(Some).to_vec(); 3]);
}

#[test]
fn a_check_reads_the_status_that_a_frame_reads_in_a_sealed_construct() {
    // R19.1, R12.1, spec/06 §5.1: while a composite publishes its construct, a
    // frame reads Constructing, and a plain read and an untracked one
    // Constructed, also through a computed that is not activated (R3.10)
    let bench = Bench::new();
    let rows: CompositeVm<ComponentVm> =
        CompositeVm::with_services("rows", bench.hub.clone(), NullDispatcher::new());
    let member = bench.vm("member");
    rows.reactive().member(&member).unwrap();
    let status = rows.clone();
    let constructed = rows.clone();
    let idle = bench.vm("idle");
    let through = idle
        .reactive()
        .computed("through", with!(rows => move || rows.status() as i32))
        .unwrap();
    let constructing = ConstructionStatus::Constructing as i32;
    let (reader, phase) = bench.boxed(move || {
        let plain = (
            untracked(|| status.status()),
            through.peek() == constructing,
            untracked(|| through.get()) == constructing,
        );
        let tracked = (
            status.status(),
            constructed.is_constructed(),
            through.get() == constructing,
        );
        format!("{tracked:?} {plain:?}")
    });
    let seen = Log::new();
    let scheduler = bench.scheduler.inner.clone();
    member.on_construct(with!(rows, phase, seen => move || {
        reader.reactive().invalidate(&["value"])?;
        seen.push(format!("{} {:?}", phase.get(), rows.status()));
        scheduler.advance_by(Duration::ZERO);
        Ok(())
    }));
    rows.construct().unwrap();
    assert_eq!(
        seen.take(),
        ["(Constructing, false, true) (Constructed, false, false) Constructed"]
    );
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn an_activation_that_a_check_causes_commits_its_tree_when_the_check_ends() {
    // R19.1, R15.2: the check calls a function that subscribes to a view-model;
    // its activation attaches children for good
    let bench = Bench::new();
    let leaf = HierarchicalVm::new("leaf", 1);
    let root = HierarchicalVm::with_children_factory(
        "root",
        0,
        with!(leaf => move |_| vec![leaf.clone()]),
        false,
        bench.hub.clone(),
    );
    let watcher = bench.vm("watcher");
    let runs = Arc::new(AtomicUsize::new(0));
    watcher
        .reactive()
        .effect(with!(leaf, runs => move || {
            let _ = leaf.parent();
            runs.fetch_add(1, Ordering::SeqCst);
            None
        }))
        .detach();
    watcher.construct().unwrap();
    let counter = bench.vm("counter");
    counter
        .reactive()
        .computed("count", with!(root => move || root.children().len()))
        .unwrap();
    let route: Route = Arc::new(move || {
        drop(counter.property_changed().subscribe(|_| {}));
        "subscribed".to_string()
    });
    assert!(Router::new(&bench).check(&bench, &route));
    assert!(root.is_children_materialized() && leaf.parent().is_some());
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[test]
fn a_lazy_node_commits_and_activates_nothing_for_a_check() {
    // R19.1, R15.1, R4.2 (c): a reader of the `parent` of a child that existed
    // before does not run, and the child of an activated node stays as it is
    let bench = Bench::new();
    let leaf = HierarchicalVm::new("leaf", 1);
    leaf.reactive().computed("one", || 1).unwrap();
    let root = HierarchicalVm::with_children_factory(
        "root",
        0,
        with!(leaf => move |_| vec![leaf.clone()]),
        false,
        bench.hub.clone(),
    );
    activate(&root);
    let watcher = bench.vm("watcher");
    let runs = Arc::new(AtomicUsize::new(0));
    watcher
        .reactive()
        .effect(with!(leaf, runs => move || {
            let _ = leaf.parent();
            runs.fetch_add(1, Ordering::SeqCst);
            None
        }))
        .detach();
    watcher.construct().unwrap();
    let router = Router::new(&bench);
    let count: Route = Arc::new(with!(root => move || root.children().len().to_string()));
    let activated = |vm: &HierarchicalVm<i32>| crate::reactive::is_activated(vm.node_core());
    assert!(router.check(&bench, &count));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(!activated(&leaf));

    assert_eq!(root.children().len(), 1);
    assert_eq!(runs.load(Ordering::SeqCst), 2, "the control: a read does");
    assert!(activated(&leaf));
}

#[test]
fn a_check_drops_what_it_made_after_its_frame() {
    // R19.1, R16.7: a `Drop` that writes registered state is refused inside an
    // evaluation frame
    #[derive(Clone)]
    struct Busy(Arc<Writes>);
    impl PartialEq for Busy {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    struct Writes(State<i32>, Log);
    impl Drop for Writes {
        fn drop(&mut self) {
            let written = self.0.set(self.0.peek() + 1);
            self.1.push(if written.is_ok() {
                "written"
            } else {
                "refused"
            });
        }
    }
    let bench = Bench::new();
    let vm = bench.vm("counter");
    let n = vm.reactive().observable("n", 0).unwrap();
    let log = Log::new();
    let (_box, busy) =
        bench.boxed(with!(n, log => move || Busy(Arc::new(Writes(n.clone(), log.clone())))));
    let root = HierarchicalVm::with_node_data(
        "root",
        0,
        None,
        with!(n, log => move |_| {
            let writes = Some(Writes(n.clone(), log.clone()));
            let none = |_: &HierarchicalVm<i32, Option<Writes>>| Vec::new();
            vec![HierarchicalVm::with_node_data("leaf", 1, writes, none, false, MessageHub::new())]
        }),
        false,
        bench.hub.clone(),
    );
    drop(busy.get());
    bench.pass();
    assert_eq!(log.take(), ["written"; 2], "the two values of the check");
    let router = Router::new(&bench);
    let count: Route = Arc::new(with!(root => move || root.children().len().to_string()));
    assert!(router.check(&bench, &count));
    assert_eq!(log.take(), ["written"; 2], "the two children of the check");
    assert_eq!(n.get(), 4);
}

#[test]
fn a_value_that_reads_a_computed_or_panics_when_it_drops_stops_no_check() {
    // R19.1, R19.12: such a read would queue a check in each check, and the
    // panic would lose the checks after it
    #[derive(Clone)]
    struct Loud(Arc<Reads>);
    impl PartialEq for Loud {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.0, &other.0)
        }
    }
    struct Reads(Computed<&'static str>, Arc<AtomicBool>);
    impl Drop for Reads {
        fn drop(&mut self) {
            let _ = self.0.get();
            assert!(!self.1.load(Ordering::SeqCst), "the drop failed");
        }
    }
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    let panics = Arc::new(AtomicBool::new(false));
    let width = listing.width_text.clone();
    let (_box, loud) =
        bench.boxed(with!(panics => move || Loud(Arc::new(Reads(width.clone(), panics.clone())))));
    drop(loud.get());
    bench.pass();
    assert_eq!(bench.scheduled(), 1);
    assert_eq!(waiting_checks(), 0);

    let after = Listing::new("after", &bench.hub);
    activate(&after.vm);
    after.add();
    let _ = (loud.get(), after.total_text.get());
    panics.store(true, Ordering::SeqCst);
    bench.pass();
    panics.store(false, Ordering::SeqCst);
    assert_eq!(bench.reports.take(), [stale("total_text")]);
}

#[test]
fn a_check_evaluates_a_memo_once_with_its_previous_value_and_an_activation_in_the_graph() {
    // R19.1, R3.11, R4.2 (b): a chain of memos that each read the one below
    // twice costs one call each, and what an activation evaluates is no
    // probe's
    let bench = Bench::new();
    let owner = bench.vm("owner");
    let base = owner.reactive().signal(1_u64);
    let calls = Arc::new(AtomicUsize::new(0));
    let previous = Log::<Option<u64>>::default();
    let mut top = owner
        .reactive()
        .memo(with!(base, calls, previous => move |last: Option<&u64>| {
            calls.fetch_add(1, Ordering::SeqCst);
            previous.push(last.copied());
            base.get()
        }));
    for _ in 0..20 {
        let below = top;
        top = owner.reactive().memo(with!(calls => move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            below.get() + below.get()
        }));
    }
    assert_eq!(top.get(), 1 << 20);
    base.set(2).unwrap();
    calls.store(0, Ordering::SeqCst);

    let watched = Listing::new("watched", &bench.hub);
    let draft = watched.vm.reactive().signal(1);
    let twice = watched
        .vm
        .reactive()
        .memo(with!(draft => move |_| draft.get() * 2));
    let seen = Log::<i32>::default();
    let alive = ReactionOptions {
        alive: true,
        ..ReactionOptions::default()
    };
    watched
        .vm
        .reactive()
        .reaction(
            with!(twice => move || twice.get()),
            with!(seen => move |value: &i32, _: &i32| seen.push(*value)),
            alive,
        )
        .detach();
    let subscriber = watched.vm.clone();
    let route: Route = Arc::new(with!(top => move || {
        drop(subscriber.property_changed().subscribe(|_| {}));
        top.get().to_string()
    }));
    assert!(Router::new(&bench).check(&bench, &route));
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2 * 21,
        "two evaluations of the check"
    );
    assert_eq!(previous.take(), [None, Some(1), Some(1)]);
    // The subscription inside the function activated `watched`, whose
    // reaction then follows the memo.
    draft.set(5).unwrap();
    assert_eq!(seen.take(), [10]);
    assert_eq!(watched.evaluations(), 1);
}

// ── R19.3 Hand-written notification ──────────────────────────────────────────

#[test]
fn a_hand_written_notification_of_a_registered_name_is_reported_once() {
    // R19.3 (prototype: diagnostics R19.3)
    let message = |name: &str| {
        format!(
            "ComponentVm.{name}: hand-written notify_property_changed of a registered name; \
             delete it"
        )
    };
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    let shout = || listing.vm.notify_property_changed("width_text");
    activate(&listing.vm);
    let names = Names::of(&bench.hub);
    listing.wide.set(true).unwrap();
    assert_eq!(names.take(), ["listing.wide", "listing.width_text"]);
    listing.vm.notify_property_changed("other");
    assert_eq!(
        bench.reports.take(),
        [""; 0],
        "the graph's announcements and a plain name"
    );

    shout();
    shout();
    assert_eq!(bench.reports.take(), [message("width_text")]);
    listing.vm.notify_property_changed("wide");
    assert_eq!(bench.reports.take(), [message("wide")]);
    assert_eq!(
        names.take(),
        [
            "listing.other",
            "listing.width_text",
            "listing.width_text",
            "listing.wide"
        ]
    );
    assert_eq!(bench.scheduled(), 0);
}

#[test]
fn an_observers_call_during_the_announcement_of_the_name_is_hand_written() {
    // R19.3, R9.8: the graph's mark covers its own call only
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    let calls = Arc::new(AtomicUsize::new(0));
    let vm = listing.vm.core.downgrade();
    let _observer = listing
        .vm
        .property_changed()
        .subscribe(with!(calls => move |name| {
            if name == "wide" && calls.fetch_add(1, Ordering::SeqCst) == 0 {
                vm.upgrade().unwrap().notify_property_changed("wide");
            }
        }));
    listing.wide.set(true).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(bench.reports.take().len(), 1);
}

#[test]
fn the_announcements_of_a_forwarding_decorator_are_not_reported() {
    // R19.3, R3.8: a decorator announces through the view-model it wraps
    let bench = Bench::new();
    let inner = bench.vm("inner");
    let face = ForwardingComponentVm::new(inner.clone());
    let prefix = face
        .reactive()
        .observable("prefix", ">".to_string())
        .unwrap();
    face.reactive()
        .computed("title", with!(prefix => move || prefix.get() + "title"))
        .unwrap();
    activate(&face);
    let names = Names::of(&bench.hub);
    prefix.set("-".to_string()).unwrap();
    assert_eq!(names.take(), ["inner.prefix", "inner.title"]);
    assert_eq!(bench.reports.take(), [""; 0]);
    face.notify_property_changed("title");
    assert_eq!(bench.reports.take().len(), 1, "the control: a direct call");
}

// ── R19.4 explain ────────────────────────────────────────────────────────────

#[test]
fn explain_lists_the_nodes_of_the_last_evaluation_without_the_invalidation_node() {
    // R19.4 (prototype: diagnostics R19.4)
    let bench = Bench::new();
    set_development_diagnostics(Some(false));
    let listing = Listing::new("listing", &bench.hub);
    let idle = Listing::new("idle", &bench.hub);
    let vm = bench.vm("summary");
    let reactive = vm.reactive();
    let own = reactive.observable("mine", 1).unwrap();
    let draft = reactive.signal(2);
    let half = reactive.memo(with!(draft => move |_| draft.get() / 2));
    let list: ObservableList<i32> = ObservableList::new(0);
    let member = listing.vm.clone();
    let (width, idle_width) = (listing.width_text.clone(), idle.width_text.clone());
    reactive
        .computed(
            "all",
            with!(own, half, list => move || {
                if own.get() == 0 {
                    return "none".to_string();
                }
                format!(
                    "{} {} {} {} {:?}",
                    width.get(),
                    idle_width.get(),
                    half.get(),
                    list.len(),
                    member.status()
                )
            }),
        )
        .unwrap();
    assert!(explain(&vm, "all").is_empty(), "nothing was evaluated");
    activate(&listing.vm);
    activate(&vm);
    // A computed that is not activated is a plain call, so its own reads are
    // listed (R3.10). A list is no view-model, so it has no owner.
    assert_eq!(
        entries(&vm, "all"),
        pairs(&[
            ("summary", "mine"),
            ("listing", "width_text"),
            ("idle", "wide"),
            ("summary", "memo"),
            ("", "items"),
            ("listing", "status"),
        ])
    );

    own.set(0).unwrap();
    assert_eq!(entries(&vm, "all"), pairs(&[("summary", "mine")]));
    assert!(explain(&listing.vm, "total_text").is_empty(), "no node");
    assert!(explain(&listing.vm, "wide").is_empty(), "a state");
    assert!(explain(&listing.vm, "unknown").is_empty());
    assert!(explain(&bench.vm("plain"), "unknown").is_empty());
}

#[test]
fn explain_lists_a_members_computed_and_not_the_signal_behind_it() {
    // R19.4, R5.3, R5.4 (prototype: tracking, "a callback option and a
    // member's computed are transparent")
    let bench = Bench::new();
    let (owner, child) = (bench.vm("owner"), bench.vm("child"));
    owner.reactive().member(&child).unwrap();
    let mode = owner.reactive().observable("mode", "light").unwrap();
    let page = owner.reactive().signal("home".to_string());
    let label = child
        .reactive()
        .computed("label", with!(page => move || page.get().to_uppercase()))
        .unwrap();
    let summary = owner
        .reactive()
        .computed(
            "summary",
            with!(label, mode => move || format!("{}/{}", label.get(), mode.get())),
        )
        .unwrap();
    activate(&owner);
    let names = Names::of(&bench.hub);
    page.set("settings".to_string()).unwrap();
    assert_eq!(names.take(), ["child.label", "owner.summary"]);
    assert_eq!(summary.get(), "SETTINGS/light");
    assert_eq!(
        entries(&owner, "summary"),
        pairs(&[("child", "label"), ("owner", "mode")])
    );
}

// ── R19.6 Reactive errors in predicates ──────────────────────────────────────

/// The prototype's `Writer`: the predicate of its command writes.
fn writer(bench: &Bench) -> (ComponentVm, State<i32>, RelayCommand) {
    let vm = bench.vm("writer");
    let n = vm.reactive().observable("n", 1).unwrap();
    let command = vm
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(n => move || {
            let _ = n.set(5);
            true
        })));
    (vm, n, command)
}

const WRITTEN: &str = "ComponentVm: a command predicate raised ReactiveWrite (A write inside an \
                       evaluation frame (a computed, a memo, a command predicate, a reaction \
                       select or an equality) is not allowed); it reads as false";

#[test]
fn a_helper_predicate_that_writes_reads_false_and_is_reported_once() {
    // R19.6, R16.7 (prototype: fix-r1 R19.6), for each of the helpers
    let bench = Bench::new();
    let (vm, n, command) = writer(&bench);
    assert!(!command.can_execute());
    assert!(!command.can_execute());
    assert_eq!(n.get(), 1);
    assert_eq!(bench.reports.take(), [WRITTEN]);
    assert_eq!(bench.scheduled(), 0);

    let writes = with!(n => move || {
        let _ = n.set(5);
        true
    });
    let of = vm.reactive().relay_command_of(
        |_: i32| {},
        Some(Box::new(with!(writes => move |_: &i32| writes()))),
    );
    // A predicate that unwraps the error panics; its frame failed all the same.
    let unwraps = crate::AsyncRelayCommand::builder()
        .task(|_| Ok(()))
        .predicate(with!(n => move || n.set(5).map(|()| true).unwrap()));
    let asynchronous = vm.reactive().async_relay_command(unwraps);
    for check in [&|| of.can_execute(&1), &|| asynchronous.can_execute()] as [&dyn Fn() -> bool; 2]
    {
        reset_reports();
        assert!(!check());
        assert_eq!(bench.reports.take(), [WRITTEN]);
    }

    // Out of scope: a command that no helper built.
    reset_reports();
    let plain = RelayCommand::builder().can_execute(writes).build();
    assert!(!plain.can_execute());
    assert_eq!(bench.reports.take(), [""; 0]);
}

/// A command of a consumer whose predicate reads a computed.
#[derive(Clone)]
struct Asks(Computed<bool>);

impl Command for Asks {
    fn can_execute(&self) -> bool {
        self.0.get()
    }

    fn execute(&self) {}
}

#[test]
fn a_helper_predicate_that_meets_a_cycle_is_reported_as_a_cycle() {
    // R19.6, R16.8: each kind of error is one report
    let bench = Bench::new();
    let (vm, n, writes) = writer(&bench);
    let slot: Arc<OnceLock<Computed<bool>>> = Arc::default();
    let share = vm.reactive().relay_command(
        RelayCommand::builder()
            .can_execute(with!(slot => move || slot.get().is_none_or(Computed::get))),
    );
    let shown = vm
        .reactive()
        .computed(
            "shown",
            with!(share, n => move || n.get() > 0 && share.can_execute()),
        )
        .unwrap();
    assert!(slot.set(shown.clone()).is_ok());
    activate(&vm);
    assert!(is_cycle_error(&shown.try_get()));
    assert_eq!(bench.reports.take(), [""; 0], "it waits for the frame");
    bench.pass();
    assert_eq!(
        bench.reports.take(),
        [
            "ComponentVm: a command predicate raised ReactiveCycle (ComponentVm(writer).shown was \
             read during its own evaluation); it reads as false"
        ]
    );
    assert!(!writes.can_execute());
    assert_eq!(bench.reports.take(), [WRITTEN]);

    // A predicate that handles the error decides its own result, and another
    // panic, its own or that of a computed, is no reactive error.
    reset_reports();
    let slot: Arc<OnceLock<Computed<bool>>> = Arc::default();
    let (_loop, looping) = bench.boxed(with!(slot => move || slot.get().is_none_or(Computed::get)));
    assert!(slot.set(looping.clone()).is_ok());
    looping.0.invalidate().unwrap();
    assert!(is_cycle_error(&looping.try_get()));
    for decision in [true, false] {
        let looping = looping.clone();
        let handled = RelayCommand::builder().can_execute(move || {
            catch_unwind(AssertUnwindSafe(|| looping.get())).unwrap_or(decision)
        });
        let handled = vm.reactive().relay_command(handled);
        assert_eq!(handled.can_execute(), decision);
    }
    // The panic of a command that the predicate asks is that command's.
    let decorated = Asks(looping.clone()).wrap_with(NO_PREDICATE, NO_HOOK, NO_HOOK);
    let of = RelayCommandOf::<bool>::builder().build();
    let bound = of.with_parameter(with!(looping => move || looping.get()));
    let asked: [Arc<dyn Command>; 2] = [Arc::new(decorated), Arc::new(bound)];
    for (asked, decision) in asked
        .iter()
        .flat_map(|asked| [(asked, true), (asked, false)])
    {
        let asks = RelayCommand::builder().can_execute(with!(asked => move || {
            assert!(!asked.can_execute());
            decision
        }));
        let asks = vm.reactive().relay_command(asks);
        assert_eq!(asks.can_execute(), decision);
    }
    let (_failing, value) = bench.boxed(|| -> bool { panic!("the function failed") });
    for panics in [
        RelayCommand::builder().can_execute(|| panic!("the predicate failed")),
        RelayCommand::builder().can_execute(with!(looping => move || {
            let _ = catch_unwind(AssertUnwindSafe(|| looping.get()));
            panic!("the predicate failed after it handled the cycle")
        })),
        RelayCommand::builder().can_execute(move || value.get()),
    ] {
        assert!(!vm.reactive().relay_command(panics).can_execute());
    }
    assert_eq!(bench.reports.take(), [""; 0]);
    take_reports();
}

// ── R19.7 Writes to a view-model that is not activated ───────────────────────

#[test]
fn a_write_to_a_view_model_that_is_not_activated_is_reported_once_per_class() {
    // R19.7, R4.5 (prototype: attack-r1-misc X6b)
    let bench = Bench::new();
    type Write = Box<dyn Fn(&ComponentVm, &State<&'static str>)>;
    let writes: [(&str, Write); 4] = [
        ("a state", Box::new(|_, unit| unit.set("ms").unwrap())),
        (
            "a signal",
            Box::new(|vm, _| vm.reactive().signal(0).set(1).unwrap()),
        ),
        (
            "invalidate",
            Box::new(|vm, _| vm.reactive().invalidate(&["unit_label"]).unwrap()),
        ),
        (
            "a memo",
            Box::new(|vm, _| vm.reactive().memo(|_| 1).invalidate().unwrap()),
        ),
    ];
    for (index, (label, write)) in writes.iter().enumerate() {
        reset_reports();
        let vm = bench.vm("settings");
        let unit = vm.reactive().observable("unit", "s").unwrap();
        for name in ["unit_label", "short_label"] {
            vm.reactive()
                .computed(name, with!(unit => move || unit.get()))
                .unwrap();
        }
        write(&vm, &unit);
        assert_eq!(bench.scheduled(), index + 1, "{label}");
        unit.set("h").unwrap();
        assert_eq!(bench.reports.take(), [""; 0], "the report waits one task");
        assert_eq!(bench.scheduled(), index + 1, "one check: {label}");
        bench.pass();
        assert_eq!(
            bench.reports.take(),
            [
                "ComponentVm: registered state changed while the view-model was not activated, so \
                 its computeds (unit_label, short_label) were not announced; construct, bind, own \
                 or contain it, or call activate()"
            ],
            "{label}"
        );
        unit.set("d").unwrap();
        bench.pass();
        assert_eq!(bench.reports.take(), [""; 0], "once per class");
        assert_eq!(bench.scheduled(), index + 1);
    }
}

#[test]
fn a_view_model_that_is_activated_or_disposed_in_time_or_has_no_computed_is_not_reported() {
    // R19.7 (prototype: attack-r1-misc X6b, second half)
    let bench = Bench::new();
    let written = |name: &str| {
        let listing = Listing::new(name, &bench.hub);
        listing.wide.set(true).unwrap();
        listing
    };
    let constructed = written("constructed");
    constructed.vm.construct().unwrap();
    let bound = written("bound");
    let _subscription = bound.vm.property_changed().subscribe(|_| {});
    drop(written("dropped"));
    let disposed = written("disposed");
    let scheduler = bench.scheduler.inner.clone();
    disposed.vm.on_dispose(move || {
        scheduler.advance_by(Duration::ZERO);
        Ok(())
    });
    disposed.vm.dispose().unwrap();
    assert_eq!(bench.scheduled(), 1);
    assert_eq!(waiting_checks(), 0, "the task passed in the hook");
    assert_eq!(bench.reports.take(), [""; 0]);

    // An observer of the write activates it before the write returns.
    let watched = Listing::new("watched", &bench.hub);
    let vm = watched.vm.clone();
    let _observer = bench.hub.subscribe(move |_| activate(&vm));
    watched.wide.set(true).unwrap();
    let plain = bench.vm("plain").reactive().observable("n", 1).unwrap();
    plain.set(2).unwrap();
    constructed.wide.set(false).unwrap();
    let unchanged = Listing::new("unchanged", &bench.hub);
    unchanged.wide.set(false).unwrap();
    disposed.wide.set(false).unwrap();
    assert_eq!(
        bench.scheduled(),
        1,
        "no computed, activated, no accepted write, and disposed"
    );
}

#[test]
fn of_the_view_models_written_before_one_task_the_first_made_is_reported() {
    // R19.7, R19.12: the report names the same view-model in every run
    let bench = Bench::new();
    let made: Vec<_> = (0..40)
        .map(|index| {
            let vm = bench.vm("vm");
            let name = format!("computed{index}");
            vm.reactive().computed(&name, || 1).unwrap();
            let n = vm.reactive().signal(0);
            (vm, n)
        })
        .collect();
    for (_, n) in made.iter().rev() {
        n.set(1).unwrap();
    }
    bench.pass();
    let reports = bench.reports.take();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].contains("(computed0)"), "{}", reports[0]);
}

// ── R19.9 Late state ─────────────────────────────────────────────────────────

#[test]
fn state_registered_after_the_activation_is_reported_once_per_class() {
    // R19.9, R3.13 (prototype: fix-r2 R3.13): the registration in the
    // construct hook evaluates `label` again, which is announced once
    let bench = Bench::new();
    let late = |name: &str| {
        let vm = bench.vm(name);
        let plain = Arc::new(AtomicI32::new(0));
        let label = vm
            .reactive()
            .computed(
                "label",
                with!(plain => move || format!("extra={}", plain.load(Ordering::SeqCst))),
            )
            .unwrap();
        let reactive = vm.reactive();
        vm.on_construct(move || {
            plain.store(5, Ordering::SeqCst);
            reactive.observable("extra", 5).map(drop)
        });
        (vm, label)
    };
    let (vm, label) = late("late");
    let names = Names::of(&bench.hub);
    vm.construct().unwrap();
    assert_eq!(names.take(), ["late.label"]);
    assert_eq!(label.get(), "extra=5");
    let (other, _label) = late("other");
    other.construct().unwrap();
    assert_eq!(
        bench.reports.take(),
        [
            "ComponentVm: state extra registered after activation; readers in other view-models \
             that read it before are not refreshed. Register state in the constructor"
        ]
    );

    // A registration once the disposal started registers nothing.
    reset_reports();
    other.dispose().unwrap();
    other.reactive().observable("later", 1).unwrap();
    assert_eq!(bench.reports.take(), [""; 0]);
}

// ── R19.12 The sink and the later task ───────────────────────────────────────

#[test]
fn a_panicking_sink_changes_nothing_and_the_next_report_reaches_a_new_sink() {
    // R19.12
    let bench = Bench::new();
    set_report_sink(Some(Box::new(|_| panic!("sink failed"))));
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    let names = Names::of(&bench.hub);
    listing.vm.notify_property_changed("width_text");
    listing.add();
    let _ = listing.total_text.get();
    bench.pass();
    capture(&bench.reports);
    listing.vm.notify_property_changed("width_text");
    assert_eq!(bench.reports.take(), [""; 0], "it was reported");
    listing.vm.notify_property_changed("wide");
    assert_eq!(bench.reports.take().len(), 1);
    assert_eq!(
        names.take(),
        ["listing.width_text", "listing.width_text", "listing.wide"]
    );
    assert_eq!(take_reports(), [""; 0], "the panic is ignored");

    reset_reports();
    listing.vm.notify_property_changed("width_text");
    let _ = listing.total_text.get();
    bench.pass();
    assert_eq!(bench.reports.take().len(), 2, "both can be made again");

    // The default sink, for the reports that no test captures.
    set_report_sink(None);
    listing.vm.notify_property_changed("wide");
    assert_eq!(bench.reports.take(), [""; 0]);
}

#[test]
fn the_sink_runs_untracked_and_outside_every_evaluation_frame() {
    // R19.12, R16.7: a sink that writes registered state inside the evaluation
    // of `blocked` would fail it, so the later task calls it
    let bench = Bench::new();
    let console = bench.vm("console");
    let lines = console
        .reactive()
        .observable("lines", Vec::<String>::new())
        .unwrap();
    set_report_sink(Some(Box::new(with!(lines => move |message: &str| {
        let mut next = lines.get();
        next.push(message.to_string());
        lines.set(next).unwrap();
    }))));
    let (vm, n, command) = writer(&bench);
    let blocked = vm
        .reactive()
        .computed("blocked", with!(command => move || !command.can_execute()))
        .unwrap();
    activate(&vm);
    assert!(blocked.get(), "the value is the one without a report");
    assert_eq!(lines.get(), [""; 0]);
    bench.pass();
    assert_eq!(lines.get(), [WRITTEN]);

    // The later task reads the switch again.
    reset_reports();
    vm.reactive().invalidate(&["blocked"]).unwrap();
    set_development_diagnostics(Some(false));
    bench.pass();
    set_development_diagnostics(Some(true));
    assert_eq!(lines.get().len(), 1);

    // The reads of a sink are no dependency of the effect that runs now, so
    // its write starts no second run.
    reset_reports();
    let runs = Arc::new(AtomicUsize::new(0));
    let notifier = vm.clone();
    console.construct().unwrap();
    let _effect = console.reactive().effect(with!(runs => move || {
        runs.fetch_add(1, Ordering::SeqCst);
        notifier.notify_property_changed("n");
        None
    }));
    assert_eq!(lines.get().len(), 2);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(n.get(), 1);
}

#[test]
fn a_check_that_a_sink_queues_runs_in_a_task_of_its_own() {
    // R19.7, R19.12: the sink writes to a view-model that is not activated
    // while the task runs, so the next task is scheduled then
    let bench = Bench::new();
    let console = CompositeVm::<ComponentVm>::with_services(
        "console",
        bench.hub.clone(),
        NullDispatcher::new(),
    );
    console.reactive().computed("lines", || 0).unwrap();
    let count = console.reactive().signal(0);
    let reports = bench.reports.clone();
    set_report_sink(Some(Box::new(with!(reports => move |message: &str| {
        reports.push(message);
        count.set(count.peek() + 1).unwrap();
    }))));
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    listing.add();
    let _ = listing.total_text.get();
    bench.pass();
    let made = reports.take();
    assert_eq!(made.len(), 2, "{made:?}");
    assert_eq!(made[0], stale("total_text"));
    assert!(made[1].starts_with("CompositeVm: registered state changed"));
    assert_eq!((bench.scheduled(), waiting_checks()), (2, 0));
}

#[test]
fn a_report_made_during_a_settle_reaches_the_sink_on_the_later_task() {
    // R19.12: `PartialEq` runs in the settle, outside every frame
    #[derive(Clone)]
    struct Asks(RelayCommand);
    impl PartialEq for Asks {
        fn eq(&self, other: &Self) -> bool {
            self.0.can_execute() == other.0.can_execute()
        }
    }
    let bench = Bench::new();
    let (_vm, _n, command) = writer(&bench);
    let (asking, _asks) = bench.boxed(move || Asks(command.clone()));
    asking.reactive().invalidate(&["value"]).unwrap();
    assert_eq!(bench.reports.take(), [""; 0]);
    bench.pass();
    assert_eq!(bench.reports.take(), [WRITTEN]);
}

#[test]
fn a_failing_scheduler_or_task_fails_no_read_and_a_new_scheduler_goes_on() {
    // R19.12
    struct Failing;
    impl Scheduler for Failing {
        fn now(&self) -> Duration {
            Duration::ZERO
        }

        fn schedule(&self, _: Duration, _: Box<dyn FnOnce() + Send>) -> ScheduledAction {
            panic!("no scheduler here")
        }
    }
    let bench = Bench::new();
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    listing.add();
    set_diagnostics_scheduler(Some(Arc::new(Failing)));
    assert_eq!(listing.total_text.get(), "0 items");
    // A scheduler that never runs the task that it holds.
    let stopped = VirtualTimeScheduler::new();
    set_diagnostics_scheduler(Some(Arc::new(stopped.clone())));
    let _ = listing.width_text.get();
    set_diagnostics_scheduler(Some(Arc::new(bench.scheduler.clone())));
    let _ = listing.width_text.get();
    drop(stopped);
    later(|| panic!("task failed"));
    bench.pass();
    assert_eq!(bench.reports.take(), [stale("total_text")]);
}

#[test]
fn a_scheduler_that_loses_a_task_is_asked_again_and_runs_outside_the_frame() {
    // R19.12: a scheduler that reads a computed adds no dependency and queues
    // no check, and one that runs its action at once does not call the sink
    // inside a frame
    #[derive(Clone)]
    struct Eager {
        clock: Computed<u64>,
        /// The next task panics, then one is dropped.
        lost: Arc<AtomicUsize>,
    }
    impl Scheduler for Eager {
        fn now(&self) -> Duration {
            Duration::from_secs(self.clock.get())
        }

        fn schedule(&self, _: Duration, action: Box<dyn FnOnce() + Send>) -> ScheduledAction {
            let _ = self.now();
            match self.lost.fetch_add(1, Ordering::SeqCst) {
                0 => panic!("not now"),
                1 => drop(action),
                _ => action(),
            }
            ScheduledAction::new(|| {})
        }
    }
    let bench = Bench::new();
    let host = bench.vm("host");
    let time = host.reactive().signal(0);
    let eager = Eager {
        clock: host
            .reactive()
            .computed("clock", with!(time => move || time.get()))
            .unwrap(),
        lost: Arc::default(),
    };
    activate(&host);
    let console = host.reactive().signal(Vec::<String>::new());
    set_report_sink(Some(Box::new(with!(console => move |message: &str| {
        let mut lines = console.peek();
        lines.push(message.to_string());
        console.set(lines).unwrap();
    }))));
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    listing.add();
    set_diagnostics_scheduler(Some(Arc::new(eager.clone())));
    for lost in [1, 2] {
        let _ = listing.total_text.get();
        assert_eq!(eager.lost.load(Ordering::SeqCst), lost);
        assert_eq!(console.peek(), [""; 0]);
    }
    let _ = listing.width_text.get();
    assert_eq!(console.peek(), [stale("total_text")], "it ran both checks");

    let (vm, _n, command) = writer(&bench);
    let blocked = vm
        .reactive()
        .computed("blocked", move || !command.can_execute())
        .unwrap();
    activate(&vm);
    assert!(blocked.get(), "the sink wrote nothing inside the frame");
    assert_eq!(entries(&vm, "blocked"), pairs(&[("", "can_execute")]));
    let _ = listing.width_text.get();
    assert_eq!(console.peek(), [stale("total_text"), WRITTEN.to_string()]);
}

#[test]
fn a_settle_that_a_panicking_equality_ends_leaves_the_checks_on() {
    // R19.1, R6.10: the equality panics where the settle decides what changed
    #[derive(Clone)]
    struct Fragile(Arc<AtomicUsize>);
    impl PartialEq for Fragile {
        fn eq(&self, _: &Self) -> bool {
            assert_ne!(self.0.fetch_add(1, Ordering::SeqCst), 1, "the second call");
            true
        }
    }
    let bench = Bench::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let (fragile, _value) = bench.boxed(with!(calls => move || Fragile(calls.clone())));
    let ended = catch_unwind(AssertUnwindSafe(|| {
        fragile.reactive().invalidate(&["value"])
    }));
    assert!(ended.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    let _ = listing.total_text.get();
    assert_eq!(bench.scheduled(), 1);
}

#[test]
fn by_default_the_later_task_runs_on_the_system_scheduler() {
    // R19.12, §4.7
    let bench = Bench::new();
    set_diagnostics_scheduler(None);
    let (sender, receiver) = mpsc::channel();
    set_report_sink(Some(Box::new(move |message| {
        let thread = thread::current().name().map(str::to_string);
        let _ = sender.send((message.to_string(), thread));
    })));
    let listing = Listing::new("listing", &bench.hub);
    activate(&listing.vm);
    listing.add();
    let _ = listing.total_text.get();
    let (message, thread) = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("the timer thread runs the check");
    assert_eq!(message, stale("total_text"));
    assert_eq!(thread.as_deref(), Some("vmx-timer"));
    // The timer thread may still end the check: the next test waits for it.
    let (ended, wait) = mpsc::channel::<()>();
    later(move || drop(ended));
    assert!(wait.recv_timeout(Duration::from_secs(10)).is_err());
}

/// Up to 100 rounds of a write and the construct after it, and of a plain
/// change and its `invalidate`, each with a pause between the two statements,
/// on the default scheduler. Returns how long the rounds took, once every task
/// that they scheduled has run.
fn short_pauses(bench: &Bench) -> Duration {
    set_diagnostics_scheduler(None);
    let pause = Duration::from_micros(20);
    let read = Listing::new("read", &bench.hub);
    activate(&read.vm);
    let started = Instant::now();
    for _ in 0..100 {
        if started.elapsed() > DEFAULT_DELAY / 2 {
            break; // A slow machine: fewer rounds end before the first task.
        }
        let written = Listing::new("written", &bench.hub);
        written.wide.set(true).unwrap();
        thread::sleep(pause);
        written.vm.construct().unwrap();

        let _ = read.total_text.get();
        read.add();
        thread::sleep(pause);
        read.vm.reactive().invalidate(&["total_text"]).unwrap();
    }
    let elapsed = started.elapsed();
    // This task starts after the ones that made the checks.
    let (ended, wait) = mpsc::channel::<()>();
    later(move || drop(ended));
    assert!(wait.recv_timeout(Duration::from_secs(10)).is_err());
    assert_eq!(waiting_checks(), 0, "every check was made");
    elapsed
}

#[test]
fn by_default_a_short_pause_between_two_statements_gives_no_report() {
    // R19.1, R19.7, R19.12: the timer thread runs no check between the two
    // statements. No task starts before the delay has passed, so an attempt
    // decides only when its rounds ended by then: after a longer stall a
    // report is correct.
    const ATTEMPTS: usize = 5;
    for _ in 0..ATTEMPTS {
        let bench = Bench::new();
        if short_pauses(&bench) < DEFAULT_DELAY {
            assert_eq!(bench.reports.take(), [""; 0]);
            return;
        }
    }
    panic!("the machine stalled past {DEFAULT_DELAY:?} in each of {ATTEMPTS} attempts");
}

// ── R19.11 and R19.13 The switch ─────────────────────────────────────────────

/// Every misuse of this file on `hub`, with what a consumer sees, and the
/// evaluations of the stale computed before a task passes.
fn misuses(bench: &Bench, hub: &MessageHub) -> Vec<String> {
    let mut seen = Vec::new();
    let recorder = hub.record(64);
    let listing = Listing::new("listing", hub);
    activate(&listing.vm);
    listing.vm.reactive().observable("late", 1).unwrap();
    listing.add();
    seen.push(listing.total_text.get());
    seen.push(listing.evaluations().to_string());
    listing.vm.notify_property_changed("width_text");
    listing.wide.set(true).unwrap();
    seen.push(listing.width_text.get().to_string());

    let idle = Listing::new("idle", hub);
    idle.wide.set(true).unwrap();
    seen.push(idle.width_text.get().to_string());

    let writer = on_hub("writer", hub);
    let n = writer.reactive().observable("n", 1).unwrap();
    let command = writer
        .reactive()
        .relay_command(RelayCommand::builder().can_execute(with!(n => move || n.set(5).is_ok())));
    seen.push(format!("{} {}", command.can_execute(), n.get()));
    bench.pass();
    seen.push(listing.total_text.get());
    bench.pass();
    let messages = recorder.messages();
    seen.extend(messages.iter().map(|message| match message {
        Message::PropertyChanged(message) => {
            format!("{}.{}", message.sender_name, message.property_name)
        }
        _ => "other".to_string(),
    }));
    seen
}

/// The start of each misuse report, in order.
const MISUSES: [&str; 5] = [
    "ComponentVm: state late",
    "ComponentVm.width_text: hand-written",
    "ComponentVm: a command",
    "ComponentVm.total_text changed",
    "ComponentVm: registered state",
];

fn assert_misuses(reports: &[String]) {
    assert_eq!(reports.len(), MISUSES.len(), "{reports:?}");
    for (report, start) in reports.iter().zip(MISUSES) {
        assert!(report.starts_with(start), "{report}");
    }
}

#[test]
fn the_same_misuses_with_the_diagnostics_off_report_and_schedule_nothing() {
    // R19.13, ADR-0234 §2.7 rule 1 (prototype: diagnostics, "diagnostics
    // change no behavior and are off in production")
    let bench = Bench::new();
    set_development_diagnostics(Some(false));
    let off = misuses(&bench, &MessageHub::new());
    assert_eq!(bench.reports.take(), [""; 0]);
    assert_eq!(bench.scheduled(), 0);
    assert_eq!(waiting_checks(), 0);
    set_development_diagnostics(Some(true));
    let on = misuses(&bench, &MessageHub::new());
    assert_misuses(&bench.reports.take());
    assert_eq!(on, off);
    assert!(on.len() > 8, "{on:?}");
}

#[test]
fn without_the_override_the_switch_follows_the_hub_of_each_view_model() {
    // R19.11 (owner decision of 2026-12-13, option A)
    let bench = Bench::new();
    set_development_diagnostics(None);
    let cases = [
        (MessageHub::with_development_diagnostics(false), false),
        (MessageHub::with_development_diagnostics(true), true),
        (MessageHub::new(), cfg!(debug_assertions)),
    ];
    for (hub, reports) in cases {
        reset_reports();
        let before = bench.scheduled();
        misuses(&bench, &hub);
        if reports {
            assert_misuses(&bench.reports.take());
            assert!(bench.scheduled() > before);
        } else {
            assert_eq!(bench.reports.take(), [""; 0]);
            assert_eq!(bench.scheduled(), before);
        }
    }
}

#[test]
fn two_kinds_of_view_model_with_one_vmx_type_share_a_report() {
    // R19.12: the class label is the VMx type of the owner label, because the
    // library does not see the consumer's struct
    let bench = Bench::new();
    let kind = |name: &str| {
        let plain = Arc::new(AtomicI32::new(0));
        let vm = bench.vm(name);
        let value = vm
            .reactive()
            .computed(
                "value",
                with!(plain => move || plain.load(Ordering::SeqCst)),
            )
            .unwrap();
        activate(&vm);
        plain.store(1, Ordering::SeqCst);
        let _ = value.get();
        vm
    };
    let _kinds = (kind("invoice"), kind("customer"));
    let plain = Arc::new(AtomicI32::new(0));
    let rows: CompositeVm<ComponentVm> =
        CompositeVm::with_services("rows", bench.hub.clone(), NullDispatcher::new());
    let value = rows
        .reactive()
        .computed(
            "value",
            with!(plain => move || plain.load(Ordering::SeqCst)),
        )
        .unwrap();
    activate(&rows);
    plain.store(1, Ordering::SeqCst);
    let _ = value.get();
    bench.pass();
    assert_eq!(
        bench.reports.take(),
        [
            stale("value"),
            "CompositeVm.value changed without a tracked dependency".to_string()
        ]
    );
}

// ── Random programs ──────────────────────────────────────────────────────────

/// A repeatable random generator (SplitMix64).
struct SplitMix(u64);

impl SplitMix {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % bound as u64) as usize
    }
}

/// A view-model with every kind of node, some computeds over plain fields,
/// and a predicate that writes.
#[derive(Clone)]
struct Item {
    vm: ComponentVm,
    a: State<i32>,
    b: State<i32>,
    draft: State<i32>,
    plain: Arc<AtomicI32>,
    broken: Arc<AtomicBool>,
    sum: Computed<i32>,
    stale: Computed<String>,
    pick: Computed<i32>,
    pair: Computed<Pair>,
    risky: Computed<i32>,
    save: RelayCommand,
}

/// Compared by identity, so a fresh one differs.
#[derive(Clone)]
struct Pair(Arc<(i32, i32)>);

impl PartialEq for Pair {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Item {
    fn new(name: &str, hub: &MessageHub) -> Self {
        let vm = on_hub(name, hub);
        let reactive = vm.reactive();
        let plain = Arc::new(AtomicI32::new(0));
        let broken = Arc::new(AtomicBool::new(false));
        let a = reactive.observable("a", 0).unwrap();
        let b = reactive.observable("b", 0).unwrap();
        let draft = reactive.signal(0);
        let low = reactive.memo(with!(b => move |_| b.get() % 3));
        let high = reactive.memo(with!(b => move |_| b.get() / 3));
        let sum = reactive
            .computed("sum", with!(a, b => move || a.get() + b.get()))
            .unwrap();
        let stale = reactive
            .computed(
                "stale",
                with!(sum, plain => move || format!("{}/{}", sum.get(), plain.load(Ordering::SeqCst))),
            )
            .unwrap();
        let pick = reactive
            .computed(
                "pick",
                with!(plain => move || {
                    if plain.load(Ordering::SeqCst) % 2 == 0 { low.get() } else { high.get() }
                }),
            )
            .unwrap();
        let pair = reactive
            .computed(
                "pair",
                with!(a, draft => move || Pair(Arc::new((a.get() % 4, draft.get())))),
            )
            .unwrap();
        // In error state while `broken` is set (R16.7).
        let risky = reactive
            .computed(
                "risky",
                with!(a, broken => move || {
                    if broken.load(Ordering::SeqCst) {
                        let _ = a.set(0);
                    }
                    a.get()
                }),
            )
            .unwrap();
        let save = reactive.relay_command(
            RelayCommand::builder()
                .action(with!(b => move || drop(b.set(b.peek() + 1))))
                .can_execute(with!(a, b, draft => move || {
                    if b.get() == 4 {
                        let _ = a.set(0);
                    }
                    a.get() % 2 == 0 && draft.get() < 3
                })),
        );
        Self {
            vm,
            a,
            b,
            draft,
            plain,
            broken,
            sum,
            stale,
            pick,
            pair,
            risky,
            save,
        }
    }
}

type Branch = HierarchicalVm<i32, OnceLock<(State<i32>, Computed<i32>)>>;

/// A tree node that has a state and a computed.
fn branch(name: &str, children: Vec<Branch>, hub: &MessageHub) -> Branch {
    let node = Branch::with_node_data(
        name,
        0,
        OnceLock::new(),
        move |_| children.clone(),
        false,
        hub.clone(),
    );
    let a = node.reactive().observable("a", 0).unwrap();
    let twice = node
        .reactive()
        .computed("twice", with!(a => move || a.get() * 2))
        .unwrap();
    assert!(node.node_data().set((a, twice)).is_ok());
    node
}

/// A small world and the random operations on it.
struct RandomProgram<'a> {
    bench: &'a Bench,
    hub: MessageHub,
    random: SplitMix,
    log: Log,
    items: Vec<Item>,
    total: ComponentVm,
    totals: Computed<String>,
    focus: Arc<AtomicUsize>,
    focus_text: Computed<String>,
    rows: CompositeVm<ComponentVm>,
    late: Arc<Mutex<Vec<Item>>>,
    tree: Arc<Mutex<(Branch, Branch)>>,
    spare: RelayCommand,
    /// Notifies `title` by hand; `face` follows it.
    legacy: ComponentVm,
    title: Arc<AtomicI32>,
    face: ForwardingComponentVm<()>,
    shift: State<i32>,
    face_title: Computed<i32>,
}

impl<'a> RandomProgram<'a> {
    fn new(bench: &'a Bench, seed: u64) -> Self {
        let hub = MessageHub::new();
        let items: Vec<Item> = (0..3)
            .map(|index| Item::new(&format!("item{index}"), &hub))
            .collect();
        let rows: CompositeVm<ComponentVm> =
            CompositeVm::with_services("rows", hub.clone(), NullDispatcher::new());
        let late: Arc<Mutex<Vec<Item>>> = Arc::default();
        let tree = Arc::new(Mutex::new(plant(&hub)));
        let first = items[0].b.clone();
        let spare = RelayCommand::builder()
            .can_execute(move || first.get() < 4)
            .build();
        let total = on_hub("total", &hub);
        let reactive = total.reactive();
        let totals = reactive
            .computed(
                "totals",
                with!(items, rows => move || {
                    let sum: i32 = items.iter().map(|item| item.sum.get()).sum();
                    let savable = items.iter().filter(|item| item.save.can_execute()).count();
                    format!("{sum} {savable} {}", rows.len())
                }),
            )
            .unwrap();
        // Follows the plain `focus`, so a check may be the first to read what
        // it names.
        let focus = Arc::new(AtomicUsize::new(0));
        let focus_text = reactive
            .computed(
                "focus_text",
                with!(focus, items, late, tree, spare => move || {
                    let focused = focus.load(Ordering::SeqCst);
                    match focused {
                        0..=2 => format!("risky {:?}", items[focused].risky.try_get().ok()),
                        3 => format!("spare {}", spare.can_execute()),
                        4 => {
                            let (root, _) = lock(&tree).clone();
                            let children = root.children();
                            let twice = children[0].node_data().get().unwrap().1.get();
                            format!("tree {} {twice} {}", children.len(), children[0].depth())
                        }
                        5 => {
                            let late = lock(&late).first().cloned();
                            format!("late {:?}", late.map(|item| item.a.set(0).is_ok()))
                        }
                        _ => {
                            let late = lock(&late).last().cloned();
                            format!("late {:?}", late.map(|item| (item.a.get(), item.sum.get())))
                        }
                    }
                }),
            )
            .unwrap();
        let legacy = on_hub("legacy", &hub);
        let title = Arc::new(AtomicI32::new(0));
        let face = ForwardingComponentVm::new(on_hub("inner", &hub));
        let shift = face.reactive().observable("shift", 0).unwrap();
        let face_title = face
            .reactive()
            .computed(
                "title",
                with!(shift, legacy, title => move || {
                    let title = read(&legacy, "title", || title.load(Ordering::SeqCst));
                    shift.get() + title.unwrap()
                }),
            )
            .unwrap();
        Self {
            bench,
            hub,
            random: SplitMix(seed),
            log: Log::new(),
            items,
            total,
            totals,
            focus,
            focus_text,
            rows,
            late,
            tree,
            spare,
            legacy,
            title,
            face,
            shift,
            face_title,
        }
    }

    /// Everything that an observer sees of 150 random operations.
    fn run(mut self) -> Vec<String> {
        let log = self.log.clone();
        // One observer of the hub, which also reads in the middle of a drain.
        let (stale, pick, totals) = (
            self.items[0].stale.clone(),
            self.items[1].pick.clone(),
            self.totals.clone(),
        );
        let _messages = self.hub.subscribe(with!(log => move |message| {
            let text = match message {
                Message::PropertyChanged(message) => {
                    format!("{}.{}", message.sender_name, message.property_name)
                }
                Message::ConstructionStatusChanged(message) => {
                    format!("{} {:?}", message.sender_name, message.status)
                }
                _ => "other".to_string(),
            };
            log.push(format!("hub {text}"));
            log.push(format!("seen {:?} {:?} {:?}", stale.try_get().ok(), pick.try_get().ok(), totals.try_get().ok()));
        }));
        let commands = self
            .items
            .iter()
            .map(|item| &item.save)
            .chain([&self.spare]);
        let _raises: Vec<_> = commands
            .enumerate()
            .map(|(index, command)| {
                command
                    .can_execute_changed()
                    .subscribe(with!(log => move |_| log.push(format!("raise {index}"))))
            })
            .collect();
        let (one, two, sum) = (
            self.items[1].clone(),
            self.items[2].clone(),
            self.items[0].sum.clone(),
        );
        two.vm
            .reactive()
            .effect(with!(log, two => move || {
                log.push(format!("effect {} {}", two.a.get(), sum.get()));
                if two.a.get() > 5 {
                    let _ = two.b.set(0);
                }
                None
            }))
            .detach();
        one.vm
            .reactive()
            .reaction(
                {
                    let pair = one.pair.clone();
                    move || pair.get().0 .0
                },
                with!(log, one => move |value: &i32, previous: &i32| {
                    log.push(format!("reaction {previous} {value}"));
                    let _ = one.draft.set(*value);
                }),
                ReactionOptions::default(),
            )
            .detach();
        for _ in 0..150 {
            self.step();
        }
        for vm in self.items.iter().chain(lock(&self.late).iter()) {
            let _ = vm.vm.dispose();
        }
        let _ = (self.total.dispose(), self.face.dispose());
        self.log.take()
    }

    fn step(&mut self) {
        let item = self.items[self.random.below(3)].clone();
        let value = self.random.below(8) as i32;
        let log = self.log.clone();
        let note = |text: String| log.push(text);
        match self.random.below(36) {
            0..=2 => drop(item.a.set(value)),
            3..=4 => drop(item.b.set(value)),
            5 => item.plain.store(value, Ordering::SeqCst),
            6 => drop(item.draft.set(value)),
            7 => drop(item.vm.reactive().change(|| {
                let _ = item.a.set(value);
                note(format!("inside {} {}", item.sum.get(), item.stale.get()));
                self.bench.pass();
                let _ = item.b.set(item.a.get());
                let _ = item.a.set(0);
            })),
            8 => item
                .vm
                .notify_property_changed(if value % 2 == 0 { "sum" } else { "plain" }),
            9 => drop(item.vm.reactive().invalidate(&["stale", "pick"])),
            10 => note(format!("can {}", item.save.can_execute())),
            11 => item.save.execute(),
            12 => note(format!(
                "{} {} {} {}",
                item.sum.get(),
                item.stale.get(),
                item.pick.get(),
                item.pair.get().0 .1
            )),
            13 => note(format!("totals {}", self.totals.get())),
            14 => drop(if item.vm.is_constructed() {
                item.vm.destruct()
            } else {
                item.vm.construct()
            }),
            15 => drop(self.total.construct()),
            16 => {
                activate(&self.face);
                let _ = self.shift.set(value);
            }
            17 => {
                self.title.store(value, Ordering::SeqCst);
                self.legacy.notify_property_changed("title");
            }
            18 => note(format!("face {}", self.face_title.get())),
            19 => drop(self.rows.add(on_hub("row", &self.hub))),
            20 => item.broken.store(value < 4, Ordering::SeqCst),
            21..=22 => self.focus.store(value as usize, Ordering::SeqCst),
            23..=24 => note(format!("focus {:?}", self.focus_text.try_get().ok())),
            25 => {
                let late = ["late0", "late1"].map(|name| Item::new(name, &self.hub));
                *lock(&self.late) = late.to_vec();
            }
            26 => {
                let late = lock(&self.late).clone();
                let writes = || late.iter().for_each(|item| drop(item.a.set(value)));
                drop(self.total.reactive().change(writes));
            }
            27 => *lock(&self.tree) = plant(&self.hub),
            28 => {
                let (_, leaf) = lock(&self.tree).clone();
                let _ = leaf.node_data().get().unwrap().0.set(value);
            }
            29 => {
                let (root, leaf) = lock(&self.tree).clone();
                note(format!(
                    "tree {} {} {}",
                    root.is_children_materialized(),
                    leaf.depth(),
                    leaf.node_data().get().unwrap().1.get()
                ));
            }
            30 => drop(item.vm.reactive().observable("extra", value)),
            _ => self.bench.pass(),
        }
    }
}

/// A new tree, activated, whose factory lists the leaf that is returned with
/// it.
fn plant(hub: &MessageHub) -> (Branch, Branch) {
    let leaf = branch("leaf", Vec::new(), hub);
    let root = branch("root", vec![leaf.clone()], hub);
    activate(&root);
    (root, leaf)
}

#[test]
fn a_random_program_gives_the_same_transcript_with_the_diagnostics_on_and_off() {
    // R19.13, ADR-0234 §2.7 rule 1: every value read, message, raise and
    // reaction run
    let bench = Bench::new();
    let mut reported = BTreeSet::new();
    for seed in 1..=100 {
        set_development_diagnostics(Some(false));
        let scheduled = bench.scheduled();
        let off = RandomProgram::new(&bench, seed).run();
        assert_eq!(bench.scheduled(), scheduled);
        assert_eq!(bench.reports.take(), [""; 0]);
        let failures = take_reports();

        set_development_diagnostics(Some(true));
        reset_reports();
        let on = RandomProgram::new(&bench, seed).run();
        bench.pass();
        reported.extend(
            bench
                .reports
                .take()
                .iter()
                .map(|report| report.split(" (").next().unwrap_or_default().to_string()),
        );
        let first = on.iter().zip(&off).position(|(on, off)| on != off);
        assert_eq!(
            first,
            None,
            "seed {seed}: {:?} {:?}",
            first.map(|i| &on[i..]),
            first.map(|i| &off[i..])
        );
        assert_eq!(on.len(), off.len(), "seed {seed}");
        assert!(on.len() > 100);
        assert_eq!(take_reports(), failures, "seed {seed}");
    }
    // The programs make each misuse that they can make.
    assert!(reported.len() >= 7, "{reported:#?}");
}

#[test]
fn a_registration_inside_a_frame_is_refused_and_not_reported_as_late_state() {
    // R16.7, R19.9
    let bench = Bench::new();
    let vm = bench.vm("late");
    let reactive = vm.reactive();
    let value = vm
        .reactive()
        .computed("value", move || reactive.observable("late", 1).is_err())
        .unwrap();
    activate(&vm);
    assert!(is_write(&value.try_get()));
    assert_eq!(observers(&value.0.node), 0);
    assert_eq!(bench.reports.take(), [""; 0]);
}
