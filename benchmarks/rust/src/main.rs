//! VMx Rust benchmark harness.
//!
//! Method and report format: `docs/content/performance-methodology.md`. Run
//! from the repository root:
//!
//! ```text
//! cargo run --release --locked --manifest-path benchmarks/rust/Cargo.toml -- --out report.json
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vmx::{
    ComponentVm, CompositeVm, DerivedProperty, HierarchicalVm, Message, MessageHub,
    MissingParentPolicy, NullDispatcher, ObservableList, PropertyChangedMessage,
    SubscribeValueOptions, ValueStream,
};

/// Counts live heap bytes so the lifecycle probe can measure retained memory
/// without an external allocator crate.
struct CountingAllocator;

static LIVE_BYTES: AtomicIsize = AtomicIsize::new(0);

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            LIVE_BYTES.fetch_add(layout.size() as isize, Ordering::Relaxed);
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        unsafe { System.dealloc(pointer, layout) };
        LIVE_BYTES.fetch_sub(layout.size() as isize, Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

struct Options {
    out: Option<String>,
    rounds: usize,
    warmup: usize,
    seed: u64,
    only: Option<String>,
    quick: bool,
}

fn parse_options() -> Options {
    let mut options = Options {
        out: None,
        rounds: 9,
        warmup: 2,
        seed: 1,
        only: None,
        quick: false,
    };
    let mut arguments = std::env::args().skip(1);
    while let Some(flag) = arguments.next() {
        let mut value = || arguments.next().expect("missing flag value");
        match flag.as_str() {
            "--out" => options.out = Some(value()),
            "--rounds" => options.rounds = value().parse().expect("--rounds"),
            "--warmup" => options.warmup = value().parse().expect("--warmup"),
            "--seed" => options.seed = value().parse().expect("--seed"),
            "--only" => options.only = Some(value()),
            "--quick" => options.quick = true,
            other => panic!("unknown argument {other}"),
        }
    }
    if options.quick {
        options.rounds = 3;
        options.warmup = 1;
    }
    options
}

/// `VMX_BENCH_SLOWDOWN="case-id=iterations"` adds a fixed spin per operation
/// to one case, to show that the comparison flags a known regression. Case
/// ids contain `=` themselves, so the count follows the last one.
fn slowdown() -> BTreeMap<String, u64> {
    std::env::var("VMX_BENCH_SLOWDOWN")
        .unwrap_or_default()
        .split(',')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let parsed = entry
                .rsplit_once('=')
                .filter(|(id, _)| !id.is_empty())
                .and_then(|(id, iterations)| Some((id.to_string(), iterations.parse().ok()?)));
            parsed.unwrap_or_else(|| {
                panic!("VMX_BENCH_SLOWDOWN entry {entry:?} is not case-id=iterations")
            })
        })
        .collect()
}

static SINK: AtomicU64 = AtomicU64::new(0);

fn spin(iterations: u64) {
    let mut total = 0u64;
    for index in 0..iterations {
        total = std::hint::black_box((total + index) % 1_000_003);
    }
    SINK.fetch_add(total, Ordering::Relaxed);
}

