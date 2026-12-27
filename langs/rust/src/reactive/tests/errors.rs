//! Equalities and errors (R6.10, R16): the prototype's `errors` file and the
//! TypeScript error cases.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::support::{frame_sources, idle, observers, panic_of, serial, Log, TestVm};
use crate::reactive::{
    bump_versions, change, graph, run_cleanup, set_development_diagnostics, take_reports,
    write_sources, Derived, Frame, ReactiveError, Version,
};

#[test]
fn a_custom_equality_runs_untracked() {
    // R6.10
    let _serial = serial();
    let vm = TestVm::new("equality");
    let gate = vm.state("gate", 1);
    let target = vm.state_with(
        "target",
        1,
        with!(gate => move |a: &i32, b: &i32| {
            gate.get();
            a == b
        }),
    );
    let effect = vm.effect(with!(target => move || target.set(2).unwrap()));

    effect.start().unwrap();
    assert!(frame_sources(&effect).is_empty());
    assert_eq!(observers(&gate.node), 0);
    assert_eq!(target.peek(), 2);
}

#[test]
fn a_write_inside_an_equality_returns_the_write_error_and_the_equality_still_decides() {
    // R6.10, R16.7 (Rust case)
    let _serial = serial();
    let vm = TestVm::new("equality");
    let other = vm.state("other", 1);
    let refused = Log::<ReactiveError>::default();
    let writing = vm.state_with(
        "writing",
        1,
        with!(other, refused => move |_: &i32, _: &i32| {
            if let Err(error) = other.set(2) {
                refused.push(error);
            }
            true
        }),
    );

    // The equality says "equal", so the write is not accepted.
    assert_eq!(write_sources(vec![writing.assign(2)]), Ok(false));
    assert_eq!(writing.peek(), 1);
    assert_eq!(other.peek(), 1);
    assert!(matches!(refused.take()[..], [ReactiveError::Write(_)]));
    assert!(take_reports().is_empty());
}

#[test]
fn a_write_inside_an_equality_marks_no_frame_failed() {
    // R16.7 (Rust case): the equality of a node that a computed pulls runs
    // inside the computed's evaluation frame.
    let _serial = serial();
    let vm = TestVm::new("pulled");
    let s = vm.state("s", 1);
    let t = vm.state("t", 1);
    let other = vm.state("other", 1);
    let refused = Log::<ReactiveError>::default();
    let inner = Derived::computed_with(
        Some(&vm.owner),
        "inner",
        with!(t => move || t.get()),
        with!(other, refused => move |a: &i32, b: &i32| {
            if let Err(error) = other.set(9) {
                refused.push(error);
            }
            a == b
        }),
    );
    let outer = vm.computed("outer", with!(s, inner => move || s.get() + inner.get()));
    vm.activate();

    write_sources(vec![s.assign(2), t.assign(2)]).unwrap();
    assert_eq!(outer.try_get(), Ok(4));
    assert!(matches!(refused.take()[..], [ReactiveError::Write(_)]));
    assert_eq!(other.peek(), 1);
}

#[test]
fn a_panicking_equality_counts_as_not_equal_and_each_call_is_reported_once() {
    // R6.10, R16.11
    let _serial = serial();
    let vm = TestVm::new("throwing");
    let n = vm.state_with("n", 1, |_: &i32, _: &i32| panic!("equality failed"));
    let names = vm.names();

    assert_eq!(write_sources(vec![n.assign(1)]), Ok(true));
    assert_eq!(write_sources(vec![n.assign(2)]), Ok(true));
    assert_eq!(names.take(), ["throwing.n", "throwing.n"]);
    assert_eq!(take_reports(), ["equality failed", "equality failed"]);
}

