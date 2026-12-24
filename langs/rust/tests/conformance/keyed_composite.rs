//! A composite that opens one child per key (spec/06-composite-vm.md §10,
//! ADR-0452), and the edge cases that no conformance ID covers.

use super::bounded_wait::within_timeout;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use vmx::{
    CollectionChangeAction, ComponentVm, CompositeVm, ConstructionStatus, FilteredCompositeVm,
    KeyedCompositeVm, KeyedRetention, ManualDispatcher, Message, MessageHub, NullDispatcher,
    SelectableVmCollection, Subscription, VmCollection, VmNode, VmxError, VmxResult,
};

type Page = ComponentVm;
type Pages = KeyedCompositeVm<char, Page>;

const HANG_GUARD: Duration = Duration::from_secs(10);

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

/// A Constructed keyed composite, whose hub messages go to a log.
struct Scene {
    hub: MessageHub,
    log: Log,
    created: RefCell<String>,
    pages: Pages,
    _subscription: Subscription,
}

impl Scene {
    fn new(retention: KeyedRetention) -> Self {
        let hub = MessageHub::new();
        let log = Log::default();
        let pages = Pages::new("pages", hub.clone(), NullDispatcher::new(), retention);
        pages.construct().unwrap();
        let (id, sent) = (pages.id(), log.clone());
        let subscription = hub.subscribe(move |message| match message {
            _ if message.sender_id() != id => {}
            Message::CollectionChanged(change) => sent.push(format!("{:?}", change.action)),
            Message::PropertyChanged(change) => sent.push(change.property_name.to_string()),
            _ => {}
        });
        Self {
            hub,
            log,
            created: RefCell::default(),
            pages,
            _subscription: subscription,
        }
    }

    /// A child that records its construct, destruct and dispose hooks.
    fn page(&self, name: &str) -> Page {
        self.page_with(name, Ok(()), Ok(()))
    }

    fn page_with(&self, name: &str, construct: VmxResult<()>, destruct: VmxResult<()>) -> Page {
        let page = Page::with_services(name, self.hub.clone(), NullDispatcher::new());
        let record = |what: &str, result: VmxResult<()>| {
            let (log, entry) = (self.log.clone(), format!("{what} {name}"));
            move || {
                log.push(entry.clone());
                result.clone()
            }
        };
        page.on_construct(record("construct", construct));
        page.on_destruct(record("destruct", destruct));
        page.on_dispose(record("dispose", Ok(())));
        page
    }

    fn create(&self, key: &char) -> VmxResult<Page> {
        self.created.borrow_mut().push(*key);
        Ok(self.page(&key.to_string()))
    }

    fn open(&self, key: char) -> Page {
        self.pages.open(key, |key| self.create(key)).unwrap()
    }

    fn other(&self) -> CompositeVm<Page> {
        CompositeVm::with_services("other", self.hub.clone(), NullDispatcher::new())
    }

    /// Runs `action` once, at the next `current` message of the composite.
    fn at_next_current(&self, action: impl Fn(&Pages) + Send + Sync + 'static) -> Subscription {
        let (pages, done) = (self.pages.clone(), AtomicBool::new(false));
        self.hub.subscribe(move |message| {
            let current = matches!(message, Message::PropertyChanged(change)
                if change.property_name == "current");
            if current && message.sender_id() == pages.id() && !done.swap(true, Ordering::SeqCst) {
                action(&pages);
            }
        })
    }
}

fn retain_all() -> Scene {
    Scene::new(KeyedRetention::RetainAll)
}

fn dispose_inactive() -> Scene {
    Scene::new(KeyedRetention::default())
}

fn names(items: &[Page]) -> String {
    items.iter().map(Page::name).collect()
}

/// KEYED-001 — Open selects the child of a key, or creates, adds and selects a new one
#[test]
fn keyed_001_opens_finds_and_selects_one_child_per_key() {
    let scene = retain_all();
    let pages = &scene.pages;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (reader, record) = (pages.clone(), Arc::clone(&seen));
    let subscription = pages.collection_changed().subscribe(move |_| {
        record.lock().unwrap().push(reader.get_by_key(&'a'));
    });

    let a = scene.open('a');

    assert_eq!(*scene.created.borrow(), "a");
    assert_eq!(pages.items(), slice::from_ref(&a));
    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(pages.current(), Some(a.clone()));
    assert_eq!(pages.active_key(), Some('a'));
    assert_eq!(pages.get_by_key(&'a'), Some(a.clone()));
    assert_eq!(*seen.lock().unwrap(), [Some(a.clone())]);
    assert_eq!(pages.get_by_key(&'b'), None);
    drop(subscription);

    scene.open('b');
    assert_eq!(pages.active_key(), Some('b'));
    assert_eq!(scene.open('a'), a);
    assert_eq!(*scene.created.borrow(), "ab");
    assert_eq!(pages.current(), Some(a));
    assert_eq!(pages.active_key(), Some('a'));

    let unkeyed = scene.page("u");
    pages.add(unkeyed.clone()).unwrap();
    pages.set_current(Some(unkeyed)).unwrap();
    assert_eq!(pages.active_key(), None);

    pages.set_current(None).unwrap();
    assert_eq!(pages.active_key(), None);
    assert_eq!(names(&pages.items()), "abu");
}