struct Case {
    id: String,
    params: Vec<(&'static str, String)>,
    ops: u64,
    work: Work,
    samples: Vec<f64>,
}

/// One measured round of a prepared case. `timed` is the only work the harness
/// times. It returns what must stay alive until the clock stops, and the
/// harness drops that after timing. `release` then frees the round's state.
struct Round {
    timed: Box<dyn FnOnce() -> Box<dyn Any>>,
    release: Box<dyn FnOnce()>,
}

/// How a case is timed. `Whole` times everything its closure does, setup and
/// teardown included. `Prepared` builds the state of a round before the clock
/// starts, and times only `Round::timed`.
enum Work {
    Whole(Box<dyn Fn(u64)>),
    Prepared(Box<dyn Fn(u64) -> Round>),
}

fn whole(run: impl Fn(u64) + 'static) -> Work {
    Work::Whole(Box::new(run))
}

fn prepared(prepare: impl Fn(u64) -> Round + 'static) -> Work {
    Work::Prepared(Box::new(prepare))
}

/// Times one round of a case. Returns the elapsed time of the measured work.
fn time_round(work: &Work, spin_iterations: u64) -> Duration {
    match work {
        Work::Whole(run) => {
            let start = Instant::now();
            run(spin_iterations);
            start.elapsed()
        }
        Work::Prepared(prepare) => {
            let Round { timed, release } = prepare(spin_iterations);
            let start = Instant::now();
            let kept = timed();
            let elapsed = start.elapsed();
            drop(kept);
            release();
            elapsed
        }
    }
}

fn message() -> Message {
    Message::PropertyChanged(PropertyChangedMessage {
        sender_id: 1,
        sender_name: "bench".into(),
        property_name: "value".into(),
    })
}

fn send_case(subscribers: usize, messages: u64) -> Case {
    Case {
        id: format!("hub.send/subscribers={subscribers}"),
        params: vec![
            ("subscribers", subscribers.to_string()),
            ("messages", messages.to_string()),
        ],
        ops: messages,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let _subscriptions: Vec<_> = (0..subscribers).map(|_| hub.subscribe(|_| {})).collect();
            let message = message();
            for _ in 0..messages {
                hub.send(message.clone());
                spin(spin_iterations);
            }
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

fn observer_case(mode: &'static str, messages: u64) -> Case {
    Case {
        id: format!("hub.observer/{mode}"),
        params: vec![
            ("mode", mode.to_string()),
            ("messages", messages.to_string()),
        ],
        ops: messages,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let recorder = (mode == "recorder").then(|| hub.record(1024));
            let message = message();
            for _ in 0..messages {
                hub.send(message.clone());
                spin(spin_iterations);
            }
            drop(recorder);
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

fn batch_case(batch_size: u64, messages: u64) -> Case {
    let batches = (messages / batch_size).max(1);
    Case {
        id: format!("hub.batch/size={batch_size}"),
        params: vec![
            ("batch_size", batch_size.to_string()),
            ("batches", batches.to_string()),
            ("subscribers", "1".into()),
        ],
        ops: batches * batch_size,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let _subscription = hub.subscribe(|_| {});
            let message = message();
            for _ in 0..batches {
                hub.batch(|| {
                    for _ in 0..batch_size {
                        hub.send(message.clone());
                        spin(spin_iterations);
                    }
                });
            }
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

/// One property change from one of `senders` senders, each with one `value`
/// subscription made by `subscribe_value`. The sender-keyed route hands each send
/// to its sender's subscriber alone (spec/03 §3.7); the filter path runs every
/// subscriber's predicate.
fn filtered_case(senders: usize, messages: u64) -> Case {
    Case {
        id: format!("hub.filtered/senders={senders}"),
        params: vec![
            ("senders", senders.to_string()),
            ("messages", messages.to_string()),
        ],
        ops: messages,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let _subscriptions: Vec<_> = (1..=senders)
                .map(|sender_id| {
                    hub.subscribe_value(
                        sender_id,
                        || 0u64,
                        |_, _| {},
                        SubscribeValueOptions::default(),
                    )
                })
                .collect();
            let message = Message::PropertyChanged(PropertyChangedMessage {
                sender_id: senders / 2 + 1,
                sender_name: "bench".into(),
                property_name: "value".into(),
            });
            for _ in 0..messages {
                hub.send(message.clone());
                spin(spin_iterations);
            }
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

fn property_case(assignments: u64, seed: u64) -> Case {
    Case {
        id: "property.set".into(),
        params: vec![
            ("assignments", assignments.to_string()),
            ("subscribers", "1".into()),
        ],
        ops: assignments,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let _subscription = hub.subscribe(|_| {});
            let vm = ComponentVm::with_model("bench", 0u64, hub.clone(), NullDispatcher::new());
            let mut state = seed;
            for index in 0..assignments {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                vm.set_model(index * 2 + (state >> 63) + 1);
                spin(spin_iterations);
            }
            let _ = vm.dispose();
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

/// The `property.set` assignment loop with 1,000 idle component view-models
/// on the same hub (#1608). Setup builds them untimed, so the timed work is the
/// assignments and the idle view-models are the only difference from
/// `property_case`.
fn property_idle_case(assignments: u64, seed: u64) -> Case {
    const IDLE_COMPONENTS: u64 = 1_000;
    Case {
        id: "property.set/idle_components=1000".into(),
        params: vec![
            ("assignments", assignments.to_string()),
            ("subscribers", "1".into()),
            ("idle_components", IDLE_COMPONENTS.to_string()),
        ],
        ops: assignments,
        work: prepared(move |spin_iterations| {
            let hub = MessageHub::new();
            let subscription = hub.subscribe(|_| {});
            let idle: Rc<Vec<ComponentVm<u64>>> = Rc::new(
                (0..IDLE_COMPONENTS)
                    .map(|index| {
                        ComponentVm::with_model(
                            format!("idle{index}"),
                            0u64,
                            hub.clone(),
                            NullDispatcher::new(),
                        )
                    })
                    .collect(),
            );
            let vm = ComponentVm::with_model("bench", 0u64, hub.clone(), NullDispatcher::new());
            let timed_vm = vm.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    let mut state = seed;
                    for index in 0..assignments {
                        state = state
                            .wrapping_mul(6364136223846793005)
                            .wrapping_add(1442695040888963407);
                        timed_vm.set_model(index * 2 + (state >> 63) + 1);
                        spin(spin_iterations);
                    }
                    Box::new(())
                }),
                release: Box::new(move || {
                    vm.dispose().expect("dispose");
                    for component in idle.iter() {
                        component.dispose().expect("dispose");
                    }
                    drop(subscription);
                    hub.dispose();
                }),
            }
        }),
        samples: Vec::new(),
    }
}

fn collection_case(operation: &'static str, length: u64, total_ops: u64) -> Case {
    let repetitions = (total_ops / length).max(1);
    Case {
        id: format!("collection.{operation}/size={length}"),
        params: vec![
            ("operation", operation.to_string()),
            ("size", length.to_string()),
            ("repetitions", repetitions.to_string()),
        ],
        ops: repetitions * length,
        work: whole(move |spin_iterations| {
            for _ in 0..repetitions {
                let hub = MessageHub::new();
                let list = ObservableList::with_hub(1, hub.clone());
                for index in 0..length {
                    if operation == "push" {
                        list.push(index);
                    } else {
                        list.insert(0, index).expect("insert at front");
                    }
                    spin(spin_iterations);
                }
                hub.dispose();
            }
        }),
        samples: Vec::new(),
    }
}

fn lifecycle_case(cycles: u64) -> Case {
    Case {
        id: "lifecycle.construct_dispose".into(),
        params: vec![("cycles", cycles.to_string())],
        ops: cycles,
        work: whole(move |spin_iterations| {
            let hub = MessageHub::new();
            let _subscription = hub.subscribe(|_| {});
            for cycle in 0..cycles {
                let vm =
                    ComponentVm::with_model("cycle", cycle, hub.clone(), NullDispatcher::new());
                vm.construct().expect("construct");
                vm.dispose().expect("dispose");
                spin(spin_iterations);
            }
            hub.dispose();
        }),
        samples: Vec::new(),
    }
}

/// A burst of model assignments. Each batch assigns a new model to every one of
/// 1,000 view-models inside one `hub.batch`. Values come from a running counter,
/// so each assignment changes the model. Setup builds the view-models untimed.
fn view_model_batch_case(subscribers: usize, batches: u64) -> Case {
    const VIEW_MODELS: u64 = 1_000;
    Case {
        id: format!("vm.batch_set/subscribers={subscribers}"),
        params: vec![
            ("view_models", VIEW_MODELS.to_string()),
            ("batches", batches.to_string()),
            ("subscribers", subscribers.to_string()),
        ],
        ops: VIEW_MODELS * batches,
        work: prepared(move |spin_iterations| {
            let hub = MessageHub::new();
            let subscriptions: Vec<_> = (0..subscribers).map(|_| hub.subscribe(|_| {})).collect();
            let vms: Rc<Vec<ComponentVm<u64>>> = Rc::new(
                (0..VIEW_MODELS)
                    .map(|index| {
                        ComponentVm::with_model(
                            format!("vm{index}"),
                            0u64,
                            hub.clone(),
                            NullDispatcher::new(),
                        )
                    })
                    .collect(),
            );
            let timed_vms = Rc::clone(&vms);
            let timed_hub = hub.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for batch in 0..batches {
                        timed_hub.batch(|| {
                            for index in 0..VIEW_MODELS {
                                timed_vms[index as usize]
                                    .set_model(batch * VIEW_MODELS + index + 1);
                                spin(spin_iterations);
                            }
                        });
                    }
                    Box::new(())
                }),
                release: Box::new(move || {
                    for vm in vms.iter() {
                        vm.dispose().expect("dispose");
                    }
                    drop(subscriptions);
                    hub.dispose();
                }),
            }
        }),
        samples: Vec::new(),
    }
}

/// Key of the root in the hierarchy cases. No node uses it.
const ROOT_KEY: u64 = u64::MAX;

/// Parent key of node `key` in chains of `depth` nodes. `None` is the root: the
/// first key of each chain is a direct child of the root.
fn chain_parent_key(key: u64, depth: u64) -> Option<u64> {
    (!key.is_multiple_of(depth)).then(|| key - 1)
}

/// Builds `nodes` lazy nodes beneath a root with `add_child`, then constructs
/// every node in build order and disposes every node in reverse. Construct on a
/// lazy node builds no child and dispose does not cascade (spec/18 section 3).
/// The root is built, constructed and disposed too. `ops` counts the nodes
/// beneath it.
fn hierarchical_build_case(nodes: u64, chains: u64) -> Case {
    let depth = nodes / chains;
    Case {
        id: format!("hierarchical.build/nodes={nodes}"),
        params: vec![
            ("nodes", nodes.to_string()),
            ("chains", chains.to_string()),
            ("depth", depth.to_string()),
        ],
        ops: nodes,
        work: prepared(move |spin_iterations| {
            let hub = MessageHub::new();
            let timed_hub = hub.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    let node = |name: String, key: u64| {
                        HierarchicalVm::with_children_factory(
                            name,
                            key,
                            |_| Vec::new(),
                            false,
                            timed_hub.clone(),
                        )
                    };
                    let root = node("root".into(), ROOT_KEY);
                    let mut built = vec![root.clone()];
                    for key in 0..nodes {
                        let parent = match chain_parent_key(key, depth) {
                            None => root.clone(),
                            Some(parent_key) => built[parent_key as usize + 1].clone(),
                        };
                        let child = node(format!("n{key}"), key);
                        parent.add_child(child.clone()).expect("add_child");
                        built.push(child);
                        spin(spin_iterations);
                    }
                    for vm in &built {
                        vm.construct().expect("construct");
                    }
                    for vm in built.iter().rev() {
                        vm.dispose().expect("dispose");
                    }
                    Box::new(built)
                }),
                release: Box::new(move || hub.dispose()),
            }
        }),
        samples: Vec::new(),
    }
}

/// One batch attach of `nodes` detached nodes beneath a root (spec/18 section 6).
/// `parents_first` lists each parent before its children; `children_first`
/// reverses that list. Setup builds the nodes, and the timed run is one
/// `attach_many`.
fn hierarchical_attach_many_case(order: &'static str, nodes: u64, chains: u64) -> Case {
    let depth = nodes / chains;
    Case {
        id: format!("hierarchical.attach_many/order={order}"),
        params: vec![
            ("nodes", nodes.to_string()),
            ("chains", chains.to_string()),
            ("depth", depth.to_string()),
            ("order", order.to_string()),
        ],
        ops: nodes,
        work: prepared(move |spin_iterations| {
            let hub = MessageHub::new();
            let node = |name: String, key: u64| {
                HierarchicalVm::with_children_factory(name, key, |_| Vec::new(), false, hub.clone())
            };
            let root = node("root".into(), ROOT_KEY);
            let detached: Vec<_> = (0..nodes).map(|key| node(format!("n{key}"), key)).collect();
            let mut items = detached.clone();
            if order == "children_first" {
                items.reverse();
            }
            let timed_root = root.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    let result = timed_root.attach_many(
                        items,
                        |item| Ok(item.model()),
                        |item| Ok(chain_parent_key(item.model(), depth)),
                        MissingParentPolicy::Park,
                    );
                    assert_eq!(result.added.len(), nodes as usize, "every node attaches");
                    assert!(result.rejections.is_empty(), "no node is rejected");
                    for _ in 0..nodes {
                        spin(spin_iterations);
                    }
                    Box::new(result)
                }),
                release: Box::new(move || {
                    for item in &detached {
                        item.dispose().expect("dispose");
                    }
                    root.dispose().expect("dispose");
                    hub.dispose();
                }),
            }
        }),
        samples: Vec::new(),
    }
}