#[test]
fn an_equality_that_reads_its_own_node_reads_the_previous_value() {
    // R6.10: the node is clean while its equality runs.
    let _serial = serial();
    let vm = TestVm::new("selfeq");
    let s = vm.state("s", 1);
    let slot = Arc::new(OnceLock::<Derived<i32>>::new());
    let seen = Log::<i32>::default();
    let n = vm.computed_with(
        "n",
        with!(s => move || s.get()),
        with!(slot, seen => move |a: &i32, b: &i32| {
            seen.push(slot.get().unwrap().peek());
            a == b
        }),
    );
    assert!(slot.set(n.clone()).is_ok());
    vm.activate();
    let names = vm.names();

    s.set(2).unwrap();
    assert_eq!(seen.take(), [1]);
    assert_eq!(n.peek(), 2);
    assert_eq!(names.take(), ["selfeq.s", "selfeq.n"]);
    assert!(take_reports().is_empty());
}

#[test]
fn an_equality_that_reads_a_downstream_node_runs_once() {
    // R6.10, R6.4: the downstream node is checked, not evaluated, inside the
    // equality, and the settle brings it up to date afterwards.
    let _serial = serial();
    let vm = TestVm::new("downeq");
    let a = vm.state("a", 1);
    let slot = Arc::new(OnceLock::<Derived<i32>>::new());
    let seen = Log::<i32>::default();
    let n = vm.computed_with(
        "n",
        with!(a => move || a.get()),
        with!(slot, seen => move |x: &i32, y: &i32| {
            seen.push(slot.get().unwrap().peek());
            x == y
        }),
    );
    let after = vm.computed("after", with!(n => move || n.get() + 1));
    assert!(slot.set(after.clone()).is_ok());
    vm.activate();
    let names = vm.names();

    a.set(2).unwrap();
    assert_eq!(seen.take(), [2]);
    assert_eq!(after.peek(), 3);
    assert_eq!(names.take(), ["downeq.a", "downeq.n", "downeq.after"]);
}

/// A value whose `PartialEq` panics while `armed` is set.
#[derive(Clone, Debug)]
struct Bomb {
    value: i32,
    armed: Arc<AtomicBool>,
}

impl Bomb {
    fn new(value: i32, armed: &Arc<AtomicBool>) -> Self {
        Self {
            value,
            armed: Arc::clone(armed),
        }
    }
}

impl PartialEq for Bomb {
    fn eq(&self, other: &Self) -> bool {
        assert!(!self.armed.load(Ordering::SeqCst), "PartialEq failed");
        self.value == other.value
    }
}

#[test]
fn a_panicking_partial_eq_in_a_settle_leaves_the_graph_ready_for_the_next_write() {
    // R6.10: `PartialEq` runs directly, so its panic reaches the writer; the
    // interrupted settle leaves nothing behind (R6.4, R16.3).
    let _serial = serial();
    let vm = TestVm::new("bomb");
    let armed = Arc::new(AtomicBool::new(false));
    let s = vm.state("s", 1);
    let exploding = vm.computed(
        "exploding",
        with!(s, armed => move || Bomb::new(s.get(), &armed)),
    );
    let tens = vm.computed("tens", with!(s => move || s.get() * 10));
    let failing = vm.computed("failing", || -> i32 { panic!("always fails") });
    vm.activate();
    let names = vm.names();

    armed.store(true, Ordering::SeqCst);
    let text = panic_of(|| {
        let _ = s.set(2);
    });
    armed.store(false, Ordering::SeqCst);
    assert_eq!(text, "PartialEq failed");
    {
        let graph = graph();
        assert!(!graph.settling && graph.epoch.is_none() && graph.pending.is_empty());
    }
    assert!(idle());
    names.take();
    take_reports();
    // The node whose comparison panicked stays dirty, so a read evaluates it again.
    assert_eq!(exploding.peek().value, 2);

    // A direct read outside a settle is not reported (R16.3).
    assert!(failing.try_get().is_err());
    assert!(take_reports().is_empty());
    // An unrelated write settles and announces only its own change.
    let t = vm.state("t", 0);
    t.set(1).unwrap();
    assert_eq!(names.take(), ["bomb.t"]);
    assert_eq!(tens.peek(), 20);
    // The node whose comparison panicked is evaluated again by the next settle.
    s.set(3).unwrap();
    assert_eq!(names.take(), ["bomb.s", "bomb.exploding", "bomb.tens"]);
}

