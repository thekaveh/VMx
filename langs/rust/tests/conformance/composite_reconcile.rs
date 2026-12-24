//! The keyed reconcile of a composite (spec/06-composite-vm.md §4.5, ADR-0451),
//! and the edge cases that no conformance ID covers.

use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::thread;

use vmx::{
    CollectionChangeAction, ComponentVm, CompositeVm, ConstructionStatus, ForwardingCompositeVm,
    GroupVm, Message, MessageHub, NullDispatcher, Subscription, VmCollection, VmxError, VmxResult,
};

/// A key and a value: the item, and the model of the child that shows it.
type Item = (char, i32);
type Row = ComponentVm<Item>;

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.lock().unwrap().push(entry.into());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn failure(reason: impl Into<String>) -> VmxError {
    VmxError::Other(reason.into())
}

fn items(keys: &str) -> Vec<Item> {
    keys.chars().map(|key| (key, 1)).collect()
}

/// A Constructed composite with the children a, b and c, and a log of what
/// happens.
struct Scene {
    hub: MessageHub,
    log: Log,
    composite: CompositeVm<Row>,
    children: Vec<Row>,
    _subscriptions: [Subscription; 2],
}

impl Scene {
    fn new() -> Self {
        let hub = MessageHub::new();
        let log = Log::default();
        let children: Vec<Row> = "abc".chars().map(|key| row(&hub, &log, (key, 0))).collect();
        let composite = CompositeVm::with_services("palette", hub.clone(), NullDispatcher::new());
        composite.set_auto_construct_on_add(true);
        for child in &children {
            composite.add(child.clone()).unwrap();
        }
        composite.construct().unwrap();
        let (id, local, sent) = (composite.id(), log.clone(), log.clone());
        let subscriptions = [
            composite.collection_changed().subscribe(move |message| {
                if let Message::CollectionChanged(change) = message {
                    local.push(format!("local {:?}", change.action));
                }
            }),
            hub.subscribe(move |message| match message {
                _ if message.sender_id() != id => {}
                Message::CollectionChanged(change) => sent.push(format!("hub {:?}", change.action)),
                Message::PropertyChanged(change) => {
                    sent.push(format!("hub {}", change.property_name));
                }
                _ => {}
            }),
        ];
        Self {
            hub,
            log,
            composite,
            children,
            _subscriptions: subscriptions,
        }
    }

    fn row(&self, key: char) -> Row {
        row(&self.hub, &self.log, (key, 0))
    }

    fn create(&self, item: &Item) -> VmxResult<Row> {
        self.log.push(format!("create {}", item.0));
        Ok(row(&self.hub, &self.log, *item))
    }

    fn update(&self, child: &Row, item: &Item) -> VmxResult<()> {
        self.log.push(format!("update {}", child.model().0));
        child.set_model(*item);
        Ok(())
    }

    /// Reconciles with one item for each letter of `keys`.
    fn reconcile(&self, keys: &str) -> VmxResult<()> {
        self.reconcile_with(
            keys,
            |item| self.create(item),
            |child, item| self.update(child, item),
        )
    }

    fn reconcile_with(
        &self,
        keys: &str,
        create: impl FnMut(&Item) -> VmxResult<Row>,
        update: impl FnMut(&Row, &Item) -> VmxResult<()>,
    ) -> VmxResult<()> {
        self.log.take();
        self.composite.reconcile(
            &items(keys),
            |item| item.0,
            |child| child.model().0,
            create,
            update,
        )
    }

    fn status(&self, index: usize) -> ConstructionStatus {
        self.children[index].status()
    }
}

/// A child that records the end of its life.
fn row(hub: &MessageHub, log: &Log, item: Item) -> Row {
    let child = Row::with_model(item.0.to_string(), item, hub.clone(), NullDispatcher::new());
    let (destructs, disposes) = (log.clone(), log.clone());
    child.on_destruct(move || {
        destructs.push(format!("destruct {}", item.0));
        Ok(())
    });
    child.on_dispose(move || {
        disposes.push(format!("dispose {}", item.0));
        Ok(())
    });
    child
}

fn keys(rows: &[Row]) -> String {
    rows.iter().map(|child| child.model().0).collect()
}

/// `text` holds one log entry per comma; `reset` stands for the two Resets.
fn entries(text: &str) -> Vec<String> {
    text.split(", ")
        .flat_map(|entry| match entry {
            "reset" => vec!["local Reset", "hub Reset"],
            entry => vec![entry],
        })
        .map(String::from)
        .collect()
}