/// The state of one composite round: a hub with one subscriber, a constructed
/// composite `army` on it, and `children` constructed components, each on its
/// own hub. `add_all` adds the children before the clock starts.
struct Army {
    hub: MessageHub,
    subscription: vmx::Subscription,
    army: CompositeVm<ComponentVm<u64>>,
    children: Rc<Vec<ComponentVm<u64>>>,
    child_hubs: Vec<MessageHub>,
}

impl Army {
    fn new(children: usize, add_all: bool) -> Self {
        let hub = MessageHub::new();
        let subscription = hub.subscribe(|_| {});
        let army = CompositeVm::with_services("army", hub.clone(), NullDispatcher::new());
        army.construct().expect("construct");
        let child_hubs: Vec<MessageHub> = (0..children).map(|_| MessageHub::new()).collect();
        let children: Rc<Vec<ComponentVm<u64>>> = Rc::new(
            child_hubs
                .iter()
                .enumerate()
                .map(|(index, child_hub)| {
                    let child = ComponentVm::with_model(
                        format!("unit{index}"),
                        index as u64,
                        child_hub.clone(),
                        NullDispatcher::new(),
                    );
                    child.construct().expect("construct");
                    child
                })
                .collect(),
        );
        if add_all {
            for child in children.iter() {
                army.add(child.clone()).expect("add");
            }
        }
        Self {
            hub,
            subscription,
            army,
            children,
            child_hubs,
        }
    }