/// KEYED-001 — a key can open before the construct
#[test]
fn keyed_001_opens_a_key_before_the_construct() {
    let scene = dispose_inactive();
    let pages = Pages::new(
        "idle",
        scene.hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::DisposeInactive,
    );

    let a = pages.open('a', |key| scene.create(key)).unwrap();
    assert_eq!(pages.current(), Some(a.clone()));
    assert_eq!(a.status(), ConstructionStatus::Destructed);

    pages.construct().unwrap();
    assert_eq!(pages.current(), Some(a.clone()));
    assert_eq!(a.status(), ConstructionStatus::Constructed);
}

/// KEYED-002 — DisposeInactive ends the previous child after the switch, and RetainAll keeps it
#[test]
fn keyed_002_ends_the_previous_child_after_the_switch() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    scene.log.take();

    let b = scene.open('b');

    assert_eq!(
        scene.log.take(),
        [
            "construct b",
            "Add",
            "current",
            "Remove",
            "destruct a",
            "dispose a"
        ]
    );
    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(scene.pages.items(), slice::from_ref(&b));
    assert_eq!(scene.pages.get_by_key(&'a'), None);
    assert_eq!(scene.pages.current(), Some(b));
}

/// KEYED-002 — an open ends only the child that it replaces
#[test]
fn keyed_002_ends_only_the_child_that_an_open_replaces() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let b = scene.open('b');
    pages.set_current(None).unwrap();
    let c = scene.open('c');
    assert_eq!(b.status(), ConstructionStatus::Constructed);
    assert_eq!(pages.get_by_key(&'b'), Some(b.clone()));

    pages.set_current(Some(b.clone())).unwrap();
    assert_eq!(c.status(), ConstructionStatus::Constructed);
    assert_eq!(pages.get_by_key(&'c'), Some(c.clone()));

    scene.created.take();
    assert_eq!(scene.open('c'), c);
    assert_eq!(*scene.created.borrow(), "");
    assert_eq!(b.status(), ConstructionStatus::Disposed);
    assert_eq!(pages.items(), slice::from_ref(&c));

    let (id, back, returned) = (pages.id(), c.clone(), AtomicBool::new(false));
    let target = pages.clone();
    let _subscription = scene.hub.subscribe(move |message| {
        let changed = message.sender_id() == id && matches!(message, Message::PropertyChanged(_));
        if changed && !returned.swap(true, Ordering::SeqCst) {
            target.set_current(Some(back.clone())).unwrap();
        }
    });
    let d = scene.open('d');
    assert_eq!(pages.current(), Some(c.clone()));
    assert_eq!(c.status(), ConstructionStatus::Constructed);
    assert_eq!(pages.active_key(), Some('c'));
    assert_eq!(pages.items(), [c, d]);
}

/// KEYED-002 — an open ends the child that was active before a destruct
#[test]
fn keyed_002_ends_the_child_that_was_active_before_a_destruct() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    scene.pages.destruct().unwrap();
    let b = scene.open('b');
    scene.pages.construct().unwrap();

    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(scene.pages.items(), slice::from_ref(&b));
    assert_eq!(scene.pages.get_by_key(&'a'), None);
    assert_eq!(scene.pages.current(), Some(b.clone()));
    assert_eq!(b.status(), ConstructionStatus::Constructed);
}

/// KEYED-002 — RetainAll keeps the previous child and its key
#[test]
fn keyed_002_retain_all_keeps_the_previous_child() {
    let scene = retain_all();
    let a = scene.open('a');
    let b = scene.open('b');

    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(scene.pages.current(), Some(b.clone()));
    assert_eq!(scene.pages.items(), [a.clone(), b]);
    assert_eq!(scene.pages.get_by_key(&'a'), Some(a));
}

