//! The drain, the development bound and the producer flush (R8.2, R9, R16.9,
//! R16.10, R19.11): the TypeScript drain cases and the cases that the #3022
//! fix added.

use std::iter::once;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::support::{frame_sources, gate, idle, queued_announcements, serial, Log, TestVm};
use crate::lock;
use crate::reactive::{
    drain, enqueue, flush_producer, set_development_diagnostics, take_reports, write_sources,
    Entry, Frame, ReactiveError, Source,
};

const OVERFLOW: &str =
    "Reactive drain processed one entry more than 10000 times; cycle involving: ";

#[test]
fn a_run_is_skipped_when_the_reads_did_not_change_after_it_was_marked() {
    // R9.2
    let _serial = serial();
    let vm = TestVm::new("skip");
    let x = vm.state("x", 0);
    let y = vm.state("y", 0);
    let seen = Log::<i32>::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let writes_then_reads = vm.effect(with!(x, y, seen, runs => move || {
        runs.fetch_add(1, Ordering::SeqCst);
        let value = x.get();
        if value > 0 {
            y.set(value * 2).unwrap();
        }
        seen.push(y.get());
    }));
    writes_then_reads.start().unwrap();
    x.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(seen.take(), [0, 2]);

    // A reaction that read a value before its own write changed it runs again.
    let z = vm.state("z", 0);
    let w = vm.state("w", 0);
    let reads = Log::<i32>::default();
    let reads_then_writes = vm.effect(with!(z, w, reads => move || {
        let before = w.get();
        reads.push(before);
        let trigger = z.get();
        if trigger > 0 && before != trigger * 2 {
            w.set(trigger * 2).unwrap();
        }
    }));
    reads_then_writes.start().unwrap();
    z.set(1).unwrap();
    assert_eq!(reads.take(), [0, 0, 2]);
}

#[test]
fn a_write_during_the_drain_appends_its_entries_and_delivery_never_recurses() {
    // R9.3, R8.2 (prototype: settle)
    let _serial = serial();
    let vm = TestVm::new("chain");
    let n = vm.state("n", 0);
    let next = vm.computed("next", with!(n => move || n.get() + 1));
    vm.activate();
    let order = Log::new();
    let depth = Arc::new(AtomicUsize::new(0));
    let deepest = Arc::new(AtomicUsize::new(0));
    let _observer = vm.on_local(with!(n, next, order, depth, deepest => move |name| {
        let current = depth.fetch_add(1, Ordering::SeqCst) + 1;
        deepest.fetch_max(current, Ordering::SeqCst);
        let value = if name == "n" { n.peek() } else { next.peek() };
        order.push(format!("{name}={value}"));
        if name == "n" && n.peek() < 5 {
            n.set(n.peek() + 1).unwrap();
        }
        depth.fetch_sub(1, Ordering::SeqCst);
    }));

    n.set(1).unwrap();
    assert_eq!(
        order.take(),
        ["n=1", "next=3", "n=2", "next=4", "n=3", "next=5", "n=4", "next=6", "n=5", "next=6"]
    );
    assert_eq!(deepest.load(Ordering::SeqCst), 1);
    assert!(idle());
}

/// A view-model whose observer writes `count` and eleven more nodes again on
/// each announcement of `count`, until `limit`. The other nodes are created
/// first, so creation order differs from the order of the repeat counts.
fn runaway(vm: &TestVm, limit: u32) -> (Source<u32>, crate::PropertyChangedSubscription) {
    let others: Vec<Source<u32>> = (0..11)
        .map(|index| Source::state(Some(&vm.owner), format!("s{index}"), 0))
        .collect();
    let count = vm.state("count", 0_u32);
    let observer = vm.on_local(with!(count => move |name| {
        let next = count.peek() + 1;
        if name == "count" && next <= limit {
            let writes = once(count.assign(next)).chain(others.iter().map(|other| other.assign(next)));
            let _ = write_sources(writes.collect());
        }
    }));
    (count, observer)
}