#[test]
fn a_panicking_partial_eq_in_a_write_settles_the_keys_it_committed_first() {
    // R6.10, R7.3
    let _serial = serial();
    let vm = TestVm::new("partial");
    let armed = Arc::new(AtomicBool::new(false));
    let a = vm.state("a", 1);
    let b = vm.state("b", Bomb::new(1, &armed));
    let doubled = vm.computed("doubled", with!(a => move || a.get() * 2));
    vm.activate();
    let names = vm.names();

    armed.store(true, Ordering::SeqCst);
    let text = panic_of(|| {
        let _ = write_sources(vec![a.assign(2), b.assign(Bomb::new(2, &armed))]);
    });
    armed.store(false, Ordering::SeqCst);
    assert_eq!(text, "PartialEq failed");
    assert_eq!(names.take(), ["partial.a", "partial.doubled"]);
    assert_eq!(doubled.peek(), 4);
    assert_eq!(b.peek().value, 1);
    assert!(idle());

    let t = vm.state("t", 0);
    t.set(1).unwrap();
    assert_eq!(names.take(), ["partial.t"]);
}

/// A view-model with `level` and a computed `reading` that panics for a
/// negative level.
fn source(
    name: &str,
) -> (
    TestVm,
    crate::reactive::Source<i32>,
    Derived<i32>,
    Arc<AtomicUsize>,
) {
    let vm = TestVm::new(name);
    let level = vm.state("level", 1);
    let calls = Arc::new(AtomicUsize::new(0));
    let reading = vm.computed(
        "reading",
        with!(level, calls => move || {
            calls.fetch_add(1, Ordering::SeqCst);
            let value = level.get();
            assert!(value >= 0, "bad level {value}");
            value
        }),
    );
    (vm, level, reading, calls)
}

#[test]
fn a_panicking_computed_enters_error_state_and_is_evaluated_again_on_each_read() {
    // R16.1, R16.3
    let _serial = serial();
    let (vm, level, reading, calls) = source("errors");
    vm.activate();
    let names = vm.names();

    level.set(-1).unwrap();
    assert_eq!(names.take(), ["errors.level", "errors.reading"]);

    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        panic_of(|| {
            let _ = reading.get();
        }),
        "bad level -1"
    );
    assert_eq!(
        reading.try_get(),
        Err(ReactiveError::Panic("bad level -1".into()))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(take_reports(), ["bad level -1"]);
}

#[test]
fn the_same_error_again_is_neither_announced_nor_reported() {
    // R16.2, R6.5
    let _serial = serial();
    let vm = TestVm::new("same");
    let other = vm.state("other", 1);
    vm.computed(
        "failing",
        with!(other => move || -> i32 {
            other.get();
            panic!("fixed")
        }),
    );
    vm.activate();
    let names = vm.names();

    other.set(2).unwrap();
    assert_eq!(names.take(), ["same.other"]);
    assert!(take_reports().is_empty());
}

#[test]
fn each_change_into_error_state_and_to_a_different_error_is_reported_once() {
    // R16.2, R16.3
    let _serial = serial();
    let (vm, level, reading, _) = source("reports");
    vm.activate();

    for value in [-1, -2, 3, -4] {
        level.set(value).unwrap();
    }
    assert_eq!(
        reading.try_get(),
        Err(ReactiveError::Panic("bad level -4".into()))
    );
    assert_eq!(
        take_reports(),
        ["bad level -1", "bad level -2", "bad level -4"]
    );
}

#[test]
fn an_error_that_a_read_inside_a_change_scope_finds_is_announced_once_and_not_reported() {
    // R16.3: that read is a direct read, so its error goes to its reader.
    let _serial = serial();
    let (vm, level, reading, _) = source("scope");
    vm.activate();
    let names = vm.names();

    change(|| {
        level.set(-1).unwrap();
        assert_eq!(
            reading.try_get(),
            Err(ReactiveError::Panic("bad level -1".into()))
        );
    })
    .unwrap();
    assert_eq!(names.take(), ["scope.level", "scope.reading"]);
    assert!(take_reports().is_empty());
}