    /// Disposes the composite, then the children (a second dispose is a
    /// no-op), their hubs, the subscription and the hub.
    fn release(self) {
        self.army.dispose().expect("dispose");
        for child in self.children.iter() {
            child.dispose().expect("dispose");
        }
        for child_hub in &self.child_hubs {
            child_hub.dispose();
        }
        drop(self.subscription);
        self.hub.dispose();
    }
}

/// Adds `children` constructed components, in order, to a constructed
/// composite. The size is not scaled by `--quick`.
fn composite_add_case(children: usize) -> Case {
    Case {
        id: format!("composite.add/children={children}"),
        params: vec![
            ("children", children.to_string()),
            ("subscribers", "1".into()),
        ],
        ops: children as u64,
        work: prepared(move |spin_iterations| {
            let army = Army::new(children, false);
            let timed_army = army.army.clone();
            let timed_children = Rc::clone(&army.children);
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for child in timed_children.iter() {
                        timed_army.add(child.clone()).expect("add");
                        spin(spin_iterations);
                    }
                    Box::new(())
                }),
                release: Box::new(move || army.release()),
            }
        }),
        samples: Vec::new(),
    }
}

/// Makes a seeded pick of `children` children current, `selections` times.
/// The picks use the generator of `property_case`.
fn composite_set_current_case(children: usize, selections: u64, seed: u64) -> Case {
    Case {
        id: format!("composite.set_current/children={children}"),
        params: vec![
            ("children", children.to_string()),
            ("selections", selections.to_string()),
            ("subscribers", "1".into()),
        ],
        ops: selections,
        work: prepared(move |spin_iterations| {
            let army = Army::new(children, true);
            let mut state = seed;
            let picks: Vec<usize> = (0..selections)
                .map(|_| {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (state >> 33) as usize % children
                })
                .collect();
            let timed_army = army.army.clone();
            let timed_children = Rc::clone(&army.children);
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for pick in picks {
                        timed_army
                            .set_current(Some(timed_children[pick].clone()))
                            .expect("set_current");
                        spin(spin_iterations);
                    }
                    Box::new(())
                }),
                release: Box::new(move || army.release()),
            }
        }),
        samples: Vec::new(),
    }
}

/// Source A, `B = A * 2`, `C = A + 1` and `D = B + C`, where D derives from
/// the change streams of B and C. `on_evaluate` runs on each evaluation of D.
struct Diamond {
    a: ValueStream<u64>,
    b: DerivedProperty<u64>,
    c: DerivedProperty<u64>,
    d: DerivedProperty<u64>,
}

impl Diamond {
    fn new(on_evaluate: impl Fn() + Send + Sync + 'static) -> Self {
        let a = ValueStream::new(0u64);
        let b = DerivedProperty::from_one(a.clone(), |x| x * 2);
        let c = DerivedProperty::from_one(a.clone(), |x| x + 1);
        let d = DerivedProperty::from_two(b.value_changes(), c.value_changes(), move |b, c| {
            on_evaluate();
            b + c
        });
        Self { a, b, c, d }
    }

    fn dispose(&self) {
        self.d.dispose();
        self.b.dispose();
        self.c.dispose();
    }
}

