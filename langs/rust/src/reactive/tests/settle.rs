//! Writes, settles and ordering (R6, R8): the prototype's `settle` file and
//! the TypeScript settle cases.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::support::{frame_sources, gate, idle, observers, serial, Log, TestVm};
use crate::reactive::{
    bump_versions, development_diagnostics_for, set_development_diagnostics, write_sources, Color,
    Derived, Frame, Source, Version,
};
use crate::{lock, Message};

/// A → B, A → C, B + C → D (R6.9), activated.
struct Diamond {
    vm: TestVm,
    a: Source<i32>,
    d: Derived<String>,
    /// The evaluations of B, C and D, and the B/C pair that D read.
    evaluations: Log,
}

fn diamond(name: &str) -> Diamond {
    let vm = TestVm::new(name);
    let evaluations = Log::new();
    let a = vm.state("a", 1);
    let b = vm.computed(
        "b",
        with!(a, evaluations => move || {
            evaluations.push("b");
            a.get() + 1
        }),
    );
    let c = vm.computed(
        "c",
        with!(a, evaluations => move || {
            evaluations.push("c");
            a.get() * 10
        }),
    );
    let d = vm.computed(
        "d",
        with!(b, c, evaluations => move || {
            let (b, c) = (b.get(), c.get());
            evaluations.push(format!("d {b}/{c}"));
            format!("{b}:{c}")
        }),
    );
    vm.activate();
    Diamond {
        vm,
        a,
        d,
        evaluations,
    }
}

#[test]
fn each_changed_value_is_one_helper_call_hub_message_first() {
    // R8.3, R6.6 a (prototype: settle)
    let _serial = serial();
    let diamond = diamond("diamond");
    let deliveries = diamond.vm.deliveries();

    diamond.a.set(2).unwrap();
    assert_eq!(
        deliveries.log.take(),
        [
            "hub:diamond.a",
            "local:diamond.a",
            "hub:diamond.b",
            "local:diamond.b",
            "hub:diamond.c",
            "local:diamond.c",
            "hub:diamond.d",
            "local:diamond.d",
        ]
    );
}

#[test]
fn an_equal_re_evaluation_stops_propagation_and_keeps_its_version() {
    // R6.4, R6.5 (prototype: settle)
    let _serial = serial();
    let vm = TestVm::new("parity");
    let n = vm.state("n", 1);
    let odd = vm.computed("odd", with!(n => move || n.get() % 2 == 1));
    vm.computed(
        "text",
        with!(odd => move || if odd.get() { "odd" } else { "even" }),
    );
    vm.activate();
    let names = vm.names();
    let version = odd.node.version();

    n.set(3).unwrap();
    assert_eq!(names.take(), ["parity.n"]);
    assert_eq!(odd.node.version(), version);

    n.set(4).unwrap();
    assert_eq!(names.take(), ["parity.n", "parity.odd", "parity.text"]);
}

#[test]
fn one_write_of_a_diamond_evaluates_each_node_once_and_announces_d_once() {
    // R6.9 (prototype: settle)
    let _serial = serial();
    let diamond = diamond("diamond");
    diamond.evaluations.take();
    let names = diamond.vm.names();

    diamond.a.set(5).unwrap();
    assert_eq!(diamond.evaluations.take(), ["b", "c", "d 6/50"]);
    assert_eq!(diamond.d.peek(), "6:50");
    let announced = names.take();
    assert_eq!(
        announced.iter().filter(|name| *name == "diamond.d").count(),
        1
    );
}

#[test]
fn two_writes_of_a_diamond_are_two_settles_and_announce_d_twice() {
    // R6.9, R7.6 (prototype: settle)
    let _serial = serial();
    let diamond = diamond("twice");
    let names = diamond.vm.names();

    diamond.a.set(2).unwrap();
    diamond.a.set(3).unwrap();
    let announced = names.take();
    assert_eq!(
        announced.iter().filter(|name| *name == "twice.d").count(),
        2
    );
}

#[test]
fn a_name_that_an_outer_and_a_nested_settle_change_is_announced_by_both() {
    // R9.4 (prototype: settle)
    let _serial = serial();
    let diamond = diamond("diamond");
    let values = Log::new();
    let (a, d) = (diamond.a.clone(), diamond.d.clone());
    let _subscription = diamond
        .vm
        .vm
        .hub()
        .subscribe(with!(values => move |message| {
            let Message::PropertyChanged(message) = message else {
                return;
            };
            if message.property_name == "a" && a.peek() == 2 {
                a.set(3).unwrap();
            }
            if message.property_name == "d" {
                values.push(d.peek());
            }
        }));

    diamond.a.set(2).unwrap();
    assert_eq!(values.take(), ["4:30", "4:30"]);
}