/// COMP-067 — Reconcile adds, updates in place, moves and removes by key, with one Reset
#[test]
fn comp_067_adds_updates_moves_and_removes_with_one_reset() {
    let scene = Scene::new();

    scene.reconcile("cbd").unwrap();

    assert_eq!(
        scene.log.take(),
        entries("update c, update b, create d, reset, destruct a, dispose a")
    );
    let rows = scene.composite.items();
    assert_eq!(keys(&rows), "cbd");
    assert_eq!(
        rows[..2],
        [scene.children[2].clone(), scene.children[1].clone()]
    );
    assert_eq!((rows[0].model().1, rows[1].model().1), (1, 1));
    assert!(rows
        .iter()
        .all(|child| child.status() == ConstructionStatus::Constructed));
    assert_eq!(scene.status(0), ConstructionStatus::Disposed);
}

/// COMP-067 — updates alone publish nothing
#[test]
fn comp_067_publishes_nothing_when_members_and_order_stay() {
    let scene = Scene::new();

    scene.reconcile("abc").unwrap();

    assert_eq!(scene.log.take(), entries("update a, update b, update c"));
    assert_eq!(scene.composite.items(), scene.children);
}

/// COMP-067 — a new order moves the children and ends or starts none
#[test]
fn comp_067_a_new_order_keeps_every_child() {
    let scene = Scene::new();

    scene.reconcile("acb").unwrap();

    assert_eq!(
        scene.log.take(),
        entries("update a, update c, update b, reset")
    );
    let [a, b, c] = [0, 1, 2].map(|index| scene.children[index].clone());
    assert_eq!(scene.composite.items(), [a, c, b]);
}

/// COMP-067 — an empty snapshot removes every child, and a second one publishes nothing
#[test]
fn comp_067_an_empty_snapshot_removes_every_child_once() {
    let scene = Scene::new();

    scene.reconcile("").unwrap();
    assert_eq!(
        scene.log.take(),
        entries("reset, destruct a, dispose a, destruct b, dispose b, destruct c, dispose c")
    );

    scene.reconcile("").unwrap();
    assert!(scene.log.take().is_empty());
}

/// COMP-068 — Reconcile keeps Current and disposes removed children after the batch
#[test]
fn comp_068_current_survives_a_move_and_clears_with_its_child() {
    let scene = Scene::new();
    let b = scene.children[1].clone();
    scene.composite.set_current(Some(b.clone())).unwrap();

    scene.reconcile("cba").unwrap();
    assert_eq!(
        scene.log.take(),
        entries("update c, update b, update a, reset")
    );
    assert_eq!(scene.composite.current(), Some(b.clone()));
    assert!(b.is_current());

    scene.reconcile("ca").unwrap();
    assert_eq!(
        scene.log.take(),
        entries("hub current, update c, update a, reset, destruct b, dispose b")
    );
    assert_eq!(scene.composite.current(), None);
}

/// COMP-068 — every removed child is disposed, and the first failure is returned
#[test]
fn comp_068_every_removed_child_is_disposed_and_the_first_failure_is_returned() {
    let scene = Scene::new();
    scene.children[0].destruct().unwrap();
    let log = scene.log.clone();
    scene.children[1].on_destruct(move || {
        log.push("destruct b");
        Err(failure("destruct b"))
    });

    assert_eq!(scene.reconcile(""), Err(failure("destruct b")));

    assert_eq!(
        scene.log.take(),
        entries("reset, dispose a, destruct b, dispose b, destruct c, dispose c")
    );
    assert!(scene.composite.is_empty());
}

/// COMP-068 — a removed child that has an owner again is not disposed
#[test]
fn comp_068_a_removed_child_with_an_owner_again_is_not_disposed() {
    let scene = Scene::new();
    let a = scene.children[0].clone();

    scene
        .reconcile_with(
            "bz",
            |_| Ok(a.clone()),
            |child, item| scene.update(child, item),
        )
        .unwrap();

    assert_eq!(
        scene.log.take(),
        entries("update b, reset, destruct c, dispose c")
    );
    assert_eq!(
        scene.composite.items(),
        [scene.children[1].clone(), a.clone()]
    );
    assert_eq!(a.status(), ConstructionStatus::Constructed);
}