/// Writes `1 ..= updates` to the source of a diamond of derived properties.
fn diamond_case(updates: u64) -> Case {
    Case {
        id: "derived.diamond".into(),
        params: vec![("updates", updates.to_string())],
        ops: updates,
        work: prepared(move |spin_iterations| {
            let diamond = Rc::new(Diamond::new(|| {}));
            let timed_diamond = Rc::clone(&diamond);
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for value in 1..=updates {
                        timed_diamond.a.send(value);
                        spin(spin_iterations);
                    }
                    Box::new(())
                }),
                release: Box::new(move || diamond.dispose()),
            }
        }),
        samples: Vec::new(),
    }
}

/// How often D is evaluated per write to A, over 100 writes. A glitch-free
/// graph evaluates it once. The harness reports it and never gates on it.
fn diamond_evaluations_per_update() -> f64 {
    const UPDATES: u64 = 100;
    let evaluations = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&evaluations);
    let diamond = Diamond::new(move || {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let before = evaluations.load(Ordering::Relaxed);
    for value in 1..=UPDATES {
        diamond.a.send(value);
    }
    let evaluated = evaluations.load(Ordering::Relaxed) - before;
    diamond.dispose();
    evaluated as f64 / UPDATES as f64
}

/// Structures in the RTS world, and how many of them each tick advances.
const STRUCTURES: usize = 60;
const BUILDING_STRUCTURES: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Unit {
    x: i32,
    y: i32,
    facing: u8,
    hp: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Structure {
    x: i32,
    y: i32,
    hp: u16,
    progress: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Player {
    credits: i32,
    power: i32,
}

/// The simulation state of the `rts.*` cases.
struct World {
    units: Vec<Unit>,
    structures: Vec<Structure>,
    player: Player,
}

/// A world of `units` units on a 128-wide grid, 60 structures and the player.
fn world(units: usize) -> World {
    World {
        units: (0..units)
            .map(|index| Unit {
                x: (index % 128) as i32 * 32,
                y: (index / 128) as i32 * 32,
                facing: 0,
                hp: 500,
            })
            .collect(),
        structures: (0..STRUCTURES)
            .map(|index| Structure {
                x: index as i32 * 64,
                y: 0,
                hp: 1000,
                progress: 0,
            })
            .collect(),
        player: Player {
            credits: 5000,
            power: 100,
        },
    }
}

/// Moves unit `index` one step at tick `tick`, turns it, and damages one unit
/// in ten.
fn step_unit(unit: &mut Unit, index: usize, tick: u64) {
    let phase = index as u64 + tick;
    let direction = if phase.is_multiple_of(2) { 1 } else { -1 };
    unit.x += direction;
    unit.y -= direction;
    unit.facing = (unit.facing + 1) & 31;
    if phase.is_multiple_of(10) {
        unit.hp -= 1;
    }
}

/// One simulation tick: every unit moves, structures 0 to 9 advance, and the
/// player gains 7 credits.
fn step(world: &mut World, tick: u64) {
    for (index, unit) in world.units.iter_mut().enumerate() {
        step_unit(unit, index, tick);
    }
    for structure in &mut world.structures[..BUILDING_STRUCTURES] {
        structure.progress += 1;
    }
    world.player.credits += 7;
}

/// The renderer's sprite list: every unit row, every structure row and the
/// credits.
struct ViewBuffer {
    units: Vec<Unit>,
    structures: Vec<Structure>,
    credits: i32,
}

impl ViewBuffer {
    fn new(world: &World) -> Self {
        Self {
            units: world.units.clone(),
            structures: world.structures.clone(),
            credits: world.player.credits,
        }
    }
}

fn rts_params(units: usize, ticks: u64) -> Vec<(&'static str, String)> {
    vec![
        ("units", units.to_string()),
        ("structures", STRUCTURES.to_string()),
        ("ticks", ticks.to_string()),
    ]
}

/// The control: each tick steps the world and copies the changed rows into
/// the view buffer, with no VMx.
fn rts_plain_copy_case(units: usize, ticks: u64) -> Case {
    Case {
        id: format!("rts.plain_copy/units={units}"),
        params: rts_params(units, ticks),
        ops: ticks,
        work: prepared(move |spin_iterations| {
            let mut world = world(units);
            let mut buffer = ViewBuffer::new(&world);
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for tick in 1..=ticks {
                        step(&mut world, tick);
                        buffer.units.copy_from_slice(&world.units);
                        buffer.structures[..BUILDING_STRUCTURES]
                            .copy_from_slice(&world.structures[..BUILDING_STRUCTURES]);
                        buffer.credits = world.player.credits;
                        spin(spin_iterations);
                    }
                    Box::new((world, std::hint::black_box(buffer)))
                }),
                release: Box::new(|| {}),
            }
        }),
        samples: Vec::new(),
    }
}

/// Which view buffer row a view-model's model goes to.
#[derive(Clone, Copy)]
enum Row {
    Unit(usize),
    Structure(usize),
    Player,
}

