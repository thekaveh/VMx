//! The threading of the reactive drain (phase 9, R18, R13.4): one thread at a
//! time holds the drain gate, another thread's call waits for it in the
//! wait-for graph, and a wait that would close a cycle is refused. Every wait
//! is bounded, so a regression fails instead of hanging the suite.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use super::support::{serial, take_library_gate, Log};
use crate::reactive::diagnostics::{set_diagnostics_scheduler, set_report_sink};
use crate::reactive::native::{library_operation_with, OperationKind};
use crate::reactive::reactions::{alive_effect_for_tests, ReactionOptions};
use crate::reactive::{activate, graph, lock, set_development_diagnostics, Computed, Node, State};
use crate::wait_for_graph::wait_registered_for_testing;
use crate::{
    walk, ComponentVm, CompositeVm, Message, MessageHub, NullDispatcher, RelayCommand,
    Subscription, TreeNodeRef, VirtualTimeScheduler,
};

const BOUND: Duration = Duration::from_secs(10);

/// Polls `condition` until it holds; fails after `BOUND`.
fn eventually(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + BOUND;
    while !condition() {
        assert!(Instant::now() < deadline, "{what} did not happen");
        thread::sleep(Duration::from_millis(1));
    }
}

/// Joins `handle`, failing instead of hanging.
fn join<T>(what: &str, handle: JoinHandle<T>) -> T {
    eventually(what, || handle.is_finished());
    handle.join().unwrap_or_else(|_| panic!("{what} panicked"))
}

/// A thread whose library operations take the gate.
fn spawn<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    thread::spawn(move || {
        take_library_gate(true);
        body()
    })
}

fn waits(thread: ThreadId) {
    eventually("the wait", || wait_registered_for_testing(thread));
}

/// A flag that a test sets once and every thread can wait for.
#[derive(Clone, Default)]
struct Latch(Arc<AtomicBool>);

impl Latch {
    fn open(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    fn wait(&self, what: &str) {
        eventually(what, || self.0.load(Ordering::SeqCst));
    }
}

/// An activated view-model with the states `a` and `c`, and `b = a + 1`.
#[derive(Clone)]
struct Sum {
    vm: ComponentVm,
    a: State<i32>,
    c: State<i32>,
    b: Computed<i32>,
}

impl Sum {
    fn new(name: &str, hub: &MessageHub) -> Self {
        let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
        let a = vm.reactive().observable("a", 0).unwrap();
        let c = vm.reactive().observable("c", 0).unwrap();
        let b = vm
            .reactive()
            .computed("b", with!(a => move || a.get() + 1))
            .unwrap();
        activate(&vm);
        Self { vm, a, c, b }
    }