/// KEYED-003 — A failed create or construct keeps the previous child
#[test]
fn keyed_003_a_failed_create_or_add_keeps_the_previous_child() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = scene.open('a');
    let other = scene.other();
    let owned = scene.page_with("owned", Err(failure("construct owned")), Ok(()));
    other.add(owned.clone()).unwrap();
    let failing = scene.page_with("b", Err(failure("construct b")), Ok(()));

    for (created, error) in [
        (Err(failure("create")), failure("create")),
        (Ok(failing.clone()), failure("construct b")),
        (Ok(a.clone()), VmxError::DuplicateChild),
        (Ok(owned.clone()), failure("construct owned")),
    ] {
        scene.log.take();
        assert_eq!(pages.open('b', |_| created), Err(error));

        assert_eq!(pages.items(), slice::from_ref(&a));
        assert_eq!(pages.current(), Some(a.clone()));
        assert_eq!(a.status(), ConstructionStatus::Constructed);
        assert_eq!(pages.active_key(), Some('a'));
        assert_eq!(pages.get_by_key(&'a'), Some(a.clone()));
        assert_eq!(pages.get_by_key(&'b'), None);
        let published = scene.log.take();
        assert!(published
            .iter()
            .all(|entry| !["Add", "Remove", "current"].contains(&entry.as_str())));
    }

    assert_eq!(failing.status(), ConstructionStatus::Disposed);
    assert_eq!(failing.parent_id(), None);
    assert_eq!(other.items(), slice::from_ref(&owned));
    assert_eq!(owned.status(), ConstructionStatus::Destructed);
}

/// KEYED-003 — a failure of the leave is returned when the switch is complete
#[test]
fn keyed_003_a_failure_of_the_leave_is_returned_after_the_switch() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = pages
        .open('a', |_| {
            Ok(scene.page_with("a", Ok(()), Err(failure("destruct a"))))
        })
        .unwrap();

    assert_eq!(
        pages.open('b', |key| scene.create(key)),
        Err(failure("destruct a"))
    );

    assert_eq!(names(&pages.items()), "b");
    assert_eq!(pages.active_key(), Some('b'));
    assert!(pages.current().is_some());
    assert_eq!(pages.current(), pages.get_by_key(&'b'));
    assert_eq!(a.status(), ConstructionStatus::Disposed);
}

/// KEYED-004 — Close ends a child, and a child that leaves in another way loses its key
#[test]
fn keyed_004_close_ends_a_child_and_other_leaves_drop_the_key() {
    let scene = retain_all();
    let pages = &scene.pages;
    let opened: Vec<Page> = "abcdef".chars().map(|key| scene.open(key)).collect();
    let [a, b, c, d, e, f] = opened.try_into().ok().unwrap();
    scene.log.take();

    assert_eq!(pages.close(&'x'), Ok(false));
    assert_eq!(pages.close(&'a'), Ok(true));
    assert_eq!(pages.close(&'f'), Ok(true));
    assert_eq!(
        scene.log.take(),
        [
            "Remove",
            "destruct a",
            "dispose a",
            "current",
            "Remove",
            "destruct f",
            "dispose f"
        ]
    );
    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(f.status(), ConstructionStatus::Disposed);
    assert_eq!(names(&pages.items()), "bcde");
    assert_eq!(pages.current(), None);
    assert_eq!(pages.active_key(), None);

    // The keys follow a change that is made through the wrapped composite.
    pages.as_composite().remove(&b).unwrap();
    assert_eq!(pages.get_by_key(&'b'), None);
    pages.replace(0, scene.page("n")).unwrap();
    assert_eq!(pages.get_by_key(&'c'), None);
    scene.other().add(d.clone()).unwrap();
    assert_eq!(pages.get_by_key(&'d'), None);
    assert_eq!(pages.get_by_key(&'e'), Some(e.clone()));
    pages.clear().unwrap();
    assert_eq!(pages.get_by_key(&'e'), None);
    for page in [&b, &c, &d, &e] {
        assert_eq!(page.status(), ConstructionStatus::Constructed);
    }

    for page in [b, c, d.clone(), e] {
        pages.add(page).unwrap();
    }
    pages.set_current(Some(d)).unwrap();
    for key in "bcde".chars() {
        assert_eq!(pages.get_by_key(&key), None);
    }
    assert_eq!(pages.active_key(), None);
    scene.created.take();
    scene.open('b');
    assert_eq!(*scene.created.borrow(), "b");

    pages.dispose().unwrap();
    assert_eq!(pages.get_by_key(&'b'), None);
    assert_eq!(pages.active_key(), None);
    assert_eq!(pages.close(&'b'), Ok(false));
    let late = scene.page("late");
    assert_eq!(
        pages.open('b', |_| Ok(late.clone())),
        Err(VmxError::Disposed)
    );
    assert_eq!(late.status(), ConstructionStatus::Disposed);
}