/// One constructed component view-model per entity, for the first
/// `unit_vms` units and `structure_vms` structures and for the player, all on
/// one hub. A hub subscriber copies each changed model into the view buffer.
/// Each tick steps the whole world, then assigns each view-model its row;
/// equal rows publish nothing. `rts.vm_per_entity` covers every entity,
/// `rts.visible_vms` units 0 to 199 and structures 0 to 19.
fn rts_view_model_case(
    family: &'static str,
    units: usize,
    ticks: u64,
    unit_vms: usize,
    structure_vms: usize,
) -> Case {
    Case {
        id: format!("rts.{family}/units={units}"),
        params: {
            let mut params = rts_params(units, ticks);
            params.push(("view_models", (unit_vms + structure_vms + 1).to_string()));
            params
        },
        ops: ticks,
        work: prepared(move |spin_iterations| {
            let mut world = world(units);
            let buffer = Arc::new(Mutex::new(ViewBuffer::new(&world)));
            let hub = MessageHub::new();
            let unit_view_models: Arc<Vec<ComponentVm<Unit>>> = Arc::new(
                world.units[..unit_vms]
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        ComponentVm::with_model(
                            format!("unit{index}"),
                            *row,
                            hub.clone(),
                            NullDispatcher::new(),
                        )
                    })
                    .collect(),
            );
            let structure_view_models: Arc<Vec<ComponentVm<Structure>>> = Arc::new(
                world.structures[..structure_vms]
                    .iter()
                    .enumerate()
                    .map(|(index, row)| {
                        ComponentVm::with_model(
                            format!("structure{index}"),
                            *row,
                            hub.clone(),
                            NullDispatcher::new(),
                        )
                    })
                    .collect(),
            );
            let player_view_model =
                ComponentVm::with_model("player", world.player, hub.clone(), NullDispatcher::new());
            let mut rows = HashMap::new();
            for (index, vm) in unit_view_models.iter().enumerate() {
                vm.construct().expect("construct");
                rows.insert(vm.id(), Row::Unit(index));
            }
            for (index, vm) in structure_view_models.iter().enumerate() {
                vm.construct().expect("construct");
                rows.insert(vm.id(), Row::Structure(index));
            }
            player_view_model.construct().expect("construct");
            rows.insert(player_view_model.id(), Row::Player);
            let subscription = {
                let buffer = Arc::clone(&buffer);
                let unit_view_models = Arc::clone(&unit_view_models);
                let structure_view_models = Arc::clone(&structure_view_models);
                let player_view_model = player_view_model.clone();
                hub.subscribe(move |message| {
                    let Message::PropertyChanged(changed) = message else {
                        return;
                    };
                    if changed.property_name != "model" {
                        return;
                    }
                    let Some(row) = rows.get(&changed.sender_id) else {
                        return;
                    };
                    let mut buffer = buffer.lock().expect("view buffer");
                    match *row {
                        Row::Unit(index) => buffer.units[index] = unit_view_models[index].model(),
                        Row::Structure(index) => {
                            buffer.structures[index] = structure_view_models[index].model();
                        }
                        Row::Player => buffer.credits = player_view_model.model().credits,
                    }
                })
            };
            let timed_units = Arc::clone(&unit_view_models);
            let timed_structures = Arc::clone(&structure_view_models);
            let timed_player = player_view_model.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for tick in 1..=ticks {
                        step(&mut world, tick);
                        for (vm, row) in timed_units.iter().zip(&world.units) {
                            vm.set_model(*row);
                        }
                        for (vm, row) in timed_structures.iter().zip(&world.structures) {
                            vm.set_model(*row);
                        }
                        timed_player.set_model(world.player);
                        spin(spin_iterations);
                    }
                    Box::new(world)
                }),
                release: Box::new(move || {
                    drop(subscription);
                    for vm in unit_view_models.iter() {
                        vm.dispose().expect("dispose");
                    }
                    for vm in structure_view_models.iter() {
                        vm.dispose().expect("dispose");
                    }
                    player_view_model.dispose().expect("dispose");
                    hub.dispose();
                    drop(buffer);
                }),
            }
        }),
        samples: Vec::new(),
    }
}

/// One row of a tick's change set.
#[derive(Clone, Copy)]
enum Change {
    Unit(usize, Unit),
    Structure(usize, Structure),
}

/// Each tick steps the world in one pass that appends every changed unit and
/// structure row to a change set, sends one `tick` message whose subscriber
/// applies the change set to the view buffer, then assigns the player row to a
/// `credits` view-model on its own hub.
fn rts_store_change_set_case(units: usize, ticks: u64) -> Case {
    Case {
        id: format!("rts.store_change_set/units={units}"),
        params: rts_params(units, ticks),
        ops: ticks,
        work: prepared(move |spin_iterations| {
            let mut world = world(units);
            let buffer = Arc::new(Mutex::new(ViewBuffer::new(&world)));
            let changes: Arc<Mutex<Vec<Change>>> =
                Arc::new(Mutex::new(Vec::with_capacity(units + BUILDING_STRUCTURES)));
            let hub = MessageHub::new();
            let subscription = {
                let buffer = Arc::clone(&buffer);
                let changes = Arc::clone(&changes);
                hub.subscribe(move |message| {
                    let Message::PropertyChanged(changed) = message else {
                        return;
                    };
                    if changed.property_name != "tick" {
                        return;
                    }
                    let changes = changes.lock().expect("change set");
                    let mut buffer = buffer.lock().expect("view buffer");
                    for change in changes.iter() {
                        match *change {
                            Change::Unit(index, row) => buffer.units[index] = row,
                            Change::Structure(index, row) => buffer.structures[index] = row,
                        }
                    }
                })
            };
            let credits_hub = MessageHub::new();
            let credits = ComponentVm::with_model(
                "credits",
                world.player,
                credits_hub.clone(),
                NullDispatcher::new(),
            );
            credits.construct().expect("construct");
            let tick_message = Message::PropertyChanged(PropertyChangedMessage {
                sender_id: 1,
                sender_name: "world".into(),
                property_name: "tick".into(),
            });
            let timed_hub = hub.clone();
            let timed_credits = credits.clone();
            Round {
                timed: Box::new(move || -> Box<dyn Any> {
                    for tick in 1..=ticks {
                        {
                            let mut changes = changes.lock().expect("change set");
                            changes.clear();
                            for (index, unit) in world.units.iter_mut().enumerate() {
                                step_unit(unit, index, tick);
                                changes.push(Change::Unit(index, *unit));
                            }
                            for (index, structure) in world.structures[..BUILDING_STRUCTURES]
                                .iter_mut()
                                .enumerate()
                            {
                                structure.progress += 1;
                                changes.push(Change::Structure(index, *structure));
                            }
                            world.player.credits += 7;
                        }
                        timed_hub.send(tick_message.clone());
                        timed_credits.set_model(world.player);
                        spin(spin_iterations);
                    }
                    Box::new(world)
                }),
                release: Box::new(move || {
                    drop(subscription);
                    credits.dispose().expect("dispose");
                    credits_hub.dispose();
                    hub.dispose();
                    drop(buffer);
                }),
            }
        }),
        samples: Vec::new(),
    }
}

fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let half = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[half]
    } else {
        (sorted[half - 1] + sorted[half]) / 2.0
    }
}

/// Bounded memory and queue depth over repeated construct/dispose cycles.
fn lifecycle_memory_probe(batches: u64, cycles_per_batch: u64) -> String {
    let hub = MessageHub::new();
    let delivered = std::sync::Arc::new(AtomicU64::new(0));
    let counter = delivered.clone();
    let subscription = hub.subscribe(move |_| {
        counter.fetch_add(1, Ordering::Relaxed);
    });
    let mut retained = vec![LIVE_BYTES.load(Ordering::Relaxed)];
    let mut max_queue_depth = 0u64;
    for _ in 0..batches {
        for cycle in 0..cycles_per_batch {
            let vm = ComponentVm::with_model("probe", cycle, hub.clone(), NullDispatcher::new());
            vm.construct().expect("construct");
            vm.dispose().expect("dispose");
        }
        let before = delivered.load(Ordering::Relaxed);
        hub.send(message());
        max_queue_depth = max_queue_depth.max(1 - (delivered.load(Ordering::Relaxed) - before));
        retained.push(LIVE_BYTES.load(Ordering::Relaxed));
    }
    drop(subscription);
    hub.dispose();
    // The first batch is warm-up; growth is measured across the remaining
    // batches, where a per-cycle leak would accumulate.
    let growth = retained.last().unwrap() - retained[1];
    let limit: isize = 1024 * 1024;
    let bounded = growth < limit && max_queue_depth == 0;
    let samples = retained
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{{\n      \"cycles\": {cycles},\n      \"warmup_batches\": 1,\n      \"retained_bytes_samples\": [{samples}],\n      \
         \"retained_growth_bytes\": {growth},\n      \"retained_growth_limit_bytes\": {limit},\n      \
         \"bounded\": {bounded},\n      \"max_queue_depth\": {max_queue_depth}\n    }}",
        cycles = batches * cycles_per_batch,
    )
}

fn json_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 2);
    escaped.push('"');
    for character in value.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            control if control.is_control() => {
                let _ = write!(escaped, "\\u{:04x}", control as u32);
            }
            other => escaped.push(other),
        }
    }
    escaped.push('"');
    escaped
}

fn git(arguments: &[&str]) -> Option<String> {
    let output = Command::new("git").args(arguments).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, model)| model.trim().to_string())
        })
        .or_else(sysctl_brand_string)
        .unwrap_or_else(|| "unknown".into())
}

/// The CPU brand string on macOS, which has no /proc/cpuinfo.
fn sysctl_brand_string() -> Option<String> {
    let output = Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|brand| !brand.is_empty())
}

fn rustc_version() -> String {
    Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".into())
}

