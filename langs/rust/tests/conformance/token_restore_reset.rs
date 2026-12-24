//! COL-099..COL-101: `restore` and `reset` of a token pager
//! (spec/21-collections.md §6.2, ADR-0454).

use std::{
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

use vmx::{
    CollectionChangeAction, ComponentVm, ConstructionStatus, Message, MessageHub, NullDispatcher,
    Subscription, TokenPagedComposition, VmxError, VmxResult,
};

/// The hang guard of every wait in this file.
const BOUND: Duration = Duration::from_secs(5);

type Token = &'static str;
type Pager = TokenPagedComposition<i32, Token>;
type Page = (Vec<i32>, Option<Token>);

/// Serves `[1, 2]` first, then `[3]`, and records each requested token.
#[derive(Clone, Default)]
struct Backend {
    requested: Arc<Mutex<Vec<Option<Token>>>>,
}

impl Backend {
    fn requested(&self) -> Vec<Option<Token>> {
        self.requested.lock().unwrap().clone()
    }

    fn pager(&self) -> Pager {
        let backend = self.clone();
        TokenPagedComposition::with_loader(None, move |token| {
            backend.requested.lock().unwrap().push(token);
            Ok(match token {
                None => (vec![1, 2], Some("t1")),
                Some(_) => (vec![3], None),
            })
        })
    }
}

/// Records the Reset, the property and the command signals of a pager, in order.
struct Trace {
    entries: Arc<Mutex<Vec<String>>>,
    _subscriptions: Vec<Subscription>,
}

impl Trace {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.entries.lock().unwrap())
    }
}

fn trace(pages: &Pager) -> Trace {
    let entries = Arc::new(Mutex::new(Vec::new()));
    let record = |entry: String| {
        let entries = entries.clone();
        move || entries.lock().unwrap().push(entry.clone())
    };
    let log = entries.clone();
    let hub = pages.hub().subscribe(move |message| match message {
        Message::CollectionChanged(change) => {
            assert_eq!(change.action, CollectionChangeAction::Reset);
            log.lock().unwrap().push("reset".into());
        }
        Message::PropertyChanged(change) => {
            log.lock().unwrap().push(change.property_name.to_string());
        }
        _ => {}
    });
    let load = record("load re-signal".into());
    let refresh = record("refresh re-signal".into());
    Trace {
        entries,
        _subscriptions: vec![
            hub,
            pages
                .load_more_command()
                .can_execute_changed()
                .subscribe(move |_| load()),
            pages
                .refresh_command()
                .can_execute_changed()
                .subscribe(move |_| refresh()),
        ],
    }
}

/// The steps that follow the `Reset`, and every step of an operation that does
/// not mutate the items.
const PROPERTIES: [&str; 5] = [
    "items",
    "current_token",
    "has_more",
    "load re-signal",
    "refresh re-signal",
];
const REPLACED: [&str; 6] = [
    "reset",
    "items",
    "current_token",
    "has_more",
    "load re-signal",
    "refresh re-signal",
];

/// The items, the token and `has_more`.
fn state(pages: &Pager) -> (Vec<i32>, Option<Token>, bool) {
    (pages.items(), pages.current_token(), pages.has_more())
}

/// The items that a cleanup callback received, in order.
type Released = Arc<Mutex<Vec<i32>>>;

/// A pager whose fetches wait: each one reports that it started, and then waits
/// for its result.
struct Gated {
    pages: Pager,
    started: mpsc::Receiver<()>,
    result: mpsc::Sender<VmxResult<Page>>,
    released: Released,
}

impl Gated {
    fn new() -> Self {
        let (started_tx, started) = mpsc::channel();
        let (result, result_rx) = mpsc::channel();
        let result_rx = Mutex::new(result_rx);
        let started_tx = Mutex::new(started_tx);
        let released = Released::default();
        let sink = released.clone();
        let pages = Pager::with_loader(None, move |_| {
            started_tx.lock().unwrap().send(()).unwrap();
            result_rx
                .lock()
                .unwrap()
                .recv_timeout(BOUND)
                .expect("the test sends each fetch a result")
        })
        .with_cleanup_item(move |item| sink.lock().unwrap().push(item));
        Self {
            pages,
            started,
            result,
            released,
        }
    }

    fn wait_for_fetch(&self) {
        self.started.recv_timeout(BOUND).expect("a fetch started");
    }
}