#[test]
fn over_the_development_bound_the_drain_abandons_the_queue_and_returns_the_overflow_error() {
    // R9.6, R16.9, R19.13
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = TestVm::new("runaway");
    let (count, observer) = runaway(&vm, u32::MAX);

    let Err(ReactiveError::Overflow(message)) = count.set(1) else {
        panic!("the loop overflows");
    };
    let named = message.strip_prefix(OVERFLOW).expect("the R9.6 message");
    let named: Vec<&str> = named.split(", ").collect();
    assert_eq!(named.len(), 10, "at most ten entries: {message}");
    // The most repeated entry comes first, although it was created last.
    assert_eq!(named[0], "ComponentVm(runaway).count x10001");
    assert_eq!(named[1], "ComponentVm(runaway).s0 x10000");
    // The rest of the queue was abandoned, and the per-owner count is back to zero.
    assert_eq!(queued_announcements(&vm.owner), 0);
    assert!(idle());

    // The graph still works.
    drop(observer);
    let names = vm.names();
    count.set(0).unwrap();
    assert_eq!(names.take(), ["runaway.count"]);
}

#[test]
fn an_effect_that_writes_what_it_reads_overflows_and_names_the_effect() {
    // R9.6, R16.9 (prototype: errors, with a graph-level effect)
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = TestVm::new("runaway");
    let go = vm.state("go", false);
    let count = vm.state("count", 0_u32);
    let effect = vm.effect(with!(go, count => move || {
        if go.get() {
            let _ = count.set(count.get() + 1);
        }
    }));
    effect.start().unwrap();

    let Err(ReactiveError::Overflow(message)) = go.set(true) else {
        panic!("the effect overflows");
    };
    let key = format!("ComponentVm(runaway):effect#{} x", effect.index);
    assert!(
        message.starts_with(OVERFLOW) && message.contains(&key),
        "{message}"
    );
    // The rest of the queue was abandoned; the graph still works.
    let before = count.peek();
    go.set(false).unwrap();
    assert_eq!(count.peek(), before);
    assert!(idle());
}

#[test]
fn with_the_override_off_the_same_loop_is_not_cut() {
    // R9.6, R19.13
    let _serial = serial();
    set_development_diagnostics(Some(false));
    let vm = TestVm::new("bounded");
    let (count, _observer) = runaway(&vm, 12_000);

    count.set(1).unwrap();
    assert_eq!(count.peek(), 12_000);
}

#[test]
fn the_bound_follows_the_bound_owner_and_a_re_entrant_write_keeps_it() {
    // R19.11, R9.6
    let _serial = serial();
    set_development_diagnostics(None);
    let quiet = TestVm::with_switch("quiet", false);
    let loud = TestVm::with_switch("loud", true);
    let start = quiet.state("start", false);
    let count = loud.state("count", 0_u32);
    let _loop = loud.on_local(with!(count => move |name| {
        let current = count.peek();
        if name == "count" && current < 12_000 {
            let _ = count.set(current + 1);
        }
    }));
    let _trigger = quiet.on_local(with!(count => move |name| {
        if name == "start" {
            let _ = count.set(1);
        }
    }));

    // The quiet owner's write starts the drain; the loud owner's writes in it keep its bound owner.
    start.set(true).unwrap();
    assert_eq!(count.peek(), 12_000);

    // A drain that the loud owner starts overflows.
    assert!(matches!(count.set(0), Err(ReactiveError::Overflow(_))));
    assert!(idle());
}

#[test]
fn a_drain_started_by_a_node_with_no_owner_follows_debug_assertions() {
    // R19.11, R19.13
    let _serial = serial();
    set_development_diagnostics(None);
    let vm = TestVm::new("ownerless");
    let go = Source::state(None, "go", false);
    let n = Source::state(None, "n", 0_u32);
    let effect = vm.effect(with!(go, n => move || {
        if go.get() && n.get() < 12_000 {
            let _ = n.set(n.get() + 1);
        }
    }));
    effect.start().unwrap();

    let result = go.set(true);
    assert_eq!(result.is_err(), cfg!(debug_assertions));
    if !cfg!(debug_assertions) {
        assert_eq!(n.peek(), 12_000);
    }
    assert!(idle());
}

/// Each delivery of `p1` writes `p1` again; the `q1` observer flushes `p`, so
/// the loop runs inside one producer flush.
fn flush_loop(diagnostics: bool) -> (Result<bool, ReactiveError>, u32) {
    set_development_diagnostics(Some(diagnostics));
    let q = TestVm::new("q");
    let p = TestVm::new("p");
    let q1 = q.state("q1", 0_u32);
    let p1 = p.state("p1", 0_u32);
    let p_owner = Arc::clone(&p.owner);
    let _flush = q.on_local(move |name| {
        if name == "q1" {
            flush_producer(&p_owner);
        }
    });
    let _loop = p.on_local(with!(p1 => move |name| {
        let current = p1.peek();
        if name == "p1" && current < 12_000 {
            let _ = p1.set(current + 1);
        }
    }));
    let result = write_sources(vec![q1.assign(1), p1.assign(1)]);
    (result, p1.peek())
}