/// KEYED-005 — One Open or Close at a time, and a reconstruct restores the active key
#[test]
fn keyed_005_one_open_or_close_runs_at_a_time() {
    let scene = retain_all();
    let pages = &scene.pages;
    let a = scene.open('a');
    let assert_busy = |pages: &Pages| {
        let busy = VmxError::OwnershipTransactionInProgress;
        let open = pages.open('d', |_| panic!("create ran"));
        assert_eq!(open, Err(busy.clone()));
        assert_eq!(pages.close(&'a'), Err(busy));
    };

    let b = pages
        .open('b', |key| {
            assert_busy(pages);
            scene.create(key)
        })
        .unwrap();
    assert_eq!(*scene.created.borrow(), "ab");
    assert_eq!(pages.get_by_key(&'a'), Some(a.clone()));
    assert_eq!(pages.current(), Some(b.clone()));

    let c = pages
        .open('c', |key| {
            let other = pages.clone();
            let (done, finished) = mpsc::channel();
            let caller = thread::spawn(move || {
                assert_busy(&other);
                done.send(()).unwrap();
            });
            let result = finished.recv_timeout(HANG_GUARD);
            assert_eq!(result, Ok(()));
            caller.join().unwrap();
            assert_eq!(pages.items(), [a.clone(), b.clone()]);
            scene.create(key)
        })
        .unwrap();
    assert_eq!(pages.current(), Some(c));
    assert_eq!(pages.active_key(), Some('c'));
    assert_eq!(*scene.created.borrow(), "abc");
}

/// KEYED-005 — a reconstruct restores the active key
#[test]
fn keyed_005_a_reconstruct_restores_the_active_key() {
    let scene = retain_all();
    let pages = &scene.pages;
    let a = scene.open('a');
    let b = scene.open('b');

    scene.open('a');
    pages.reconstruct().unwrap();
    assert_eq!(pages.current(), Some(a.clone()));
    assert_eq!(pages.active_key(), Some('a'));
    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Constructed);

    pages.set_current(None).unwrap();
    pages.reconstruct().unwrap();
    assert_eq!(pages.current(), None);

    scene.open('a');
    pages.destruct().unwrap();
    pages.remove(&a).unwrap();
    pages.construct().unwrap();
    assert_eq!(pages.current(), None);
}

#[test]
fn a_disposed_candidate_leaves_again() {
    let scene = dispose_inactive();
    let pages = Pages::new(
        "idle",
        scene.hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::DisposeInactive,
    );
    let a = pages.open('a', |key| scene.create(key)).unwrap();
    let dead = scene.page("dead");
    dead.dispose().unwrap();

    assert_eq!(pages.open('b', |_| Ok(dead)), Err(VmxError::NonChild));

    assert_eq!(pages.items(), slice::from_ref(&a));
    assert_eq!(pages.current(), Some(a));
    assert_eq!(pages.get_by_key(&'b'), None);
}

#[test]
fn a_child_that_disposed_itself_keeps_its_key_until_close() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    a.dispose().unwrap();

    assert_eq!(scene.pages.active_key(), None);
    let refused = scene.pages.open('a', |key| scene.create(key));
    assert_eq!(refused, Err(VmxError::NonChild));
    assert_eq!(scene.pages.close(&'a'), Ok(true));
    assert_ne!(scene.open('a'), a);
}

#[test]
fn a_child_that_disposed_itself_is_no_longer_active() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    a.dispose().unwrap();
    scene.pages.reconstruct().unwrap();
    assert_eq!(scene.pages.current(), None);

    let b = scene.open('b');

    assert_eq!(scene.pages.items(), [a.clone(), b]);
    assert_eq!(scene.pages.get_by_key(&'a'), Some(a));
}

#[test]
fn a_child_that_disposed_itself_while_destructed_leaves_at_the_next_open() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    scene.pages.destruct().unwrap();
    a.dispose().unwrap();

    let b = scene.open('b');

    assert_eq!(scene.pages.items(), [b]);
    assert_eq!(scene.pages.get_by_key(&'a'), None);
}

#[test]
fn a_current_child_without_a_key_is_not_ended() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = scene.open('a');
    let unkeyed = scene.page("u");
    pages.add(unkeyed.clone()).unwrap();
    pages.set_current(Some(unkeyed.clone())).unwrap();

    let b = scene.open('b');

    assert_eq!(pages.current(), Some(b.clone()));
    assert_eq!(unkeyed.status(), ConstructionStatus::Constructed);
    assert_eq!(pages.items(), [a, unkeyed, b]);
}

#[test]
fn the_previous_child_ends_when_a_handler_selects_a_third_one() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let c = scene.open('c');
    pages.set_current(None).unwrap();
    let a = scene.open('a');
    let third = c.clone();
    let _subscription = scene.at_next_current(move |pages| {
        pages.set_current(Some(third.clone())).unwrap();
    });

    let b = scene.open('b');

    assert_eq!(pages.current(), Some(c.clone()));
    assert_eq!(pages.get_by_key(&'b'), Some(b.clone()));
    assert_eq!(b.status(), ConstructionStatus::Constructed);
    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(pages.items(), [c, b]);
}