/// COL-099 — restore installs a saved prefix without a fetch
#[test]
fn restore_installs_items_and_token_without_a_fetch() {
    let backend = Backend::default();
    let pages = backend.pager();
    pages.load_next().unwrap();
    let trace = trace(&pages);

    pages.restore(vec![7, 8], Some("t2"));

    assert_eq!(state(&pages), (vec![7, 8], Some("t2"), true));
    assert_eq!(trace.take(), REPLACED);
    assert_eq!(backend.requested(), vec![None]);

    pages.load_next().unwrap();
    assert_eq!(backend.requested(), vec![None, Some("t2")]);
    assert_eq!(state(&pages), (vec![7, 8, 3], None, false));
}

/// COL-099 — restore with a terminal token ends the pager, and equal values are announced again
#[test]
fn restore_with_a_terminal_token_leaves_nothing_to_load() {
    let pages = Backend::default().pager();
    let trace = trace(&pages);

    for _ in 0..2 {
        pages.restore(vec![7], None);
        assert_eq!(state(&pages), (vec![7], None, false));
        assert!(!pages.load_more_command().can_execute());
        assert_eq!(trace.take(), REPLACED);
    }
}

/// COL-099 — restore of no items into an empty accumulator publishes no Reset
#[test]
fn restore_of_no_items_into_an_empty_pager_publishes_no_reset() {
    let backend = Backend::default();
    let pages = backend.pager();
    let trace = trace(&pages);

    pages.restore(Vec::new(), Some("t5"));

    assert_eq!(state(&pages), (Vec::new(), Some("t5"), true));
    assert_eq!(trace.take(), PROPERTIES);
    pages.load_next().unwrap();
    assert_eq!(backend.requested(), vec![Some("t5")]);
}

/// COL-099 — a refresh compares its page with the restored items
#[test]
fn a_refresh_after_restore_compares_with_the_restored_head() {
    let pages = Backend::default().pager();
    pages.restore(vec![1, 2, 9], Some("t9"));
    let kept = trace(&pages);

    pages.refresh().unwrap();
    assert_eq!(state(&pages), (vec![1, 2, 9], Some("t9"), true));
    assert!(!kept.take().contains(&"reset".to_string()));

    pages.restore(vec![5, 2, 9], Some("t9"));
    pages.refresh().unwrap();
    assert_eq!(state(&pages), (vec![1, 2], Some("t1"), true));
}

/// COL-099 — restore does not construct its items
#[test]
fn restore_does_not_construct_its_items() {
    let item = ComponentVm::with_model("item", "model", MessageHub::new(), NullDispatcher);
    let pages =
        TokenPagedComposition::<ComponentVm<&str>, Token>::with_auto_construct_loader(None, |_| {
            Ok((Vec::new(), None))
        });

    pages.restore(vec![item.clone()], None);

    assert_eq!(pages.items().len(), 1);
    assert_eq!(item.status(), ConstructionStatus::Destructed);
}

/// COL-100 — reset returns to the never-loaded state
#[test]
fn reset_returns_to_the_never_loaded_state() {
    let backend = Backend::default();
    let pages = backend.pager();
    pages.load_next().unwrap();
    pages.load_next().unwrap();
    assert!(!pages.load_more_command().can_execute());
    let trace = trace(&pages);

    pages.reset();

    assert_eq!(state(&pages), (Vec::new(), None, true));
    assert_eq!(trace.take(), REPLACED);
    assert!(pages.load_more_command().can_execute());

    pages.load_next().unwrap();
    assert_eq!(backend.requested(), vec![None, Some("t1"), None]);
    assert_eq!(state(&pages), (vec![1, 2], Some("t1"), true));
}

/// COL-100 — reset of a never-loaded pager publishes no Reset
#[test]
fn reset_of_a_never_loaded_pager_publishes_no_reset() {
    let pages = Backend::default().pager();
    let trace = trace(&pages);

    pages.reset();

    assert_eq!(trace.take(), PROPERTIES);
    assert_eq!(state(&pages), (Vec::new(), None, true));
}

/// One of the two operations, and the state that it leaves.
type Case = (fn(&Pager), (Vec<i32>, Option<Token>, bool));

fn cases() -> [Case; 2] {
    [
        (
            |pages| pages.restore(vec![7], Some("t2")),
            (vec![7], Some("t2"), true),
        ),
        (Pager::reset, (Vec::new(), None, true)),
    ]
}