/// COMP-069 — Reconcile refuses duplicate keys and stops at a failure
#[test]
fn comp_069_duplicate_keys_change_nothing() {
    let scene = Scene::new();

    let duplicate_items = scene.reconcile("xx");
    let duplicate_children = scene.composite.reconcile(
        &items("x"),
        |item| item.0,
        |_| 'k',
        |item| scene.create(item),
        |child, item| scene.update(child, item),
    );

    assert!(matches!(duplicate_items, Err(VmxError::InvalidArgument(_))));
    assert!(matches!(
        duplicate_children,
        Err(VmxError::InvalidArgument(_))
    ));
    assert!(scene.log.take().is_empty());
    assert_eq!(scene.composite.items(), scene.children);
}

/// COMP-069 — a failing create keeps the changes so far
#[test]
fn comp_069_a_failing_create_keeps_the_changes_so_far() {
    let scene = Scene::new();

    let result = scene.reconcile_with(
        "bxyc",
        |item| match item.0 {
            'y' => Err(failure("create y")),
            _ => scene.create(item),
        },
        |child, item| scene.update(child, item),
    );

    assert_eq!(result, Err(failure("create y")));
    assert_eq!(
        scene.log.take(),
        entries("update b, create x, reset, destruct a, dispose a")
    );
    assert_eq!(keys(&scene.composite.items()), "bxc");
}

/// COMP-069 — a created child that the composite refuses stays with the caller
#[test]
fn comp_069_a_refused_child_stays_with_the_caller() {
    let scene = Scene::new();
    let broken = scene.row('x');
    broken.on_construct(|| Err(failure("construct x")));

    let result = scene.reconcile_with(
        "abx",
        |_| Ok(broken.clone()),
        |child, item| scene.update(child, item),
    );

    assert_eq!(result, Err(failure("construct x")));
    assert_eq!(
        scene.log.take(),
        entries("update a, update b, reset, destruct c, dispose c")
    );
    assert_eq!(scene.composite.items(), scene.children[..2]);
    assert_eq!(broken.status(), ConstructionStatus::Destructed);
}

/// COMP-069 — a nested reconcile is refused before it reads a key
#[test]
fn comp_069_a_nested_reconcile_is_refused_before_any_change() {
    let scene = Scene::new();
    let nested_keys = Cell::new(0);

    scene
        .reconcile_with(
            "abc",
            |item| scene.create(item),
            |_, _| {
                let nested = scene.composite.reconcile(
                    &items("z"),
                    |item| item.0,
                    |child| {
                        nested_keys.set(nested_keys.get() + 1);
                        child.model().0
                    },
                    |item| scene.create(item),
                    |_, _| Ok(()),
                );
                assert_eq!(nested, Err(VmxError::OwnershipTransactionInProgress));
                Ok(())
            },
        )
        .unwrap();

    assert_eq!(nested_keys.get(), 0);
    assert!(scene.log.take().is_empty());
    assert_eq!(scene.composite.items(), scene.children);
}

/// COMP-069 — a callback that changes the composite stops the call
#[test]
fn comp_069_a_change_from_a_callback_stops_the_call() {
    let scene = Scene::new();

    let result = scene.reconcile_with(
        "abc",
        |item| scene.create(item),
        |_, _| scene.composite.add(scene.row('z')),
    );

    assert_eq!(result, Err(VmxError::OwnershipTransactionInProgress));
    assert_eq!(scene.log.take(), entries("reset"));
    assert_eq!(keys(&scene.composite.items()), "abcz");
}

/// COMP-069 — a disposed composite refuses the call and runs no callback
#[test]
fn comp_069_a_disposed_composite_refuses_the_call() {
    let scene = Scene::new();
    scene.composite.dispose().unwrap();
    scene.log.take();

    let result = scene.composite.reconcile(
        &items("abc"),
        |item| {
            scene.log.push("key");
            item.0
        },
        |child| child.model().0,
        |item| scene.create(item),
        |child, item| scene.update(child, item),
    );

    assert_eq!(result, Err(VmxError::Disposed));
    assert!(scene.log.take().is_empty());
}

// ── Edge cases ──────────────────────────────────────────────────────────────

fn plain(key: char) -> Row {
    let (hub, dispatcher) = (MessageHub::new(), NullDispatcher::new());
    Row::with_model(key.to_string(), (key, 0), hub, dispatcher)
}

fn composite(keys: &str) -> CompositeVm<Row> {
    let rows = CompositeVm::new("rows");
    for key in keys.chars() {
        rows.add(plain(key)).unwrap();
    }
    rows.construct().unwrap();
    rows
}

fn group(keys: &str) -> GroupVm<Row> {
    let rows = GroupVm::new("rows");
    for key in keys.chars() {
        rows.add(plain(key)).unwrap();
    }
    rows.construct().unwrap();
    rows
}