#[test]
fn transitions_into_out_of_and_between_errors_are_announced_and_reported_once_each() {
    // R16.1 to R16.3 (prototype: errors)
    let _serial = serial();
    let (vm, level, reading, calls) = source("source");
    vm.computed(
        "label",
        with!(reading => move || match reading.try_get() {
            Ok(value) => format!("ok {value}"),
            Err(_) => "fault".to_string(),
        }),
    );
    vm.activate();
    let names = vm.names();

    level.set(-1).unwrap();
    assert_eq!(
        names.take(),
        ["source.level", "source.reading", "source.label"]
    );
    assert_eq!(take_reports(), ["bad level -1"]);

    level.set(-2).unwrap();
    assert_eq!(names.take(), ["source.level", "source.reading"]);
    assert_eq!(take_reports(), ["bad level -2"]);

    calls.store(0, Ordering::SeqCst);
    assert!(reading.try_get().is_err());
    assert!(reading.try_get().is_err());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "an error is never memoized"
    );
    assert!(take_reports().is_empty(), "a direct read does not report");

    level.set(3).unwrap();
    assert_eq!(
        names.take(),
        ["source.level", "source.reading", "source.label"]
    );
    assert_eq!(reading.peek(), 3);
}

#[test]
fn errors_compare_by_variant_and_text() {
    // R16.2
    let panic = |text: &str| ReactiveError::Panic(text.to_string());
    assert_eq!(panic("bad"), panic("bad"));
    assert_ne!(panic("bad"), panic("worse"));
    assert_ne!(
        ReactiveError::Write("same".to_string()),
        ReactiveError::Cycle("same".to_string())
    );
}

#[test]
fn a_write_inside_an_evaluation_frame_fails_the_frame_whatever_it_returns() {
    // R16.7 (Rust case), R6.2, R16.4 (prototype: errors, the write and the
    // predicate parts of the first case), in both settings of the switch
    let _serial = serial();
    for development in [true, false] {
        set_development_diagnostics(Some(development));
        let vm = TestVm::new("writer");
        let n = vm.state("n", 1);
        let external = Version::announcement(Some(&vm.owner), "external");
        let writes = vm.computed(
            "writes",
            with!(n => move || {
                let _ignored = n.set(5);
                0
            }),
        );
        let bumps = vm.computed(
            "bumps",
            with!(external => move || {
                let _ignored = bump_versions(&[&external]);
                0
            }),
        );
        let reader = vm.computed("reader", with!(writes => move || writes.get() + 1));
        vm.activate();
        let names = vm.names();

        let Err(ReactiveError::Write(text)) = writes.try_get() else {
            panic!("the write fails the frame");
        };
        let raised = panic_of(|| {
            let _ = writes.get();
        });
        assert_eq!(raised, text);
        assert!(matches!(bumps.try_get(), Err(ReactiveError::Write(_))));
        // A frame that reads the failed node fails with the same error.
        assert_eq!(reader.try_get(), Err(ReactiveError::Write(text)));
        assert_eq!(n.peek(), 1);
        assert_eq!(external.node.version(), 0);
        assert!(names.take().is_empty());

        // A predicate frame that writes fails too, so its command reads false.
        let command = Frame::command(&vm.owner, || {});
        let predicate = command.evaluate(with!(n => move || n.set(5).is_ok()));
        assert!(matches!(predicate, Err(ReactiveError::Write(_))));
        assert_eq!(n.peek(), 1);
    }
}

#[test]
fn a_failing_cleanup_is_swallowed() {
    // R16.12
    let _serial = serial();
    let ran = Log::new();
    run_cleanup(|| panic!("cleanup failed"));
    run_cleanup(with!(ran => move || ran.push("cleanup")));
    assert_eq!(ran.take(), ["cleanup"]);
    assert!(take_reports().is_empty());
}