/// COL-101 — a superseded load or refresh commits and publishes nothing, whether its fetch succeeds or fails
#[test]
fn restore_and_reset_supersede_a_load_or_refresh_in_flight() {
    let command: [fn(&Pager) -> vmx::AsyncRelayCommand; 2] =
        [Pager::load_more_command, Pager::refresh_command];
    for (operation, expected) in cases() {
        for (index, command) in command.into_iter().enumerate() {
            for result in [
                Ok((vec![4], Some("t4"))),
                Err(VmxError::Other("offline".into())),
            ] {
                let gated = Gated::new();
                gated.pages.restore(vec![1], Some("t1"));
                let run = command(&gated.pages).execute_async();
                gated.wait_for_fetch();
                let trace = trace(&gated.pages);

                operation(&gated.pages);

                assert_eq!(state(&gated.pages), expected);
                assert_eq!(trace.take(), REPLACED);
                assert_eq!(*gated.released.lock().unwrap(), vec![1]);
                // VMx does not cancel the superseded run, so its command stays in flight.
                assert!(command(&gated.pages).is_executing());

                gated.result.send(result.clone()).unwrap();
                let outcome = run.join().expect("the run does not panic");

                assert_eq!(state(&gated.pages), expected);
                // The superseded command signals its own end, and nothing else is published.
                let own_end = ["load re-signal", "refresh re-signal"][index];
                assert_eq!(trace.take(), vec![own_end]);
                match result {
                    Ok(_) => {
                        assert_eq!(outcome, Ok(()));
                        assert_eq!(*gated.released.lock().unwrap(), vec![1, 4]);
                    }
                    Err(error) => {
                        assert_eq!(outcome, Err(error));
                        assert_eq!(*gated.released.lock().unwrap(), vec![1]);
                    }
                }
            }
        }
    }
}

/// COL-101 — a call from the loader supersedes the load that runs it
#[test]
fn restore_from_the_loader_supersedes_its_own_load() {
    let (handle_tx, handle_rx) = mpsc::channel::<Pager>();
    let handle_rx = Mutex::new(handle_rx);
    let pages = Pager::with_loader(None, move |_| {
        let pages = handle_rx.lock().unwrap().recv_timeout(BOUND).unwrap();
        pages.restore(vec![7], Some("t2"));
        Ok((vec![4], Some("t4")))
    });
    handle_tx.send(pages.clone()).unwrap();

    pages.load_next().unwrap();

    assert_eq!(state(&pages), (vec![7], Some("t2"), true));
}

/// COL-101 — a call from a notification commits, and the state of the last call stands
#[test]
fn a_call_from_a_notification_of_restore_commits() {
    for (operation, expected) in cases() {
        for step in ["reset", "items", "current_token", "has_more"] {
            let released = Released::default();
            let sink = released.clone();
            let pages = Backend::default()
                .pager()
                .with_cleanup_item(move |item| sink.lock().unwrap().push(item));
            pages.restore(vec![1], Some("t1"));
            let handle = pages.clone();
            let ran = Mutex::new(false);
            let _subscription = pages.hub().subscribe(move |message| {
                let name = match message {
                    Message::CollectionChanged(_) => "reset",
                    Message::PropertyChanged(change) => &*change.property_name,
                    _ => return,
                };
                if name == step && !std::mem::replace(&mut *ran.lock().unwrap(), true) {
                    operation(&handle);
                }
            });

            pages.restore(vec![5, 6], Some("t5"));

            assert_eq!(state(&pages), expected, "from {step}");
            let mut released = released.lock().unwrap().clone();
            released.sort_unstable();
            assert_eq!(released, vec![1, 5, 6], "from {step}");
        }
    }
}

/// COL-101 — after dispose both calls change and publish nothing, and restore releases its items
#[test]
fn restore_and_reset_are_inert_after_dispose() {
    let released = Released::default();
    let sink = released.clone();
    let pages = Backend::default()
        .pager()
        .with_cleanup_item(move |item| sink.lock().unwrap().push(item));
    pages.load_next().unwrap();
    let before = state(&pages);
    pages.dispose();
    let trace = trace(&pages);

    pages.restore(vec![7, 8], Some("t2"));
    pages.reset();

    assert_eq!(state(&pages), before);
    assert!(trace.take().is_empty());
    assert_eq!(*released.lock().unwrap(), vec![1, 2, 7, 8]);
}

/// A panicking subscriber skips no later step, as `COL-073` states for a load.
#[test]
fn a_failing_subscriber_skips_no_later_step_of_restore() {
    let pages = Backend::default().pager();
    pages.load_next().unwrap();
    let _failing = pages.hub().subscribe(|_| panic!("subscriber failed"));
    let trace = trace(&pages);

    pages.reset();

    assert_eq!(trace.take(), REPLACED);
}