#[test]
fn another_child_that_a_callback_adds_gets_no_key() {
    let scene = retain_all();
    let pages = &scene.pages;
    let (x, y) = (scene.page("x"), scene.page("y"));
    let late = y.clone();
    let _subscription = scene.at_next_current(move |pages| pages.add(late.clone()).unwrap());

    let b = pages
        .open('b', |key| {
            pages.add(x.clone())?;
            scene.create(key)
        })
        .unwrap();

    assert_eq!(pages.items(), [x.clone(), b.clone(), y.clone()]);
    assert_eq!(pages.get_by_key(&'b'), Some(b));
    for child in [x, y] {
        pages.set_current(Some(child)).unwrap();
        assert_eq!(pages.active_key(), None);
    }
}

#[test]
fn a_child_that_a_failed_candidate_adds_gets_no_key() {
    let scene = retain_all();
    let pages = &scene.pages;
    let z = scene.page("z");
    let failing = scene.page_with("failing", Err(failure("construct failed")), Ok(()));
    let (target, late) = (pages.clone(), z.clone());
    failing.on_dispose(move || target.add(late.clone()));

    let failed = pages.open('b', |_| Ok(failing));

    assert_eq!(failed, Err(failure("construct failed")));
    assert_eq!(pages.items(), [z]);
    assert_eq!(pages.get_by_key(&'b'), None);
}

#[test]
fn only_the_add_of_the_open_gives_the_key() {
    fn add_again(pages: &Pages) {
        let child = pages.current().unwrap();
        pages.remove(&child).unwrap();
        pages.add(child).unwrap();
    }
    let scene = retain_all();
    let pages = &scene.pages;

    let first = scene.at_next_current(add_again);
    let b = scene.open('b');
    drop(first);
    assert_eq!(pages.items(), slice::from_ref(&b));
    assert_eq!(pages.get_by_key(&'b'), None);

    let a = scene.open('a');
    pages.set_current(Some(b.clone())).unwrap();
    assert_eq!(pages.active_key(), None);
    let _second = scene.at_next_current(add_again);
    assert_eq!(scene.open('a'), a);
    assert_eq!(pages.items(), [b, a]);
    assert_eq!(pages.get_by_key(&'a'), None);
}

#[test]
fn a_switch_that_a_callback_made_completes_and_the_first_failure_is_returned() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = scene.page_with("a", Ok(()), Err(failure("destruct failed")));
    pages.open('a', |_| Ok(a.clone())).unwrap();
    let target = pages.clone();
    let _subscription = pages.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.action == CollectionChangeAction::Add {
                let b = target.get_by_key(&'b').unwrap();
                target.set_current(Some(b.clone())).unwrap();
                b.dispose().unwrap();
            }
        }
    });

    // The refusal of the setter comes before the failure of the leave.
    let refused = pages.open('b', |key| scene.create(key));
    assert_eq!(refused, Err(VmxError::NonChild));

    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(pages.current(), None);
    assert_eq!(names(&pages.items()), "b");
}

#[test]
fn a_current_child_without_a_key_is_not_remembered() {
    let scene = retain_all();
    scene.open('a');
    let unkeyed = scene.page("u");
    scene.pages.add(unkeyed.clone()).unwrap();
    scene.pages.set_current(Some(unkeyed)).unwrap();

    scene.pages.reconstruct().unwrap();

    assert_eq!(scene.pages.current(), None);
}

#[test]
fn a_clear_while_destructing_is_part_of_the_destruct() {
    let scene = retain_all();
    let a = scene.open('a');
    let target = scene.pages.clone();
    // The status message precedes the clear of the destruct.
    let _subscription = scene.hub.subscribe(move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            let destructing = change.status == ConstructionStatus::Destructing;
            if change.sender_id == target.id() && destructing {
                target.set_current(None).unwrap();
            }
        }
    });

    scene.pages.reconstruct().unwrap();

    assert_eq!(scene.pages.current(), Some(a));
}

#[test]
fn an_open_while_destructing_changes_no_selection() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let (a, b) = (scene.page("a"), scene.page("b"));
    let (target, opened) = (pages.clone(), b.clone());
    a.on_destruct(move || target.open('b', |_| Ok(opened.clone())).map(|_| ()));
    pages.open('a', |_| Ok(a.clone())).unwrap();

    pages.destruct().unwrap();
    assert_eq!(pages.items(), [a.clone(), b.clone()]);
    assert_eq!(pages.current(), None);

    pages.construct().unwrap();
    assert_eq!(pages.current(), Some(a));
    assert_eq!(pages.get_by_key(&'b'), Some(b));
}

thread_local! {
    static IN_KEY_HOOK: Cell<bool> = const { Cell::new(false) };
}