    fn b_node(&self) -> &Arc<Node> {
        &self.b.0.node
    }
}

fn text(message: &Message) -> String {
    match message {
        Message::PropertyChanged(message) => {
            format!("{}.{}", message.sender_name, message.property_name)
        }
        Message::ConstructionStatusChanged(message) => {
            format!("{}:{:?}", message.sender_name, message.status)
        }
        Message::CollectionChanged(message) => format!("{}:items", message.sender_name),
        other => format!("{}:other", other.sender_name()),
    }
}

/// Appends each message of `hub` to `log`, with the thread that delivers it
/// in `threads`, and then calls `then`.
fn record(
    hub: &MessageHub,
    log: &Log,
    then: impl Fn(&str) + Send + Sync + 'static,
) -> Subscription {
    let log = log.clone();
    hub.subscribe(move |message| {
        let text = text(message);
        log.push(text.clone());
        then(&text);
    })
}

/// A call that blocks the drainer once, inside an observer.
#[derive(Clone, Default)]
struct Block(Arc<Mutex<Option<MessageHub>>>);

impl Block {
    /// Waits for the hub that the other thread holds.
    fn run(&self) {
        let hub = lock(&self.0).take();
        if let Some(hub) = hub {
            hub.send(Message::Custom {
                sender_id: 1,
                sender_name: "gate".into(),
                name: "x".into(),
            });
        }
    }
}

/// Runs `beside` on a thread whose wait for the gate would close a cycle: it
/// holds a transaction of a hub, and the drainer, which runs `write`, waits
/// for that hub in the observer that calls `block`. Returns the drainer.
fn beside_blocked_drainer(
    block: &Block,
    write: impl FnOnce() + Send + 'static,
    beside: impl FnOnce() + Send + 'static,
) -> ThreadId {
    let hub = MessageHub::new();
    *lock(&block.0) = Some(hub.clone());
    let holds = Latch::default();
    let (started, drainer) = mpsc::channel();
    let refused = spawn(with!(holds => move || {
        hub.batch(|| {
            holds.open();
            waits(drainer.recv_timeout(BOUND).unwrap());
            beside();
        });
    }));
    holds.wait("the hub transaction");
    let writer = spawn(write);
    let id = writer.thread().id();
    started.send(id).unwrap();
    join("the refused thread", refused);
    join("the drainer", writer);
    id
}

fn settle_requests() -> usize {
    graph().settle_requests
}

// ── Writes and scopes (R18.1, R18.2) ─────────────────────────────────────────

#[test]
fn r18_1_two_writers_no_overlapping_observers() {
    // R18.1, R18.5
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let running = Arc::new(AtomicBool::new(false));
    let overlaps = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(AtomicUsize::new(0));
    let _local =
        sum.vm
            .property_changed()
            .subscribe(with!(running, overlaps, seen => move |name| {
                if running.swap(true, Ordering::SeqCst) {
                    overlaps.fetch_add(1, Ordering::SeqCst);
                }
                if name == "b" {
                    seen.fetch_add(1, Ordering::SeqCst);
                    thread::yield_now();
                }
                running.store(false, Ordering::SeqCst);
            }));
    let before = sum.a.0.node.version();
    let writers = [1, 2].map(|first| {
        let a = sum.a.clone();
        spawn(move || {
            for step in 0..1_000 {
                a.set(first + 2 * step).unwrap();
            }
        })
    });
    for writer in writers {
        join("a writer", writer);
    }
    assert_eq!(overlaps.load(Ordering::SeqCst), 0);
    assert_eq!(seen.load(Ordering::SeqCst), 2_000);
    assert_eq!(sum.a.0.node.version(), before + 2_000);
    assert_eq!(sum.b.get(), sum.a.get() + 1);
}

#[test]
fn r18_2_refused_drain_wait_commits_and_returns() {
    // R18.2, R18.4, R18.5
    let _serial = serial();
    let hub = MessageHub::new();
    let sum = Sum::new("v", &hub);
    let log = Log::new();
    let threads = Arc::new(Mutex::new(Vec::new()));
    let block = Block::default();
    let _hub = record(
        &hub,
        &log,
        with!(log, block, threads => move |text| {
            lock(&threads).push(thread::current().id());
            if text == "v.b" && lock(&block.0).is_some() {
                block.run();
                log.push("the observer returns");
            }
        }),
    );
    let drainer = beside_blocked_drainer(
        &block,
        with!(sum => move || sum.a.set(1).unwrap()),
        with!(sum, log => move || {
            sum.a.set(5).unwrap();
            log.push("the write returned");
            // Before the drainer goes on, the write is committed for all.
            assert_eq!(join("a reader", spawn(with!(sum => move || sum.b.get()))), 6);
        }),
    );
    assert_eq!(
        log.take(),
        [
            "v.a",
            "v.b",
            "the write returned",
            "the observer returns",
            "v.a",
            "v.b"
        ]
    );
    assert!(lock(&threads).iter().all(|thread| *thread == drainer));
    assert_eq!(sum.b.get(), 6);
}

#[test]
fn r18_1_scope_holds_drain() {
    // R18.1, R7.2
    let _serial = serial();
    let hub = MessageHub::new();
    let sum = Sum::new("v", &hub);
    let log = Log::new();
    let _hub = record(
        &hub,
        &log,
        with!(log, sum => move |text| {
            if text == "v.b" {
                log.push(format!("b is {}", sum.b.get()));
            }
        }),
    );
    let writer = sum
        .vm
        .reactive()
        .change(|| {
            sum.a.set(1).unwrap();
            let writer = spawn(with!(sum => move || sum.a.set(2).unwrap()));
            waits(writer.thread().id());
            log.push("the scope exits");
            writer
        })
        .unwrap();
    join("the writer", writer);
    assert_eq!(
        log.take(),
        [
            "the scope exits",
            "v.a",
            "v.b",
            "b is 2",
            "v.a",
            "v.b",
            "b is 3"
        ]
    );
}

#[test]
fn r18_1_refused_scope_entry_runs_ungated() {
    // R18.2 for a change scope, R9.2
    let _serial = serial();
    let hub = MessageHub::new();
    let first = Sum::new("w", &hub);
    let sum = Sum::new("v", &hub);
    let log = Log::new();
    let block = Block::default();
    let _hub = record(&hub, &log, with!(block => move |_| block.run()));
    beside_blocked_drainer(
        &block,
        with!(first => move || {
            let scope = || {
                first.a.set(1).unwrap();
                first.c.set(1).unwrap();
            };
            first.vm.reactive().change(scope).unwrap();
        }),
        with!(sum, log => move || {
            let scope = || {
                sum.a.set(2).unwrap();
                assert_eq!(join("a reader", spawn(with!(sum => move || sum.b.get()))), 3);
                sum.vm.reactive().change(|| sum.a.set(4).unwrap()).unwrap();
                sum.c.set(3).unwrap();
                assert_eq!(settle_requests(), 0);
            };
            sum.vm.reactive().change(scope).unwrap();
            assert_eq!(settle_requests(), 1);
            log.push("the scope returned");
        }),
    );
    assert_eq!(
        log.take(),
        [
            "w.a",
            "the scope returned",
            "w.c",
            "w.b",
            "v.a",
            "v.c",
            "v.b"
        ]
    );
    assert_eq!(sum.b.get(), 5);
}

#[test]
fn a_write_during_an_evaluation_of_the_drainer_is_not_lost() {
    // R18.2: the function read the old value; the node is evaluated again
    let _serial = serial();
    let vm = ComponentVm::new("v");
    let n = vm.reactive().observable("n", 0).unwrap();
    let block = Block::default();
    let value = vm
        .reactive()
        .computed(
            "value",
            with!(n, block => move || {
                let value = n.get();
                if value == 1 {
                    block.run();
                }
                value
            }),
        )
        .unwrap();
    activate(&vm);
    beside_blocked_drainer(
        &block,
        with!(n => move || n.set(1).unwrap()),
        with!(n => move || n.set(7).unwrap()),
    );
    assert_eq!(value.get(), 7);
    let graph = graph();
    assert!(graph.epoch.is_none() && graph.gate_holder.is_none() && graph.queue.is_empty());
}

// ── Reads and user code (R18.3, R18.4) ───────────────────────────────────────

/// Runs `body` on another thread inside a scope of this one that wrote 5.
fn beside_open_scope(sum: &Sum, body: impl FnOnce() + Send + 'static) {
    let scope = || {
        sum.a.set(5).unwrap();
        join("the reader", spawn(body));
    };
    sum.vm.reactive().change(scope).unwrap();
}

#[test]
fn r18_4_foreign_read_stores_nothing() {
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let before = sum.b_node().version();
    let sources = super::support::sources(&sum.b.0);
    beside_open_scope(
        &sum,
        with!(sum, sources => move || {
            assert_eq!((sum.b.get(), sum.b.peek()), (6, 6));
            assert_eq!(super::super::typed::<i32>(&sum.b_node().current()), 1);
            assert_eq!(sum.b_node().version(), before);
            assert_eq!(super::support::sources(&sum.b.0), sources);
            assert!(!wait_registered_for_testing(thread::current().id()));
        }),
    );
    assert_eq!(sum.b.get(), 6);
    assert_eq!(sum.b_node().version(), before + 1);
}

#[test]
fn a_frame_on_another_thread_records_its_foreign_reads() {
    // R18.4, R10.3: the raise comes from the drainer
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let command = RelayCommand::builder()
        .can_execute(with!(sum => move || sum.b.get() > 5))
        .build();
    let raises = Arc::new(Mutex::new(Vec::new()));
    let _raises = command
        .can_execute_changed()
        .subscribe(with!(raises => move |_| {
            lock(&raises).push(thread::current().id());
        }));
    beside_open_scope(
        &sum,
        with!(command => move || assert!(command.can_execute())),
    );
    assert_eq!(*lock(&raises), [thread::current().id()]);
}

#[test]
fn two_threads_that_evaluate_one_predicate_keep_the_reads_of_both() {
    // R10.2, R18.7
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let (inside, done) = (Latch::default(), Latch::default());
    let slow = Arc::new(Mutex::new(None));
    let command = RelayCommand::builder()
        .can_execute(with!(sum, inside, done, slow => move || {
            if *lock(&slow) != Some(thread::current().id()) {
                return sum.c.get() == 0;
            }
            inside.open();
            done.wait("the other evaluation");
            sum.a.get() == 0
        }))
        .build();
    let raises = Arc::new(AtomicUsize::new(0));
    let _raises = command
        .can_execute_changed()
        .subscribe(with!(raises => move |_| {
            raises.fetch_add(1, Ordering::SeqCst);
        }));
    let first = spawn(with!(command, slow => move || {
        *lock(&slow) = Some(thread::current().id());
        command.can_execute()
    }));
    inside.wait("the first evaluation");
    assert!(command.can_execute());
    done.open();
    assert!(join("the first evaluation", first));
    sum.c.set(1).unwrap();
    assert_eq!(raises.load(Ordering::SeqCst), 1);
}

#[test]
fn r18_4_gate_free_read_memoizes() {
    // R3.9: a read takes the free gate
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let memo = sum
        .vm
        .reactive()
        .memo(with!(sum, calls => move |_: Option<&i32>| {
            calls.fetch_add(1, Ordering::SeqCst);
            sum.a.get() * 2
        }));
    sum.a.set(4).unwrap();
    assert_eq!((memo.get(), memo.get()), (8, 8));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(graph().gate_holder.is_none());
}

#[test]
fn r18_3_getter_wait_no_deadlock() {
    let _serial = serial();
    let vm = ComponentVm::new("v");
    let n = vm.reactive().observable("n", 0).unwrap();
    let other = vm.reactive().observable("other", 10).unwrap();
    let sum = vm
        .reactive()
        .memo(with!(n, other => move |_: Option<&i32>| n.get() + other.get()));
    let seen = Arc::new(AtomicUsize::new(0));
    let value = vm
        .reactive()
        .computed(
            "value",
            with!(n, other, seen => move || {
                let value = n.get();
                if value == 1 {
                    let read = with!(other, sum => move || other.get() + sum.get());
                    seen.store(join("the reader", spawn(read)) as usize, Ordering::SeqCst);
                }
                value
            }),
        )
        .unwrap();
    activate(&vm);
    let write = spawn(with!(n => move || n.set(1).unwrap()));
    join("the settle", write);
    assert_eq!(seen.load(Ordering::SeqCst), 21);
    assert_eq!(value.get(), 1);
}

// ── Sends and publications (R18.8) ───────────────────────────────────────────

#[test]
fn r18_8_foreign_send_follows_queued() {
    // R18.8, R9.8: first a wait that is accepted, then one that is refused
    let _serial = serial();
    let hub = MessageHub::new();
    let first = Sum::new("w", &hub);
    let sum = Sum::new("v", &hub);
    let log = Log::new();
    let block = Block::default();
    let sender = Arc::new(Mutex::new(None));
    let _hub = record(
        &hub,
        &log,
        with!(block, sender, sum => move |text| {
            block.run();
            if text == "w.a" && sum.a.peek() == 1 {
                let send = spawn(with!(sum => move || sum.vm.notify_property_changed("plain")));
                waits(send.thread().id());
                *lock(&sender) = Some(send);
            }
        }),
    );
    let write = |n: i32| {
        with!(first, sum => move || {
            let scope = || {
                first.a.set(n).unwrap();
                sum.a.set(n).unwrap();
            };
            first.vm.reactive().change(scope).unwrap();
        })
    };
    write(1)();
    let sent = lock(&sender).take().unwrap();
    join("the sender", sent);
    assert_eq!(log.take(), ["w.a", "v.a", "w.b", "v.b", "v.plain"]);

    beside_blocked_drainer(
        &block,
        write(2),
        with!(sum, first, log => move || {
            sum.vm.notify_property_changed("plain");
            // A write that is not settled yet comes before the next send.
            first.c.set(9).unwrap();
            first.vm.notify_property_changed("plain");
            log.push("the sends returned");
        }),
    );
    assert_eq!(
        log.take(),
        [
            "w.a",
            "the sends returned",
            "v.a",
            "w.b",
            "v.b",
            "v.plain",
            "w.c",
            "w.plain"
        ]
    );
}

#[test]
fn a_refused_send_with_nothing_queued_is_made_at_once() {
    // R18.8
    let _serial = serial();
    let first = Sum::new("w", &MessageHub::new());
    let hub = MessageHub::new();
    let sum = Sum::new("v", &hub);
    let log = Log::new();
    let _hub = record(&hub, &log, |_| {});
    let block = Block::default();
    let _first = first
        .vm
        .hub()
        .subscribe(with!(block => move |_| block.run()));
    beside_blocked_drainer(
        &block,
        with!(first => move || first.a.set(1).unwrap()),
        with!(sum, log => move || {
            sum.vm.notify_property_changed("plain");
            assert_eq!(log.take(), ["v.plain"]);
        }),
    );
}

#[test]
fn a_container_mutation_waits_for_an_open_scope_and_its_message_comes_first() {
    // R18.8, R15.2
    let _serial = serial();
    let hub = MessageHub::new();
    let list = CompositeVm::with_services("list", hub.clone(), NullDispatcher::new());
    let sum = Sum::new("v", &hub);
    let count = sum
        .vm
        .reactive()
        .computed("count", with!(list => move || list.len()))
        .unwrap();
    let log = Log::new();
    let _hub = record(&hub, &log, |_| {});
    let add = || {
        let child = ComponentVm::new("child");
        let add = spawn(with!(list => move || list.add(child).unwrap()));
        waits(add.thread().id());
        assert_eq!(list.len(), 0);
        log.push("the scope exits");
        add
    };
    let add = sum.vm.reactive().change(add).unwrap();
    join("the add", add);
    let messages = log.take();
    assert_eq!(
        messages.first().map(String::as_str),
        Some("the scope exits")
    );
    assert_eq!(messages.last().map(String::as_str), Some("v.count"));
    assert!(messages.contains(&"list:items".to_string()), "{messages:?}");
    assert_eq!(count.get(), 1);
}

#[test]
fn r18_switch_off_publication_takes_no_gate() {
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let publish = || {
        let publish = spawn(|| {
            library_operation_with(OperationKind::Publication, false, || {
                !wait_registered_for_testing(thread::current().id())
            })
        });
        assert!(join("the publication", publish));
    };
    sum.vm.reactive().change(publish).unwrap();
}

// ── Frames (R18.7) ───────────────────────────────────────────────────────────

#[test]
fn r18_7_callout_clears_frame() {
    // R18.7, R5.8
    let _serial = serial();
    let hub = MessageHub::new();
    let sum = Sum::new("v", &hub);
    let reads = Arc::new(AtomicUsize::new(0));
    let _hub = hub.subscribe(with!(sum, reads => move |_| {
        let _ = sum.c.get();
        reads.fetch_add(1, Ordering::SeqCst);
    }));
    let runs = Arc::new(AtomicUsize::new(0));
    sum.vm
        .reactive()
        .effect(with!(sum, runs, hub => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            let _ = sum.a.get();
            hub.send(Message::Custom {
                sender_id: 1,
                sender_name: "test".into(),
                name: "inline".into(),
            });
            None
        }))
        .detach();
    sum.vm.construct().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(reads.load(Ordering::SeqCst) > 0);
    sum.c.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    sum.a.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

// ── Activation and reactions (R4.1, R12.3, R18.5) ────────────────────────────

#[test]
fn a_refused_activation_takes_its_baselines_on_the_drainer() {
    // R18.2, R18.5: silent, unless a write came before the baseline
    let _serial = serial();
    let hub = MessageHub::new();
    let first = Sum::new("w", &hub);
    let log = Log::new();
    let block = Block::default();
    let _hub = record(&hub, &log, with!(block => move |_| block.run()));
    let late = |name: &str| {
        let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
        let n = vm.reactive().observable("n", 0).unwrap();
        let read = with!(n => move || n.get());
        let twice = vm.reactive().computed("twice", read).unwrap();
        (vm, n, twice)
    };
    let quiet = late("quiet");
    let written = late("written");
    beside_blocked_drainer(
        &block,
        with!(first => move || first.a.set(1).unwrap()),
        with!(quiet => move || {
            activate(&quiet.0);
            assert_eq!(quiet.2.get(), 0);
        }),
    );
    assert_eq!(log.take(), ["w.a", "w.b"]);
    beside_blocked_drainer(
        &block,
        with!(first => move || first.a.set(2).unwrap()),
        with!(written => move || {
            activate(&written.0);
            assert_eq!(written.2.get(), 0);
            written.1.set(3).unwrap();
        }),
    );
    let mut announced = log.take();
    announced.retain(|name| name.starts_with("written"));
    announced.sort();
    assert_eq!(announced, ["written.n", "written.twice"]);
    assert_eq!(written.2.get(), 3);
}

/// An effect of `sum` that logs each run and each cleanup.
fn logged_effect(
    sum: &Sum,
    log: &Log,
    inside: impl Fn(i32) + Send + 'static,
) -> crate::reactive::reactions::ReactionHandle {
    sum.vm.reactive().effect(with!(sum, log => move || {
        let run = sum.a.get();
        inside(run);
        log.push(format!("run {run} ends"));
        let log = log.clone();
        Some(Box::new(move || log.push(format!("cleanup {run}"))))
    }))
}

#[test]
fn a_stop_waits_for_the_run_of_another_thread() {
    // R18.5, R12.3
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let log = Log::new();
    let inside = Latch::default();
    let (started, stopper) = mpsc::channel();
    let handle = logged_effect(
        &sum,
        &log,
        with!(inside => move |run| {
            if run == 1 {
                inside.open();
                waits(stopper.recv_timeout(BOUND).unwrap());
            }
        }),
    );
    sum.vm.construct().unwrap();
    let writer = spawn(with!(sum => move || sum.a.set(1).unwrap()));
    inside.wait("the second run");
    let stop = spawn(move || drop(handle));
    started.send(stop.thread().id()).unwrap();
    join("the removal", stop);
    join("the writer", writer);
    assert_eq!(
        log.take(),
        ["run 0 ends", "cleanup 0", "run 1 ends", "cleanup 1"]
    );
    sum.a.set(2).unwrap();
    assert_eq!(log.take(), [""; 0]);
}

#[test]
fn a_refused_stop_during_a_run_leaves_its_cleanup_to_the_run() {
    // R18.2, R12.3
    let _serial = serial();
    let sum = Sum::new("v", &MessageHub::new());
    let log = Log::new();
    let block = Block::default();
    let handle = logged_effect(
        &sum,
        &log,
        with!(block => move |run| if run == 1 { block.run() }),
    );
    sum.vm.construct().unwrap();
    beside_blocked_drainer(
        &block,
        with!(sum => move || sum.a.set(1).unwrap()),
        with!(log => move || {
            drop(handle);
            log.push("the removal returned");
        }),
    );
    assert_eq!(
        log.take(),
        [
            "run 0 ends",
            "cleanup 0",
            "the removal returned",
            "run 1 ends",
            "cleanup 1"
        ]
    );
}

// ── Members (R18.9) ──────────────────────────────────────────────────────────

#[test]
fn r18_9_member_list_consistent() {
    // R18.9, R11.5
    let _serial = serial();
    for _ in 0..200 {
        let owner = ComponentVm::new("owner");
        let members = ["m0", "m1", "m2", "m3"].map(ComponentVm::new);
        for member in &members {
            owner.reactive().member(member).unwrap();
        }
        let disposed = members[1].clone();
        let dispose = spawn(move || disposed.dispose().unwrap());
        for _ in 0..4 {
            let walked: Vec<usize> = walk(&owner).unwrap().iter().map(TreeNodeRef::id).collect();
            let mut expected = vec![owner.id()];
            expected.extend(members.iter().map(ComponentVm::id));
            if walked.len() == 4 {
                expected.remove(2);
            }
            assert_eq!(walked, expected);
        }
        join("the disposal", dispose);
        assert_eq!(walk(&owner).unwrap().len(), 4);
    }
}

// ── The foreign dispose (R13.4) and the status publications ──────────────────

/// Constructs `vm` on a thread whose hook waits for `release`.
fn blocked_construct(vm: &ComponentVm, log: &Log, release: &Latch) -> JoinHandle<()> {
    let inside = Latch::default();
    vm.on_construct(with!(inside, release, log => move || {
        inside.open();
        release.wait("the release of the hook");
        log.push("the hook returns");
        Ok(())
    }));
    let construct = spawn(with!(vm => move || {
        let _superseded = vm.construct();
    }));
    inside.wait("the hook");
    construct
}

#[test]
fn r13_4_foreign_dispose_order() {
    // R13.4, R13.3
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("v", hub.clone(), NullDispatcher::new());
    let reactive = vm.reactive();
    let a = reactive.observable("a", 0).unwrap();
    let s = reactive.observable("s", 0).unwrap();
    let _b = reactive
        .computed("b", with!(a => move || a.get() + 1))
        .unwrap();
    let _c = reactive
        .computed("c", with!(a => move || a.get() + 2))
        .unwrap();
    let member = ComponentVm::with_services("m", hub.clone(), NullDispatcher::new());
    reactive.member(&member).unwrap();
    let log = Log::new();
    reactive
        .reaction(
            with!(s => move || s.get()),
            with!(log => move |_: &i32, _: &i32| log.push("alive")),
            ReactionOptions {
                alive: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    vm.on_dispose(with!(log => move || {
        log.push("on_dispose");
        Ok(())
    }));
    let release = Latch::default();
    let construct = blocked_construct(&vm, &log, &release);
    // The VM-local names: a hub queues what its own observer sends.
    let status = |vm: &ComponentVm, log: &Log| {
        if vm.status() == crate::ConstructionStatus::Disposed {
            log.push(format!("{}:Disposed", vm.name()));
        }
    };
    let on_name = with!(vm, log => move |name: &str| match name {
        "b" => vm.dispose().unwrap(),
        "c" => {
            log.push("c");
            s.set(1).unwrap();
        }
        "status" => status(&vm, &log),
        _ => {}
    });
    let _local = vm.property_changed().subscribe(on_name);
    let on_member = with!(member, log => move |name: &str| {
        if name == "status" {
            status(&member, &log);
        }
    });
    let _member = member.property_changed().subscribe(on_member);
    let write = spawn(with!(a => move || a.set(1).unwrap()));
    waits(write.thread().id());
    release.open();
    join("the disposal", write);
    join("the construct", construct);
    assert_eq!(
        log.take(),
        [
            "c",
            "v:Disposed",
            "the hook returns",
            "m:Disposed",
            "on_dispose"
        ]
    );
}

#[test]
fn r13_4_hook_completes_during_teardown() {
    // R13.4: no status commits once step 1 ran
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("v", hub.clone(), NullDispatcher::new());
    let log = Log::new();
    let _hub = record(&hub, &log, |_| {});
    let release = Latch::default();
    let ended = Latch::default();
    alive_effect_for_tests(
        &vm.reactive(),
        with!(log, release, ended => move || {
            let (log, release, ended) = (log.clone(), release.clone(), ended.clone());
            Some(Box::new(move || {
                log.push("the cleanup");
                release.open();
                ended.wait("the end of the construct");
            }))
        }),
    )
    .detach();
    let construct = blocked_construct(&vm, &log, &release);
    let watch = spawn(with!(ended => move || {
        join("the construct", construct);
        ended.open();
    }));
    vm.dispose().unwrap();
    join("the watch", watch);
    assert_eq!(
        log.take(),
        [
            "v:Constructing",
            "the cleanup",
            "the hook returns",
            "v:Disposed"
        ]
    );
}

/// A blocked drainer with an announcement of `v` in its queue, and `beside`
/// on the refused thread; returns the log.
fn with_queued_announcement(
    log: &Log,
    hub: &MessageHub,
    vm: &ComponentVm,
    beside: impl FnOnce() + Send + 'static,
) {
    let first = Sum::new("w", hub);
    let x = vm.reactive().observable("x", 0).unwrap();
    let block = Block::default();
    let _hub = record(hub, log, with!(block => move |_| block.run()));
    let write = move || {
        let scope = || {
            first.a.set(1).unwrap();
            x.set(1).unwrap();
        };
        first.vm.reactive().change(scope).unwrap();
    };
    beside_blocked_drainer(&block, write, beside);
}

#[test]
fn a_refused_dispose_publishes_disposed_behind_the_queued_announcements() {
    // R13.4, R18.8
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("v", hub.clone(), NullDispatcher::new());
    let member = ComponentVm::with_services("m", hub.clone(), NullDispatcher::new());
    vm.reactive().member(&member).unwrap();
    let log = Log::new();
    vm.on_dispose(with!(log => move || {
        log.push("on_dispose");
        Ok(())
    }));
    let release = Latch::default();
    let construct = blocked_construct(&vm, &log, &release);
    with_queued_announcement(
        &log,
        &hub,
        &vm,
        with!(vm, log => move || {
            vm.dispose().unwrap();
            log.push("dispose returned");
        }),
    );
    // The drainer left the members to the hook, for which it did not wait.
    let messages = log.take();
    let position = |name: &str| messages.iter().position(|message| message == name);
    assert!(
        position("dispose returned") < position("v.x"),
        "{messages:?}"
    );
    assert!(position("v.x") < position("v:Disposed"), "{messages:?}");
    assert_eq!(position("on_dispose"), None);
    release.open();
    join("the construct", construct);
    let _hub = &hub;
    assert_eq!(log.take(), ["the hook returns", "on_dispose"]);
    assert_eq!(member.status(), crate::ConstructionStatus::Disposed);
}

#[test]
fn a_refused_construct_publishes_behind_the_queued_announcements() {
    // R18.8
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("v", hub.clone(), NullDispatcher::new());
    let other = ComponentVm::with_services("late", hub.clone(), NullDispatcher::new());
    let late = (other.reactive().observable("n", 0).unwrap(), other);
    let log = Log::new();
    with_queued_announcement(
        &log,
        &hub,
        &vm,
        with!(vm, log, late => move || {
            vm.construct().unwrap();
            assert_eq!(vm.status(), crate::ConstructionStatus::Constructed);
            // A write that is not settled yet comes before the next status.
            late.0.set(1).unwrap();
            late.1.construct().unwrap();
            log.push("construct returned");
        }),
    );
    let mut messages = log.take();
    messages.retain(|message| !message.starts_with("w."));
    let of = |name: &str| -> Vec<&str> {
        let messages = messages.iter().map(String::as_str);
        messages
            .filter(|message| message.starts_with(name))
            .collect()
    };
    assert_eq!(messages[0], "construct returned");
    assert_eq!(of("v."), ["v.x"]);
    assert_eq!(of("v"), ["v.x", "v:Constructing", "v:Constructed"]);
    assert_eq!(
        of("late"),
        ["late.n", "late:Constructing", "late:Constructed"]
    );
}

// ── Diagnostics (R19.12) ─────────────────────────────────────────────────────

#[test]
fn r19_12_scheduled_check_waits_for_drain() {
    // R19.12, R18.1
    let _serial = serial();
    let scheduler = VirtualTimeScheduler::new();
    set_diagnostics_scheduler(Some(Arc::new(scheduler.clone())));
    set_development_diagnostics(Some(true));
    let log = Log::new();
    set_report_sink(Some(Box::new(
        with!(log => move |message: &str| log.push(message)),
    )));
    let vm = ComponentVm::new("v");
    let plain = Arc::new(AtomicUsize::new(0));
    let value = vm
        .reactive()
        .computed(
            "value",
            with!(plain => move || plain.load(Ordering::SeqCst)),
        )
        .unwrap();
    activate(&vm);
    assert_eq!(value.get(), 0);
    plain.store(1, Ordering::SeqCst);
    let scope = || {
        let check = spawn(move || {
            scheduler.advance_by(Duration::ZERO);
        });
        waits(check.thread().id());
        log.push("the scope exits");
        check
    };
    let check = vm.reactive().change(scope).unwrap();
    join("the later task", check);
    assert_eq!(
        log.take(),
        [
            "the scope exits",
            "ComponentVm.value changed without a tracked dependency"
        ]
    );
}