/// Every ordered selection of `size` letters.
fn arrangements(letters: &str, size: usize) -> Vec<String> {
    if size == 0 {
        return vec![String::new()];
    }
    let mut found = Vec::new();
    for letter in letters.chars() {
        for rest in arrangements(&letters.replace(letter, ""), size - 1) {
            found.push(format!("{letter}{rest}"));
        }
    }
    found
}

/// Reconciles `rows`, made of a, b and c, with each arrangement of five keys.
fn assert_every_snapshot<C: VmCollection<Row>>(
    make: impl Fn() -> C,
    changes: impl Fn(&C) -> vmx::MessageStream,
    reconcile: impl Fn(&C, &[Item]) -> VmxResult<()>,
) {
    for wanted in (0..=5).flat_map(|size| arrangements("abcxy", size)) {
        let rows = make();
        let before = rows.items();
        let actions = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&actions);
        let _subscription = changes(&rows).subscribe(move |message| {
            if let Message::CollectionChanged(change) = message {
                recorded.lock().unwrap().push(change.action.clone());
            }
        });

        reconcile(&rows, &items(&wanted)).unwrap();

        let after = rows.items();
        assert_eq!(keys(&after), wanted);
        for child in &before {
            let stays = wanted.contains(child.model().0);
            assert_eq!(after.contains(child), stays, "{wanted}");
            assert_eq!(
                child.status() == ConstructionStatus::Disposed,
                !stays,
                "{wanted}"
            );
        }
        let resets = vec![CollectionChangeAction::Reset; usize::from(wanted != "abc")];
        assert_eq!(*actions.lock().unwrap(), resets, "{wanted}");
    }
}

#[test]
fn every_snapshot_gives_its_order_and_keeps_the_children() {
    let create = |item: &Item| Ok(plain(item.0));
    assert_every_snapshot(
        || composite("abc"),
        CompositeVm::collection_changed,
        |rows, items| rows.reconcile(items, |i| i.0, |r| r.model().0, create, |_, _| Ok(())),
    );
    assert_every_snapshot(
        || group("abc"),
        GroupVm::collection_changed,
        |rows, items| rows.reconcile(items, |i| i.0, |r| r.model().0, create, |_, _| Ok(())),
    );
}

#[test]
fn a_key_function_that_changes_the_collection_stops_the_call_first() {
    let scene = Scene::new();

    let result = scene.composite.reconcile(
        &items(""),
        |item| item.0,
        |child| {
            if child.model().0 == 'a' {
                scene.composite.move_item(0, 1).unwrap();
            }
            child.model().0
        },
        |item| scene.create(item),
        |_, _| Ok(()),
    );

    assert_eq!(result, Err(VmxError::OwnershipTransactionInProgress));
    assert_eq!(scene.log.take(), entries("local Move, hub Move"));
    assert_eq!(keys(&scene.composite.items()), "bac");
}

#[test]
fn a_key_that_update_changes_counts_in_the_next_reconcile() {
    let scene = Scene::new();
    let rename = |child: &Row, item: &Item| {
        child.set_model((item.0.to_ascii_uppercase(), 0));
        Ok(())
    };

    scene
        .reconcile_with("abc", |item| scene.create(item), rename)
        .unwrap();
    assert_eq!(scene.composite.items(), scene.children);

    scene
        .reconcile_with("BA", |item| scene.create(item), rename)
        .unwrap();
    let [a, b] = [0, 1].map(|index| scene.children[index].clone());
    assert_eq!(scene.composite.items(), [b, a]);
}

#[test]
fn a_callback_that_replaces_a_placed_child_is_found_at_the_end() {
    let scene = Scene::new();

    let result = scene.reconcile_with(
        "abc",
        |item| scene.create(item),
        |child, _| match child.model().0 {
            'c' => scene.composite.replace(0, scene.row('z')).map(drop),
            _ => Ok(()),
        },
    );

    assert_eq!(result, Err(VmxError::OwnershipTransactionInProgress));
    assert_eq!(keys(&scene.composite.items()), "zbc");
}

#[test]
fn a_callback_that_disposes_the_collection_stops_the_call() {
    let scene = Scene::new();

    let result = scene.reconcile_with(
        "bxc",
        |_| unreachable!("the call stopped at b"),
        |_, _| scene.composite.dispose(),
    );

    assert_eq!(result, Err(VmxError::Disposed));
    assert_eq!(scene.status(0), ConstructionStatus::Disposed);
}