type KeyHookBody = Arc<dyn Fn(&'static str) + Send + Sync>;

/// What the code of a [`HookedKey`] runs, and which of its traits ran it.
#[derive(Default)]
struct KeyHook {
    body: Mutex<Option<KeyHookBody>>,
    ran: Mutex<BTreeSet<&'static str>>,
}

/// A key whose `Hash`, `Eq`, `Clone` and `Drop` call back into its container.
struct HookedKey(char, Arc<KeyHook>);

impl HookedKey {
    fn run(&self, code: &'static str) {
        let body = self.1.body.lock().unwrap().clone();
        let Some(body) = body else {
            return;
        };
        if !IN_KEY_HOOK.with(|active| active.replace(true)) {
            body(code);
            self.1.ran.lock().unwrap().insert(code);
            IN_KEY_HOOK.with(|active| active.set(false));
        }
    }
}

impl Hash for HookedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.run("hash");
        self.0.hash(state);
    }
}

impl PartialEq for HookedKey {
    fn eq(&self, other: &Self) -> bool {
        self.run("eq");
        self.0 == other.0
    }
}

impl Eq for HookedKey {}

impl Clone for HookedKey {
    fn clone(&self) -> Self {
        self.run("clone");
        Self(self.0, Arc::clone(&self.1))
    }
}

impl Drop for HookedKey {
    fn drop(&mut self) {
        self.run("drop");
    }
}

/// No code of a key runs under the membership gate or the lock of the keys.
#[test]
fn the_code_of_a_key_may_call_the_container() {
    within_timeout("a key that calls its container", HANG_GUARD, || {
        let hub = MessageHub::new();
        let pages: KeyedCompositeVm<HookedKey, Page> = KeyedCompositeVm::new(
            "pages",
            hub.clone(),
            NullDispatcher::new(),
            KeyedRetention::RetainAll,
        );
        pages.construct().unwrap();
        let hook = Arc::new(KeyHook::default());
        let key = |name| HookedKey(name, Arc::clone(&hook));
        let page = |name: &str| Page::with_services(name, hub.clone(), NullDispatcher::new());
        let (target, inner, any) = (pages.clone(), Arc::clone(&hook), page("any"));
        *hook.body.lock().unwrap() = Some(Arc::new(move |_| {
            // The first takes the gate, the other two the lock of the keys.
            target.can_select_component(&any);
            target.active_key();
            target.get_by_key(&HookedKey('a', Arc::clone(&inner)));
        }));

        let open = |name| {
            pages
                .open(key(name), |key| Ok(page(&key.0.to_string())))
                .unwrap()
        };
        // Each way out drops the key of the child that leaves.
        let dropped = || {
            let ran = std::mem::take(&mut *hook.ran.lock().unwrap());
            assert!(ran.contains("drop"), "{ran:?}");
        };
        let a = open('a');
        assert_eq!(open('a'), a);
        assert_eq!(pages.active_key().map(|key| key.0), Some('a'));
        assert_eq!(pages.get_by_key(&key('a')), Some(a.clone()));
        let expected = BTreeSet::from(["clone", "drop", "eq", "hash"]);
        assert_eq!(std::mem::take(&mut *hook.ran.lock().unwrap()), expected);

        pages.remove(&a).unwrap();
        dropped();
        open('b');
        hook.ran.lock().unwrap().clear();
        pages.remove_at(0).unwrap();
        dropped();
        open('c');
        hook.ran.lock().unwrap().clear();
        pages.replace(0, page("n")).unwrap();
        dropped();
        let d = open('d');
        let other: CompositeVm<Page> =
            CompositeVm::with_services("other", hub.clone(), NullDispatcher::new());
        hook.ran.lock().unwrap().clear();
        other.add(d).unwrap();
        dropped();
        let e = open('e');
        // The key of a refused add drops at the end of the call.
        hook.ran.lock().unwrap().clear();
        assert!(pages.open(key('f'), |_| Ok(e.clone())).is_err());
        dropped();
        hook.ran.lock().unwrap().clear();
        pages.clear().unwrap();
        dropped();
        *hook.body.lock().unwrap() = None;
    });
}

/// A child that loses its key after the lookup belongs to the caller: `close`
/// keeps it, and `open` creates another one.
#[test]
fn a_child_that_lost_its_key_after_the_lookup_is_not_taken() {
    within_timeout("a lookup that takes the key", HANG_GUARD, || {
        let hub = MessageHub::new();
        let pages: KeyedCompositeVm<HookedKey, Page> = KeyedCompositeVm::new(
            "pages",
            hub.clone(),
            NullDispatcher::new(),
            KeyedRetention::DisposeInactive,
        );
        pages.construct().unwrap();
        let hook = Arc::new(KeyHook::default());
        let key = || HookedKey('a', Arc::clone(&hook));
        let open = || {
            pages
                .open(key(), |_| {
                    Ok(Page::with_services("a", hub.clone(), NullDispatcher::new()))
                })
                .unwrap()
        };
        // The comparison of the lookup takes the key of the child that it finds.
        let take_the_key_of = |child: &Page| {
            let (target, child, armed) = (pages.clone(), child.clone(), AtomicBool::new(true));
            *hook.body.lock().unwrap() = Some(Arc::new(move |code| {
                if code == "eq" && armed.swap(false, Ordering::SeqCst) {
                    target.remove(&child).unwrap();
                    target.add(child.clone()).unwrap();
                }
            }));
        };

        let a = open();
        take_the_key_of(&a);
        assert_eq!(pages.close(&key()), Ok(false));
        assert_eq!(pages.items(), slice::from_ref(&a));
        assert_eq!(a.status(), ConstructionStatus::Constructed);

        let b = open();
        take_the_key_of(&b);
        let selected = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&selected);
        pages.on_current_changed(move |current| record.lock().unwrap().extend(current));
        let c = open();
        // The child without the key was never current again.
        assert_eq!(*selected.lock().unwrap(), slice::from_ref(&c));
        assert_ne!(b, c);
        assert_eq!(pages.items(), [a, b.clone(), c.clone()]);
        assert_eq!(b.status(), ConstructionStatus::Constructed);
        assert_eq!(pages.current(), Some(c.clone()));
        assert_eq!(pages.get_by_key(&key()), Some(c));
        *hook.body.lock().unwrap() = None;
    });
}