#[test]
fn one_settle_announces_by_height_and_index_then_raises_commands_then_runs_reactions() {
    // R8.1, R6.6 (prototype: settle)
    let _serial = serial();
    let vm = TestVm::new("ordered");
    let events = Log::new();
    let x = vm.state("x", 1);
    let y = vm.state("y", 1);
    let slot = Arc::new(std::sync::OnceLock::<Derived<i32>>::new());
    // Registered before `low`, so it has the lower index; its height is higher.
    let top = vm.computed("top", with!(slot => move || slot.get().unwrap().get() + 1));
    let low = vm.computed("low", with!(x, y => move || x.get() + y.get()));
    slot.set(low).ok().unwrap();
    vm.activate();
    let command = Frame::command(&vm.owner, with!(events => move || events.push("raise")));
    assert_eq!(command.evaluate(with!(x => move || x.get() > 0)), Ok(true));
    let reaction = Frame::reaction(
        &vm.owner,
        "reaction",
        with!(top, events => move || {
            events.push(format!("reaction:{}", top.get()));
        }),
    );
    reaction.start().unwrap();
    let _subscription = vm.vm.hub().subscribe(with!(events => move |message| {
        if let Message::PropertyChanged(message) = message {
            events.push(format!("hub:{}", message.property_name));
        }
    }));
    events.take();

    write_sources(vec![y.assign(2), x.assign(3)]).unwrap();
    assert_eq!(
        events.take(),
        [
            "hub:x",
            "hub:y",
            "hub:low",
            "hub:top",
            "raise",
            "reaction:6"
        ]
    );
}

#[test]
fn bumping_an_invalidation_node_re_evaluates_and_announces_only_a_change() {
    // R6.1
    let _serial = serial();
    let vm = TestVm::new("invalidate");
    let outside = Arc::new(AtomicUsize::new(1));
    let label = vm.computed(
        "label",
        with!(outside => move || {
            format!("value {}", outside.load(Ordering::SeqCst))
        }),
    );
    vm.activate();
    let names = vm.names();

    label.invalidate().unwrap();
    assert!(names.take().is_empty());

    outside.store(2, Ordering::SeqCst);
    label.invalidate().unwrap();
    assert_eq!(names.take(), ["invalidate.label"]);
    assert_eq!(label.peek(), "value 2");
}

#[test]
fn invalidating_several_computeds_and_bumping_an_announcement_node_are_one_write_each() {
    // R6.1, R15.3 at graph level
    let _serial = serial();
    let vm = TestVm::new("bumps");
    let outside = Arc::new(AtomicUsize::new(1));
    let external = Version::announcement(Some(&vm.owner), "external");
    let first = vm.computed(
        "first",
        with!(outside => move || outside.load(Ordering::SeqCst)),
    );
    let second = vm.computed(
        "second",
        with!(outside => move || outside.load(Ordering::SeqCst) * 10),
    );
    let evaluations = Arc::new(AtomicUsize::new(0));
    vm.computed(
        "both",
        with!(first, second, evaluations => move || {
            evaluations.fetch_add(1, Ordering::SeqCst);
            first.get() + second.get()
        }),
    );
    let watched = vm.computed(
        "watched",
        with!(external, outside => move || {
            external.get();
            outside.load(Ordering::SeqCst)
        }),
    );
    vm.activate();
    let names = vm.names();
    evaluations.store(0, Ordering::SeqCst);

    outside.store(2, Ordering::SeqCst);
    bump_versions(&[first.invalidation(), second.invalidation()]).unwrap();
    assert_eq!(names.take(), ["bumps.first", "bumps.second", "bumps.both"]);
    assert_eq!(evaluations.load(Ordering::SeqCst), 1);

    assert_eq!(watched.peek(), 1);
    bump_versions(&[&external]).unwrap();
    assert_eq!(names.take(), ["bumps.watched"]);
    assert_eq!(watched.peek(), 2);
}

#[test]
fn after_one_raise_a_command_frame_has_no_sources_until_it_is_evaluated_again() {
    // R6.6 b, R10.3 at graph level
    let _serial = serial();
    let vm = TestVm::new("command");
    let x = vm.state("x", 1);
    let raises = Arc::new(AtomicUsize::new(0));
    let command = Frame::command(
        &vm.owner,
        with!(raises => move || {
            raises.fetch_add(1, Ordering::SeqCst);
        }),
    );
    let predicate = with!(x => move || x.get() > 0);

    assert_eq!(command.evaluate(predicate.clone()), Ok(true));
    assert_eq!(frame_sources(&command), ["x"]);

    x.set(2).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 1);
    assert!(frame_sources(&command).is_empty());
    assert_eq!(observers(&x.node), 0);

    x.set(3).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 1);

    assert_eq!(command.evaluate(predicate), Ok(true));
    x.set(4).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 2);
}