#[test]
fn a_panicking_callback_resumes_after_the_reset_and_the_disposal() {
    let scene = Scene::new();

    let panicked = catch_unwind(AssertUnwindSafe(|| {
        scene.reconcile_with("bx", |_| panic!("create x"), |_, _| Ok(()))
    }));

    let payload = panicked.expect_err("the panic resumes");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"create x"));
    assert_eq!(
        scene.log.take(),
        entries("reset, destruct a, dispose a, destruct c, dispose c")
    );
    // The panic ended the call, so the next one starts.
    scene.reconcile("b").unwrap();
}

#[test]
fn a_reset_subscriber_can_dispose_the_collection_but_not_reconcile_it() {
    let scene = Scene::new();
    let nested = Arc::new(Mutex::new(Vec::new()));
    let (results, rows) = (Arc::clone(&nested), scene.composite.clone());
    let _subscription = scene.composite.collection_changed().subscribe(move |_| {
        results.lock().unwrap().push(rows.reconcile(
            &items("a"),
            |item| item.0,
            |child| child.model().0,
            |item| Ok(plain(item.0)),
            |_, _| Ok(()),
        ));
        rows.dispose().unwrap();
    });

    scene.reconcile("cb").unwrap();

    assert_eq!(
        *nested.lock().unwrap(),
        [Err(VmxError::OwnershipTransactionInProgress)]
    );
    assert_eq!(scene.composite.status(), ConstructionStatus::Disposed);
}

#[test]
fn a_child_of_another_container_moves_over() {
    let (rows, other) = (composite("ab"), group("xy"));
    let x = other.get(0).unwrap();

    rows.reconcile(
        &items("bx"),
        |item| item.0,
        |child| child.model().0,
        |_| Ok(x.clone()),
        |_, _| Ok(()),
    )
    .unwrap();

    assert_eq!(keys(&other.items()), "y");
    assert_eq!(rows.get(1), Some(x));
}

#[test]
fn a_removed_child_that_a_callback_gave_an_owner_is_not_disposed() {
    let (scene, other, owner) = (Scene::new(), group(""), plain('o'));
    let [a, b] = [0, 1].map(|index| scene.children[index].clone());

    scene
        .reconcile_with(
            "c",
            |item| scene.create(item),
            |_, _| {
                other.add(a.clone())?;
                owner.own_member(&b)
            },
        )
        .unwrap();

    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Constructed);
}

#[test]
fn an_outer_batch_publishes_the_reset_when_it_closes() {
    let scene = Scene::new();
    let inside = RefCell::new(Vec::new());

    scene.composite.batch_update(|| {
        scene.reconcile("cb").unwrap();
        inside.replace(scene.log.take());
    });

    assert_eq!(
        *inside.borrow(),
        entries("update c, update b, destruct a, dispose a")
    );
    assert_eq!(scene.log.take(), entries("reset"));
}

#[test]
fn a_wrapper_and_its_composite_are_one_collection() {
    let scene = Scene::new();
    let wrapper = ForwardingCompositeVm::new(scene.composite.clone());
    let refusals = Cell::new(0);

    wrapper
        .reconcile(
            &items("cab"),
            |item| item.0,
            |child| child.model().0,
            |item| scene.create(item),
            |_, _| {
                let nested = scene.reconcile("");
                assert_eq!(nested, Err(VmxError::OwnershipTransactionInProgress));
                refusals.set(refusals.get() + 1);
                Ok(())
            },
        )
        .unwrap();

    assert_eq!(refusals.get(), 3);
    assert_eq!(keys(&scene.composite.items()), "cab");
}

#[test]
fn another_thread_is_refused_while_a_reconcile_runs() {
    let scene = Scene::new();

    scene
        .reconcile_with(
            "a",
            |item| scene.create(item),
            |_, _| {
                let foreign = thread::scope(|threads| {
                    threads
                        .spawn(|| {
                            scene.composite.reconcile(
                                &items(""),
                                |item| item.0,
                                |child| child.model().0,
                                |item| Ok(plain(item.0)),
                                |_, _| Ok(()),
                            )
                        })
                        .join()
                        .unwrap()
                });
                assert_eq!(foreign, Err(VmxError::OwnershipTransactionInProgress));
                Ok(())
            },
        )
        .unwrap();

    assert_eq!(scene.composite.items(), scene.children[..1]);
    scene.reconcile("").unwrap();
    assert!(scene.composite.is_empty());
}