#[test]
fn a_producer_flush_counts_its_deliveries_toward_the_development_bound() {
    // R9.6, R9.8 (#3022)
    let _serial = serial();
    let (on, _) = flush_loop(true);
    let Err(ReactiveError::Overflow(message)) = on else {
        panic!("the flush loop overflows: {on:?}");
    };
    assert!(
        message.ends_with("cycle involving: ComponentVm(p).p1 x10001"),
        "{message}"
    );
    assert!(idle());

    let (off, p1) = flush_loop(false);
    assert_eq!(off, Ok(true));
    assert_eq!(p1, 12_000);
}

#[test]
fn a_fan_out_to_many_entries_with_one_class_and_name_is_delivered_in_full() {
    // R9.6 (#3022)
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let announced = Log::new();
    let nodes: Vec<Source<u8>> = (0..20_000)
        .map(|_| Source::state(Some(&gate("Row", "row", &announced).0), "s", 0))
        .collect();

    let writes = nodes.iter().map(|node| node.assign(1)).collect();
    assert_eq!(write_sources(writes), Ok(true));
    assert_eq!(announced.len(), 20_000);
}

#[test]
fn a_producer_flush_delivers_up_to_the_owner_last_announcement_and_leaves_raises_and_runs() {
    // R9.8
    let _serial = serial();
    let events = Log::new();
    let q = TestVm::new("q");
    let p = TestVm::new("p");
    let r = TestVm::new("r");
    let q1 = q.state("q1", 1);
    let p1 = p.state("p1", 1);
    let p3 = p.state("p3", 0);
    let r1 = r.state("r1", 0);
    p.computed("p2", with!(p1 => move || p1.get() + 1));
    p.activate();
    let command = Frame::command(&q.owner, with!(events => move || events.push("raise")));
    assert_eq!(
        command.evaluate(with!(q1 => move || q1.get() > 0)),
        Ok(true)
    );
    let effect = p.effect(with!(p1, events => move || {
        p1.get();
        events.push("effect");
    }));
    effect.start().unwrap();
    events.take();
    let p_owner = Arc::clone(&p.owner);
    let _q = q.on_local(with!(events => move |name| {
        events.push(format!("Q:{name}"));
        if name == "q1" {
            flush_producer(&p_owner);
            events.push("sent");
        }
    }));
    // An announcement of `p` that an observer queues during the flush is
    // delivered too; one of `r` queued after `p`'s last one waits for the send.
    let _p = p.on_local(with!(events, p3, r1 => move |name| {
        events.push(format!("P:{name}"));
        if name == "p1" {
            p3.set(1).unwrap();
        }
        if name == "p2" {
            r1.set(1).unwrap();
        }
    }));
    let _r = r.on_local(with!(events => move |name| events.push(format!("R:{name}"))));

    write_sources(vec![q1.assign(2), p1.assign(2)]).unwrap();
    assert_eq!(
        events.take(),
        ["Q:q1", "P:p1", "P:p2", "P:p3", "sent", "raise", "effect", "R:r1"]
    );
    assert!(idle());
}

#[test]
fn producer_flushes_nest_at_most_32_deep() {
    // R9.8
    let _serial = serial();
    let q = TestVm::new("q");
    let p = TestVm::new("p");
    let q1 = q.state("q1", 0);
    let nodes: Vec<Source<u8>> = (0..40)
        .map(|index| Source::state(Some(&p.owner), format!("s{index}"), 0))
        .collect();
    let active = Arc::new(AtomicUsize::new(0));
    let deepest = Arc::new(AtomicUsize::new(0));
    let delivered = Log::new();
    let p_owner = Arc::clone(&p.owner);
    let flush = Arc::new(with!(active => move || {
        active.fetch_add(1, Ordering::SeqCst);
        flush_producer(&p_owner);
        active.fetch_sub(1, Ordering::SeqCst);
    }));
    let _q = q.on_local(with!(flush => move |_| flush()));
    let _p = p.on_local(with!(flush, active, deepest, delivered => move |name| {
        deepest.fetch_max(active.load(Ordering::SeqCst), Ordering::SeqCst);
        delivered.push(name);
        flush();
    }));

    let writes = once(q1.assign(1)).chain(nodes.iter().map(|node| node.assign(1)));
    write_sources(writes.collect()).unwrap();
    assert_eq!(deepest.load(Ordering::SeqCst), 32);
    let expected: Vec<String> = (0..40).map(|index| format!("s{index}")).collect();
    assert_eq!(delivered.take(), expected);
    assert!(idle());
}