#[test]
fn acceptance_ignores_a_disposed_owner_and_an_equal_value() {
    // R6.2, R9.5
    let _serial = serial();
    let announced = Log::new();
    let (owner, gone) = gate("Gate", "x", &announced);
    let s = Source::state(Some(&owner), "s", 1);
    gone.store(true, Ordering::SeqCst);
    assert_eq!(write_sources(vec![s.assign(2)]), Ok(false));
    assert_eq!(s.peek(), 1);

    let vm = TestVm::new("accept");
    let t = vm.state("t", 1);
    let names = vm.names();
    let version = t.node.version();
    assert_eq!(write_sources(vec![t.assign(1)]), Ok(false));
    assert_eq!(t.node.version(), version);
    assert!(names.take().is_empty());
    assert!(idle());

    assert_eq!(write_sources(vec![t.assign(2)]), Ok(true));
    assert_eq!(t.node.version(), version + 1);
    assert_eq!(names.take(), ["accept.t"]);
}

#[test]
fn an_accepted_write_bumps_the_version_and_brings_the_dependents_up_to_date() {
    // R6.3, R6.7
    let _serial = serial();
    let vm = TestVm::new("commit");
    let s = vm.state("s", 1);
    let a = vm.computed("a", with!(s => move || s.get()));
    let b = vm.computed("b", with!(a => move || a.get()));
    vm.activate();
    let names = vm.names();
    let (s_before, b_before) = (s.node.version(), b.node.version());

    s.set(2).unwrap();
    assert_eq!(s.node.version(), s_before + 1);
    assert_eq!(b.node.version(), b_before + 1);
    assert_eq!(lock(&b.node.data).color, Color::Clean);
    assert_eq!(b.peek(), 2);
    assert_eq!(names.take(), ["commit.s", "commit.a", "commit.b"]);
}

#[test]
fn an_eager_computed_is_evaluated_once_per_write_and_a_memo_no_eager_node_reads_stays_dirty() {
    // R6.4, R3.11
    let _serial = serial();
    let vm = TestVm::new("eager");
    let s = vm.state("s", 1);
    let published = Arc::new(AtomicUsize::new(0));
    let memo_runs = Arc::new(AtomicUsize::new(0));
    vm.computed(
        "published",
        with!(s, published => move || {
            published.fetch_add(1, Ordering::SeqCst);
            s.get()
        }),
    );
    let memo = vm.memo(with!(s, memo_runs => move |_: Option<&i32>| {
        memo_runs.fetch_add(1, Ordering::SeqCst);
        s.get()
    }));
    vm.activate();
    assert_eq!(memo.peek(), 1);
    memo_runs.store(0, Ordering::SeqCst);
    published.store(0, Ordering::SeqCst);

    s.set(2).unwrap();
    assert_eq!(published.load(Ordering::SeqCst), 1);
    assert_eq!(memo_runs.load(Ordering::SeqCst), 0);
    assert_eq!(lock(&memo.node.data).color, Color::Dirty);
    assert_eq!(memo.get(), 2);
    assert_eq!(memo_runs.load(Ordering::SeqCst), 1);
}

#[test]
fn a_state_node_has_height_zero_and_a_computed_one_more_than_its_deepest_dependency() {
    // R6.8
    let _serial = serial();
    let vm = TestVm::new("height");
    let s = vm.state("s", 1);
    let a = vm.computed("a", with!(s => move || s.get()));
    let b = vm.computed("b", with!(a => move || a.get()));
    vm.activate();
    assert_eq!(s.node.height(), 0);
    assert_eq!(a.node.height(), 1);
    assert_eq!(b.node.height(), 2);
}

/// A value that counts its drops.
#[derive(Debug)]
struct Counted(i32, Arc<AtomicUsize>);

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn a_settle_keeps_no_old_value_alive() {
    // R6.5: the settled values and the remembered comparisons are released
    // once the changed set is known.
    let _serial = serial();
    let vm = TestVm::new("retain");
    let drops = Arc::new(AtomicUsize::new(0));
    let s = vm.state("s", Arc::new(Counted(1, Arc::clone(&drops))));
    let mirror = vm.computed("mirror", with!(s => move || s.get()));
    vm.activate();

    s.set(Arc::new(Counted(2, Arc::clone(&drops)))).unwrap();
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(mirror.peek().0, 2);
}

#[test]
fn the_override_decides_the_switch_in_every_build() {
    // R19.11, R19.13
    let _serial = serial();
    let quiet = TestVm::with_switch("quiet", false);
    let loud = TestVm::with_switch("loud", true);

    set_development_diagnostics(Some(true));
    assert!(development_diagnostics_for(Some(&quiet.owner)));
    assert!(development_diagnostics_for(None));
    set_development_diagnostics(Some(false));
    assert!(!development_diagnostics_for(Some(&loud.owner)));
    assert!(!development_diagnostics_for(None));
    set_development_diagnostics(None);
    assert!(!development_diagnostics_for(Some(&quiet.owner)));
    assert!(development_diagnostics_for(Some(&loud.owner)));
    assert_eq!(development_diagnostics_for(None), cfg!(debug_assertions));
}