/// `open` hashes the key once, before `create`, so a `Hash` that panics later
/// cannot leave the new child without an owner.
#[test]
fn an_open_does_not_hash_the_key_after_the_create() {
    let scene = retain_all();
    let hook = Arc::new(KeyHook::default());
    let pages: KeyedCompositeVm<HookedKey, Page> = KeyedCompositeVm::new(
        "pages",
        scene.hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::RetainAll,
    );
    let key = || HookedKey('a', Arc::clone(&hook));

    let a = pages.open(key(), |_| {
        *hook.body.lock().unwrap() =
            Some(Arc::new(|code| assert_ne!(code, "hash", "hashed again")));
        Ok(scene.page("a"))
    });
    *hook.body.lock().unwrap() = None;

    assert_eq!(pages.get_by_key(&key()), Some(a.unwrap()));
}

#[test]
fn a_panic_leaves_the_keys_true_and_the_next_call_free() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = scene.open('a');

    let created = catch_unwind(AssertUnwindSafe(|| {
        pages.open('b', |_| panic!("create panicked"))
    }));
    assert!(created.is_err());
    assert_eq!(pages.items(), slice::from_ref(&a));

    let armed = Arc::new(AtomicBool::new(true));
    let trigger = Arc::clone(&armed);
    pages.on_current_changed(move |_| {
        assert!(!trigger.swap(false, Ordering::SeqCst), "callback panicked");
    });
    let selected = catch_unwind(AssertUnwindSafe(|| {
        pages.open('b', |key| scene.create(key))
    }));
    assert!(selected.is_err());
    assert_eq!(names(&pages.items()), "b");
    assert_eq!(pages.active_key(), Some('b'));
    assert_eq!(a.status(), ConstructionStatus::Disposed);
    assert_eq!(pages.close(&'b'), Ok(true));
}

#[test]
fn the_batch_of_the_caller_closes_after_the_leave() {
    let scene = dispose_inactive();
    let a = scene.open('a');
    let events = Arc::new(Mutex::new(Vec::new()));
    let (record, watched) = (Arc::clone(&events), a.clone());
    let _subscription = scene.pages.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            let status = watched.status();
            record.lock().unwrap().push((change.action.clone(), status));
        }
    });

    scene.pages.batch_update(|| {
        scene.open('b');
        assert!(events.lock().unwrap().is_empty());
    });

    let expected = [(CollectionChangeAction::Reset, ConstructionStatus::Disposed)];
    assert_eq!(*events.lock().unwrap(), expected);
}

#[test]
fn a_previous_child_with_a_new_owner_is_not_disposed() {
    let scene = dispose_inactive();
    let other = scene.other();
    let a = scene.open('a');
    let (target, moved) = (other.clone(), a.clone());
    let _subscription = scene.pages.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.action == CollectionChangeAction::Remove {
                target.add(moved.clone()).unwrap();
            }
        }
    });

    scene.open('b');

    assert_eq!(other.items(), slice::from_ref(&a));
    assert_eq!(a.status(), ConstructionStatus::Constructed);
}