#[test]
fn a_producer_flush_with_nothing_queued_for_the_owner_delivers_nothing() {
    // R9.8
    let _serial = serial();
    let events = Log::new();
    let q = TestVm::new("q");
    let p = TestVm::new("p");
    let r = TestVm::new("r");
    let q1 = q.state("q1", 0);
    let r1 = r.state("r1", 0);
    let command = Frame::command(&p.owner, with!(events => move || events.push("raise")));
    command.evaluate(with!(q1 => move || q1.get())).unwrap();
    let p_owner = Arc::clone(&p.owner);
    let _q = q.on_local(with!(events => move |_| {
        events.push("flush");
        flush_producer(&p_owner);
        events.push("sent");
    }));
    let _r = r.on_local(with!(events => move |name| events.push(format!("R:{name}"))));

    flush_producer(&p.owner);
    // The raise of `p`'s command and the announcement of `r` keep their places.
    write_sources(vec![q1.assign(1), r1.assign(1)]).unwrap();
    assert_eq!(events.take(), ["flush", "sent", "R:r1", "raise"]);
}

#[test]
fn one_queue_delivers_announce_run_and_raise_entries_in_fifo_order() {
    // R9.1, R9.2
    let _serial = serial();
    let order = Log::new();
    let (owner, _gone) = gate("Gate", "queue", &order);
    let node = Source::state(Some(&owner), "announce", 0);
    let run = Frame::reaction(&owner, "effect", with!(order => move || order.push("run")));
    lock(&run.data).dirty = true;
    let raise = Frame::command(&owner, with!(order => move || order.push("raise")));

    enqueue(Entry::Announce(Arc::clone(&node.node)));
    enqueue(Entry::Run(run));
    enqueue(Entry::Raise(raise));
    drain().unwrap();
    assert_eq!(order.take(), ["announce", "run", "raise"]);
}

#[test]
fn the_entries_of_a_disposed_owner_are_dropped() {
    // R9.2, R9.5
    let _serial = serial();
    let announced = Log::new();
    let (owner, gone) = gate("Gate", "gone", &announced);
    let node = Source::state(Some(&owner), "queued", 0);
    enqueue(Entry::Announce(Arc::clone(&node.node)));
    assert_eq!(queued_announcements(&owner), 1);

    gone.store(true, Ordering::SeqCst);
    drain().unwrap();
    assert!(announced.take().is_empty());
    assert_eq!(queued_announcements(&owner), 0);
    assert!(idle());
}

#[test]
fn a_failing_local_observer_does_not_stop_the_drain() {
    // R16.10
    let _serial = serial();
    let vm = TestVm::new("observers");
    let a = vm.state("a", 0);
    let b = vm.state("b", 0);
    let _failing = vm.on_local(|name| {
        if name == "a" {
            panic!("observer failed");
        }
    });
    let deliveries = vm.deliveries();

    write_sources(vec![a.assign(1), b.assign(1)]).unwrap();
    assert_eq!(
        deliveries.log.take(),
        [
            "hub:observers.a",
            "local:observers.a",
            "hub:observers.b",
            "local:observers.b"
        ]
    );
}

#[test]
fn a_failing_run_is_reported_once_keeps_its_reads_and_the_drain_continues() {
    // R16.5, R16.10
    let _serial = serial();
    let vm = TestVm::new("failing");
    let x = vm.state("x", 1);
    let ran = Log::new();
    let first = vm.effect(with!(x, ran => move || {
        if x.get() > 1 {
            panic!("effect failed at {}", x.peek());
        }
        ran.push("first");
    }));
    let second = vm.effect(with!(x, ran => move || {
        x.get();
        ran.push("second");
    }));
    first.start().unwrap();
    second.start().unwrap();
    ran.take();

    x.set(2).unwrap();
    assert_eq!(ran.take(), ["second"]);
    assert_eq!(take_reports(), ["effect failed at 2"]);
    assert_eq!(frame_sources(&first), ["x"]);

    x.set(3).unwrap();
    assert_eq!(ran.take(), ["second"]);
    assert_eq!(take_reports(), ["effect failed at 3"]);
}