fn main() {
    let options = parse_options();
    let scale = if options.quick { 0.05 } else { 1.0 };
    let size = |count: u64| ((count as f64 * scale).round() as u64).max(1);
    let slowdown = slowdown();
    let mut cases = vec![
        send_case(0, size(150_000)),
        send_case(1, size(150_000)),
        send_case(100, size(15_000)),
        observer_case("plain", size(150_000)),
        observer_case("recorder", size(150_000)),
        batch_case(100, size(100_000)),
        batch_case(1000, size(100_000)),
        filtered_case(1000, size(15_000)),
        property_case(size(100_000), options.seed),
        property_idle_case(size(100_000), options.seed),
        collection_case("push", 1_000, size(100_000)),
        collection_case("push", 10_000, size(100_000)),
        collection_case("push", 100_000, size(100_000)),
        collection_case("insert0", 1_000, size(20_000)),
        collection_case("insert0", 10_000, size(20_000)),
        lifecycle_case(size(20_000)),
        view_model_batch_case(1, size(10)),
        view_model_batch_case(100, size(10)),
        hierarchical_build_case(10_000, 100),
        hierarchical_attach_many_case("parents_first", 10_000, 100),
        hierarchical_attach_many_case("children_first", 10_000, 100),
        composite_add_case(1_000),
        composite_add_case(5_000),
        composite_set_current_case(1_000, size(500), options.seed),
        composite_set_current_case(5_000, size(500), options.seed),
        diamond_case(size(100_000)),
        rts_plain_copy_case(2_000, size(100)),
        rts_plain_copy_case(10_000, size(100)),
        rts_view_model_case("vm_per_entity", 2_000, size(3), 2_000, STRUCTURES),
        rts_view_model_case("vm_per_entity", 10_000, size(3), 10_000, STRUCTURES),
        rts_view_model_case("visible_vms", 2_000, size(100), 200, 20),
        rts_view_model_case("visible_vms", 10_000, size(100), 200, 20),
        rts_store_change_set_case(2_000, size(100)),
        rts_store_change_set_case(10_000, size(100)),
    ];
    let unknown: Vec<&str> = slowdown
        .keys()
        .filter(|id| !cases.iter().any(|case| &case.id == *id))
        .map(String::as_str)
        .collect();
    assert!(
        unknown.is_empty(),
        "VMX_BENCH_SLOWDOWN names unknown cases: {}",
        unknown.join(", ")
    );
    if let Some(prefix) = &options.only {
        cases.retain(|case| case.id.starts_with(prefix.as_str()));
    }

    let count = cases.len();
    for round in 0..options.warmup + options.rounds {
        for offset in 0..count {
            let case = &mut cases[(round + offset) % count];
            let spin_iterations = slowdown.get(&case.id).copied().unwrap_or(0);
            let elapsed = time_round(&case.work, spin_iterations);
            let nanos_per_op = elapsed.as_nanos() as f64 / case.ops as f64;
            if round >= options.warmup {
                case.samples.push(nanos_per_op);
            }
        }
    }

    let probe = if options.only.is_none() {
        lifecycle_memory_probe(6, if options.quick { 1_000 } else { 20_000 })
    } else {
        "{ \"skipped\": \"--only\" }".to_string()
    };
    let probe_bounded = !probe.contains("\"bounded\": false");

    let mut cases_json = Vec::new();
    for case in &cases {
        let mid = median(&case.samples);
        let deviations: Vec<f64> = case
            .samples
            .iter()
            .map(|value| (value - mid).abs())
            .collect();
        let mad = median(&deviations);
        let rel_mad = if mid == 0.0 { 0.0 } else { mad / mid };
        let min = case.samples.iter().copied().fold(f64::INFINITY, f64::min);
        let max = case
            .samples
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        let params = case
            .params
            .iter()
            .map(|(key, value)| match value.parse::<u64>() {
                Ok(number) => format!("{}: {number}", json_string(key)),
                Err(_) => format!("{}: {}", json_string(key), json_string(value)),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let samples = case
            .samples
            .iter()
            .map(|value| format!("{value:.3}"))
            .collect::<Vec<_>>()
            .join(", ");
        cases_json.push(format!(
            "    {{\n      \"id\": {id},\n      \"unit\": \"ns/op\",\n      \"params\": {{ {params} }},\n      \
             \"ops\": {ops},\n      \"median\": {mid:.3},\n      \"mad\": {mad:.3},\n      \
             \"rel_mad\": {rel_mad:.6},\n      \"min\": {min:.3},\n      \"max\": {max:.3},\n      \
             \"samples\": [{samples}]\n    }}",
            id = json_string(&case.id),
            ops = case.ops,
        ));
        eprintln!(
            "{:<36} {:>10.1} ns/op  ±{:.1}%",
            case.id,
            mid,
            rel_mad * 100.0
        );
    }
    if cases.iter().any(|case| case.id == "derived.diamond") {
        eprintln!(
            "derived.diamond: {:.2} evaluations of D per update (glitch-free is 1)",
            diamond_evaluations_per_update()
        );
    }

    let slowdown_json = slowdown
        .iter()
        .map(|(id, iterations)| format!("{}: {iterations}", json_string(id)))
        .collect::<Vec<_>>()
        .join(", ");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let dirty = git(&["status", "--porcelain"]).is_some_and(|status| !status.is_empty());
    let commit = git(&["rev-parse", "HEAD"]).map_or("null".into(), |commit| json_string(&commit));
    let report = format!(
        "{{\n  \"schema\": \"vmx-bench/1\",\n  \"flavor\": \"rust\",\n  \"timestamp\": {timestamp},\n  \
         \"commit\": {commit},\n  \"dirty\": {dirty},\n  \"package_version\": {version},\n  \
         \"runtime\": {{ \"name\": \"rustc\", \"version\": {rustc}, \"profile\": {profile} }},\n  \
         \"hardware\": {{ \"cpu_model\": {cpu}, \"logical_cores\": {cores}, \"arch\": {arch}, \"platform\": {platform} }},\n  \
         \"workload\": {{ \"seed\": {seed}, \"warmup_rounds\": {warmup}, \"measured_rounds\": {rounds}, \
         \"order\": \"rotated: round r starts at case r mod n\", \"quick\": {quick}, \"slowdown\": {{ {slowdown_json} }} }},\n  \
         \"cases\": [\n{cases}\n  ],\n  \"probes\": {{\n    \"lifecycle.memory\": {probe}\n  }}\n}}\n",
        timestamp = json_string(&format!("unix:{timestamp}")),
        version = json_string(vmx::VERSION),
        rustc = json_string(&rustc_version()),
        profile = json_string(if cfg!(debug_assertions) { "debug" } else { "release" }),
        cpu = json_string(&cpu_model()),
        cores = std::thread::available_parallelism().map_or(0, usize::from),
        arch = json_string(std::env::consts::ARCH),
        platform = json_string(std::env::consts::OS),
        seed = options.seed,
        warmup = options.warmup,
        rounds = options.rounds,
        quick = options.quick,
        cases = cases_json.join(",\n"),
    );
    match &options.out {
        Some(path) => std::fs::write(path, report).expect("write report"),
        None => print!("{report}"),
    }
    if SINK.load(Ordering::Relaxed) == u64::MAX {
        eprintln!();
    }
    if !probe_bounded {
        eprintln!("lifecycle.memory probe exceeded its bound");
        std::process::exit(1);
    }
}