#[test]
fn other_changes_keep_or_drop_the_keys() {
    let scene = retain_all();
    let pages = &scene.pages;
    let a = scene.open('a');
    let b = scene.open('b');
    pages.move_item(0, 1).unwrap();
    let closed = scene.other();
    closed.dispose().unwrap();
    assert_eq!(closed.add(b.clone()), Err(VmxError::Disposed));
    assert_eq!(pages.get_by_key(&'a'), Some(a.clone()));
    assert_eq!(pages.get_by_key(&'b'), Some(b.clone()));
    assert_eq!(pages.active_key(), Some('b'));

    pages
        .reconcile(
            &['b', 'c'],
            char::to_string,
            Page::name,
            |key| Ok(scene.page(&key.to_string())),
            |_, _| Ok(()),
        )
        .unwrap();

    assert_eq!(names(&pages.items()), "bc");
    assert_eq!(pages.get_by_key(&'a'), None);
    assert_eq!(pages.get_by_key(&'b'), Some(b.clone()));
    assert_eq!(pages.get_by_key(&'c'), None);
    assert_eq!(a.status(), ConstructionStatus::Disposed);

    pages.remove_at(0).unwrap();
    assert_eq!(pages.get_by_key(&'b'), None);
    assert_eq!(b.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_disposal_during_the_open_disposes_the_new_child() {
    let scene = dispose_inactive();
    let pages = &scene.pages;
    let a = scene.open('a');
    let late = scene.page("late");
    let refused = pages.open('b', |_| {
        pages.dispose()?;
        Ok(late.clone())
    });
    assert_eq!(refused, Err(VmxError::Disposed));
    for status in [a.status(), late.status(), pages.status()] {
        assert_eq!(status, ConstructionStatus::Disposed);
    }

    let kept = dispose_inactive();
    let target = kept.pages.clone();
    let _subscription = kept.pages.collection_changed().subscribe(move |_| {
        target.dispose().unwrap();
    });
    let added = kept.page("added");
    let refused = kept.pages.open('b', |_| Ok(added.clone()));
    assert_eq!(refused, Err(VmxError::Disposed));
    assert_eq!(added.status(), ConstructionStatus::Disposed);
    assert_eq!(kept.pages.status(), ConstructionStatus::Disposed);
}

#[test]
fn a_selection_made_while_destructed_wins() {
    let scene = retain_all();
    scene.open('a');
    scene.pages.destruct().unwrap();
    let b = scene.open('b');

    scene.pages.construct().unwrap();

    assert_eq!(scene.pages.current(), Some(b.clone()));
    assert_eq!(b.status(), ConstructionStatus::Constructed);
}

#[test]
fn an_open_selects_synchronously_whatever_the_wrapped_composite_does() {
    let hub = MessageHub::new();
    let pages: KeyedCompositeVm<char, Page, ManualDispatcher> = KeyedCompositeVm::new(
        "pages",
        hub.clone(),
        ManualDispatcher::new(),
        KeyedRetention::DisposeInactive,
    );
    let create = |key: &char| {
        Ok(Page::with_services(
            key.to_string(),
            hub.clone(),
            NullDispatcher::new(),
        ))
    };
    let a = pages.open('a', create).unwrap();
    pages.as_composite().set_async_selection(true);

    let b = pages.open('b', create).unwrap();

    assert_eq!(pages.current(), Some(b));
    assert_eq!(a.status(), ConstructionStatus::Disposed);
}

/// The collection traits and a filtered view work as for any composite.
#[test]
fn the_collection_traits_and_a_filtered_view_read_it() {
    fn first_and_current<C: SelectableVmCollection<Page>>(pages: &C) -> (Option<Page>, bool) {
        (pages.get(0), pages.current() == pages.get(pages.len() - 1))
    }
    let scene = retain_all();
    let view = FilteredCompositeVm::new(scene.pages.as_composite().clone(), |page: &Page| {
        page.name() != "a"
    });
    let a = scene.open('a');
    let b = scene.open('b');

    assert_eq!(first_and_current(&scene.pages), (Some(a), true));
    assert_eq!(view.visible(), [b]);
    assert!(!VmCollection::is_empty(&scene.pages));
    assert_eq!(VmNode::id(&scene.pages), scene.pages.as_composite().id());
}

#[test]
fn the_keys_follow_the_members_under_contention() {
    let hub = MessageHub::new();
    let pages: KeyedCompositeVm<usize, Page> = KeyedCompositeVm::new(
        "pages",
        hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::DisposeInactive,
    );
    pages.construct().unwrap();
    thread::scope(|scope| {
        for seed in 0..4 {
            let (pages, hub) = (pages.clone(), hub.clone());
            scope.spawn(move || {
                for step in 0..300 {
                    let key = (seed + step) % 5;
                    // A concurrent call or change can refuse each of these.
                    if step % 3 == 0 {
                        let _ = pages.close(&key);
                    } else {
                        let _ = pages.open(key, |key| {
                            Ok(Page::with_services(
                                key.to_string(),
                                hub.clone(),
                                NullDispatcher::new(),
                            ))
                        });
                    }
                    if step % 7 == 0 {
                        if let Some(current) = pages.current() {
                            let _ = pages.remove(&current);
                        }
                    }
                }
            });
        }
    });

    let members = pages.items();
    for member in &members {
        assert_eq!(member.status(), ConstructionStatus::Constructed);
    }
    for key in 0..5 {
        if let Some(child) = pages.get_by_key(&key) {
            assert!(members.contains(&child));
            assert_eq!(child.name(), key.to_string());
        }
    }
    pages.close(&0).expect("no call is left running");
}
