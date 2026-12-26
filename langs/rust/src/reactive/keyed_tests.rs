//! Keyed resources (R14), with native tracking on: `keyed_resource`,
//! `follow_key` and the keyed driver. The prototype's `keyed` file is ported
//! as `keyed_resource_` (its `keyedResource` cases) and `follow_key_` (its
//! `followKey` cases), its `attack-r1-keyed` file as `kr`, and its
//! `attack-r2-keyed` file as `kd`.
//! New cases cover the policy options (`policy_`, R14.6), a consumer reset
//! (`reset_`), the error route (`error_route_`, R14.7), the races of a start
//! (`race_`), the release (`release_`, R17.1), a call inside an evaluation
//! frame (`follow_key_in_frame_`, R16.7) and the report of an equal key
//! (`equal_key_`, R19.8). The prototype's `followKey` on a subclass has no
//! Rust case (R14.2).
//!
//! A start and its loader run on workers, so a test waits for what it
//! asserts: a loader call, the end of the driver's starts (`settle`) or a
//! consumer's join. A test thread writes nothing while a worker publishes.
//! The start log records each start of a driver, in order, on the thread
//! that makes it; a superseded start may never call its loader, so a burst
//! of starts is checked in the log. Each test names the rules it checks.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::diagnostics::{reset_reports, set_report_sink};
use super::keyed::{disable_pause, FollowKeyOptions, KeyedResourceOptions, StartLog};
use super::tests::support::{serial, take_library_gate, Log};
use super::{activate, set_development_diagnostics, take_reports, ReactiveError, State};
use crate::async_resource_vm::StartIntent::{Load, Reload};
use crate::async_resource_vm::{admission_hold, DriverStart};
use crate::{
    lock, walk, AsyncResourceRetention, AsyncResourceState, AsyncResourceStatus, AsyncResourceVm,
    CancellationToken, ComponentVm, ConstructionStatus, Message, MessageRecorder, TreeNodeRef,
    VmxError, VmxResult,
};

/// Clones the named handles into a closure: `with!(a, b => move || ...)`.
macro_rules! with {
    ($($name:ident),* => $body:expr) => {{
        $(let $name = $name.clone();)*
        $body
    }};
}

/// How long a wait may take before the test fails. A wait returns as soon as
/// its condition holds, so the bound only matters for a failing test.
const BOUND: Duration = Duration::from_secs(10);

/// Polls `done` every millisecond and fails the test when it does not hold
/// within the bound (as `tests/conformance/support.rs`).
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + BOUND;
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within {BOUND:?}");
        thread::sleep(Duration::from_millis(1));
    }
}

/// `wait_until` that gives up quietly, for a fixture's drop.
fn quietly(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + BOUND;
    while !done() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(1));
    }
}

/// Joins a consumer's intent, failing instead of hanging.
fn join(handle: JoinHandle<VmxResult<()>>) {
    wait_until("the consumer's intent returned", || handle.is_finished());
    handle
        .join()
        .expect("the intent did not panic")
        .expect("the intent returned Ok");
}

/// `<sender>.<name>` of the property messages that `recorder` holds.
fn names(recorder: &MessageRecorder) -> Vec<String> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(message) => {
                Some(format!("{}.{}", message.sender_name, message.property_name))
            }
            _ => None,
        })
        .collect()
}

/// The write error of R16.7, as `VmxError::Other` until #2166.
fn is_write<T>(result: &VmxResult<T>) -> bool {
    matches!(result, Err(VmxError::Other(text)) if text.contains("inside an evaluation frame"))
}

/// The reports of the stream-fed route since the last call that contain
/// `text`.
fn reports_with(text: &str) -> usize {
    take_reports()
        .iter()
        .filter(|report| report.contains(text))
        .count()
}

// ── Loads ────────────────────────────────────────────────────────────────────

/// One loader call: its key, its token and its gate.
struct Call {
    key: String,
    token: CancellationToken,
    gate: Option<mpsc::Sender<VmxResult<String>>>,
}

/// The loader calls of a resource, in the order they started. A call waits
/// at its gate until the test opens it; unless the loads are stubborn, a
/// cancellation of its token opens the gate with `Cancelled`.
#[derive(Clone, Default)]
struct Loads {
    calls: Arc<Mutex<Vec<Call>>>,
    /// The calls that have not returned.
    active: Arc<AtomicUsize>,
    /// The number of next calls that panic.
    panics: Arc<Mutex<usize>>,
    /// Set at the end of a test: a later call returns at once.
    closed: Arc<AtomicBool>,
    stubborn: bool,
}

impl Loads {
    /// Loads whose calls ignore their token (KR2).
    fn stubborn() -> Self {
        Self {
            stubborn: true,
            ..Self::default()
        }
    }

    /// The next call panics with "loader exploded".
    fn panic_next(&self) {
        *lock(&self.panics) += 1;
    }

    /// The loader: records the call and waits at its gate.
    fn call(&self, key: String, token: CancellationToken) -> VmxResult<String> {
        struct Active(Arc<AtomicUsize>);
        impl Drop for Active {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.active.fetch_add(1, Ordering::SeqCst);
        let _active = Active(Arc::clone(&self.active));
        let panics = {
            let mut panics = lock(&self.panics);
            let next = panics.checked_sub(1);
            *panics = next.unwrap_or(0);
            next.is_some()
        };
        if panics {
            panic!("loader exploded");
        }
        let (gate, wait) = mpsc::channel();
        let cancel = gate.clone();
        let registration = (!self.stubborn).then(|| {
            token.on_cancel(Arc::new(move || {
                let _ = cancel.send(Err(VmxError::Cancelled));
            }))
        });
        let cancelled = matches!(registration, Some(None));
        lock(&self.calls).push(Call {
            key,
            token,
            gate: Some(gate),
        });
        if cancelled || self.closed.load(Ordering::SeqCst) {
            return Err(VmxError::Cancelled);
        }
        let result = wait.recv().unwrap_or(Err(VmxError::Cancelled));
        drop(registration);
        result
    }

    fn keys(&self) -> Vec<String> {
        lock(&self.calls)
            .iter()
            .map(|call| call.key.clone())
            .collect()
    }

    fn count(&self) -> usize {
        lock(&self.calls).len()
    }

    fn active(&self) -> usize {
        self.active.load(Ordering::SeqCst)
    }

    /// The calls that wait at their gate with a token that is not cancelled.
    fn live(&self) -> Vec<usize> {
        lock(&self.calls)
            .iter()
            .enumerate()
            .filter(|(_, call)| call.gate.is_some() && !call.token.is_cancelled())
            .map(|(index, _)| index)
            .collect()
    }

    /// Waits until `count` calls started.
    fn wait_calls(&self, count: usize) {
        wait_until(&format!("{count} loader calls"), || self.count() >= count);
    }

    /// Opens the gate of call `index` with `result`.
    fn open(&self, index: usize, result: VmxResult<String>) {
        let gate = lock(&self.calls)[index].gate.take();
        if let Some(gate) = gate {
            let _ = gate.send(result);
        }
    }

    /// The key and the gate of the one live call, taken under one lock: a
    /// later admission can supersede a live load at any time.
    fn take_live(&self) -> Option<(String, mpsc::Sender<VmxResult<String>>)> {
        let mut calls = lock(&self.calls);
        let live: Vec<usize> = (0..calls.len())
            .filter(|&index| calls[index].gate.is_some() && !calls[index].token.is_cancelled())
            .collect();
        let [index] = live[..] else {
            return None;
        };
        let call = &mut calls[index];
        Some((call.key.clone(), call.gate.take()?))
    }

    /// Opens the one live call with `result(key)`; returns its key.
    fn open_live(&self, result: impl FnOnce(&str) -> VmxResult<String>) -> String {
        let mut taken = None;
        wait_until("one live load", || {
            taken = self.take_live();
            taken.is_some()
        });
        let (key, gate) = taken.expect("the wait took a live load");
        let _ = gate.send(result(&key));
        key
    }

    /// Completes the one live call with `data(<key>)`.
    fn finish_live(&self) -> String {
        self.open_live(|key| Ok(format!("data({key})")))
    }

    /// Opens every gate with `Cancelled`; later calls return at once.
    fn release(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let gates: Vec<_> = lock(&self.calls)
            .iter_mut()
            .filter_map(|call| call.gate.take())
            .collect();
        for gate in gates {
            let _ = gate.send(Err(VmxError::Cancelled));
        }
    }
}

// ── The owner of the prototype's tests ───────────────────────────────────────

type Options = KeyedResourceOptions<String, String>;

/// The prototype's `KeyedOwner`: `query` follows `topic` while `hidden` is
/// false. Its drop disposes it, opens every gate and waits until the starts
/// and the loads returned, so no worker runs into the next test.
struct Owner {
    vm: ComponentVm,
    topic: State<String>,
    hidden: State<bool>,
    /// The key reads it and ignores its value.
    poke: State<usize>,
    query: AsyncResourceVm<String>,
    loads: Loads,
    log: Arc<StartLog<String>>,
}

impl Owner {
    fn new(auto_load: bool) -> Self {
        Self::with(Loads::default(), |options| options.auto_load(auto_load))
    }

    fn with(loads: Loads, configure: impl FnOnce(Options) -> Options) -> Self {
        let vm = ComponentVm::new("owner");
        let reactive = vm.reactive();
        let topic = reactive.observable("topic", "t1".to_string()).unwrap();
        let hidden = reactive.observable("hidden", false).unwrap();
        let poke = reactive.signal(0);
        let log = StartLog::new();
        let options = KeyedResourceOptions::new(
            with!(topic, poke => move || {
                poke.get();
                topic.get()
            }),
            with!(loads => move |key, token| loads.call(key, token)),
        )
        .enabled(with!(hidden => move || !hidden.get()))
        .start_log(&log);
        let query = reactive.keyed_resource(configure(options)).unwrap();
        Self {
            vm,
            topic,
            hidden,
            poke,
            query,
            loads,
            log,
        }
    }

    fn set_topic(&self, topic: &str) {
        self.topic.set(topic.to_string()).unwrap();
    }

    fn set_hidden(&self, hidden: bool) {
        self.hidden.set(hidden).unwrap();
    }

    /// Evaluates the key again, with the same value.
    fn query_again(&self) {
        self.poke.set(self.poke.peek() + 1).unwrap();
    }

    /// The keys of the driver's starts.
    fn starts(&self) -> Vec<String> {
        self.log.keys()
    }

    fn status(&self) -> AsyncResourceStatus {
        self.query.resource_status()
    }

    /// The value when Ready, otherwise the status.
    fn text(&self) -> String {
        match self.query.state() {
            AsyncResourceState::Ready { value } => value,
            state => format!("{:?}", state.status()),
        }
    }

    /// Waits until each start of the driver finished: its admission, its
    /// load and the routing of its failure.
    fn settle(&self) {
        wait_until("the driver's starts finished", || self.log.running() == 0);
    }

    /// Completes the one live load with `data(<key>)` and settles.
    fn finish(&self) -> String {
        let key = self.loads.finish_live();
        self.settle();
        key
    }

    /// Fails the one live load with `offline` and settles.
    fn fail(&self) {
        self.loads
            .open_live(|_| Err(VmxError::Other("offline".to_string())));
        self.settle();
    }

    /// Starts a consumer load and waits until its loader runs.
    fn load(&self) -> JoinHandle<VmxResult<()>> {
        let calls = self.loads.count();
        let handle = self.query.load_async();
        self.loads.wait_calls(calls + 1);
        handle
    }

    /// Completes every live load with `data(<key>)` until no start runs and
    /// no load is live. A later start may be admitted after a load that it
    /// supersedes completed, so this does not settle between the loads.
    fn quiesce(&self) {
        loop {
            let mut taken = None;
            wait_until("a live load or the end of the starts", || {
                taken = self.loads.take_live();
                taken.is_some() || self.log.running() == 0
            });
            let Some((key, gate)) = taken else {
                return;
            };
            let _ = gate.send(Ok(format!("data({key})")));
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        let _ = self.vm.dispose();
        self.loads.release();
        quietly(|| self.log.running() == 0 && self.loads.active() == 0);
    }
}

/// An owner with state `topic`, a member resource whose loader reads
/// `topic` (through `loads`), and nothing installed yet: the `follow_key`
/// cases.
fn member_owner(loads: &Loads) -> (ComponentVm, State<String>, AsyncResourceVm<String>) {
    let vm = ComponentVm::new("owner");
    let reactive = vm.reactive();
    let topic = reactive.observable("topic", "t1".to_string()).unwrap();
    let resource = reactive
        .member_with(|hub, dispatcher| {
            AsyncResourceVm::with_services(
                "resource",
                hub,
                dispatcher,
                with!(topic, loads => move |token| loads.call(topic.peek(), token)),
            )
        })
        .unwrap();
    (vm, topic, resource)
}

/// `follow_key` options that follow `topic`.
fn following(topic: &State<String>, log: &Arc<StartLog<String>>) -> FollowKeyOptions<String> {
    FollowKeyOptions::new(with!(topic => move || topic.get())).start_log(log)
}

/// Disposes `vm`, opens the gates of `loads` and waits until the starts in
/// `log` and the loads returned.
fn tear_down(vm: &ComponentVm, loads: &Loads, log: &StartLog<String>) {
    vm.dispose().unwrap();
    loads.release();
    wait_until("the starts and the loads returned", || {
        log.running() == 0 && loads.active() == 0
    });
}

// ── The options (§4.6) ───────────────────────────────────────────────────────

#[test]
fn follow_key_options_start_from_the_defaults_and_set_each_field() {
    // §4.6: `auto_load` false, `cancel_when_disabled`, `retry_on_enable` and
    // `resume_cancelled_first_load` true, `PartialEq` equality
    let defaults = FollowKeyOptions::new(|| 1);
    assert_eq!((defaults.key)(), 1);
    assert!(defaults.enabled.is_none() && defaults.equals.is_none());
    assert!(!defaults.auto_load);
    assert!(defaults.cancel_when_disabled && defaults.retry_on_enable);
    assert!(defaults.resume_cancelled_first_load);
    let set = FollowKeyOptions::new(|| 1)
        .enabled(|| false)
        .auto_load(true)
        .cancel_when_disabled(false)
        .retry_on_enable(false)
        .resume_cancelled_first_load(false)
        .equals(|a: &i32, b: &i32| a != b);
    assert!(!(set.enabled.as_ref().unwrap())());
    assert!(set.auto_load);
    assert!(!set.cancel_when_disabled && !set.retry_on_enable);
    assert!(!set.resume_cancelled_first_load);
    assert!((set.equals.as_ref().unwrap())(&1, &2));
    let keyed = KeyedResourceOptions::new(|| 1, |key: i32, _| Ok(key));
    assert!(keyed.name.is_none() && keyed.cleanup_value.is_none());
    assert_eq!(keyed.retention, AsyncResourceRetention::DiscardPrevious);
    assert!(!keyed.driver.auto_load && keyed.driver.cancel_when_disabled);
    assert_eq!((keyed.load)(2, CancellationToken::new()), Ok(2));
}

// ── keyed_resource (keyed.test.ts, keyedResource) ────────────────────────────

#[test]
fn keyed_resource_is_a_member_named_after_its_owner_on_its_hub() {
    // R11.1, R14.1, R14.5 (prototype: keyed keyedResource case 1)
    let _serial = serial();
    let owner = Owner::new(false);
    let query = &owner.query;
    assert_eq!(query.name(), "owner:resource");
    assert_eq!(query.hint(), "");
    let ids: Vec<usize> = walk(&owner.vm)
        .unwrap()
        .iter()
        .map(TreeNodeRef::id)
        .collect();
    assert_eq!(
        ids,
        [owner.vm.id(), query.id()],
        "a walk yields the resource"
    );
    owner.vm.construct().unwrap();
    assert_eq!(query.status(), ConstructionStatus::Constructed);
    let recorder = owner.vm.hub().record(64);
    let handle = owner.load();
    owner.finish();
    join(handle);
    let states: Vec<String> = names(&recorder)
        .into_iter()
        .filter(|name| name.ends_with(".state"))
        .collect();
    assert_eq!(states, ["owner:resource.state", "owner:resource.state"]);
    owner.vm.dispose().unwrap();
    assert_eq!(query.status(), ConstructionStatus::Disposed);
}

#[test]
fn keyed_resource_without_auto_load_loads_on_demand_and_the_latest_key_wins() {
    // R14.1, R14.4 rules 2 and 5, R14.5 (prototype: keyed keyedResource case 2)
    let _serial = serial();
    let owner = Owner::with(Loads::stubborn(), |options| options);
    owner.vm.construct().unwrap();
    assert!(owner.loads.keys().is_empty() && owner.starts().is_empty());
    let handle = owner.load();
    owner.loads.open(0, Ok("data(t1)".to_string()));
    join(handle);
    assert_eq!(owner.text(), "data(t1)");
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    owner.set_topic("t3");
    owner.loads.wait_calls(3);
    assert_eq!(owner.loads.keys(), ["t1", "t2", "t3"]);
    assert_eq!(
        owner.log.starts(),
        [("t2".to_string(), Reload), ("t3".to_string(), Reload)]
    );
    owner.loads.open(2, Ok("data(t3)".to_string()));
    owner.settle();
    owner.loads.open(1, Ok("data(t2)".to_string()));
    wait_until("the superseded load returned", || owner.loads.active() == 0);
    assert_eq!(owner.text(), "data(t3)", "a superseded load is ignored");
}

#[test]
fn keyed_resource_with_auto_load_loads_at_construct_and_its_state_is_tracked() {
    // R12.1, R14.4 rule 1, R15.1 (prototype: keyed keyedResource case 3)
    let _serial = serial();
    let owner = Owner::new(true);
    let query = owner.query.clone();
    let status_text = owner
        .vm
        .reactive()
        .computed("status_text", move || match query.state() {
            AsyncResourceState::Ready { value } => format!("ready:{value}"),
            state => format!("{:?}", state.status()),
        })
        .unwrap();
    activate(&owner.vm);
    let recorder = owner.vm.hub().record(64);
    owner.vm.construct().unwrap();
    assert_eq!(owner.log.starts(), [("t1".to_string(), Load)]);
    owner.finish();
    wait_until("the computed was announced", || {
        names(&recorder).contains(&"owner.status_text".to_string())
    });
    assert_eq!(status_text.get(), "ready:data(t1)");
}

#[test]
fn keyed_resource_takes_its_name_retention_and_cleanup_from_the_options() {
    // R14.1: `options.name`, `retention` and `cleanup_value`
    let _serial = serial();
    let cleaned = Log::new();
    let owner = Owner::with(Loads::default(), |options| {
        options
            .name("custom")
            .retention(AsyncResourceRetention::RetainPrevious)
            .cleanup_value(with!(cleaned => move |value: String| cleaned.push(value)))
            .auto_load(true)
    });
    assert_eq!(owner.query.name(), "custom");
    owner.vm.construct().unwrap();
    owner.finish();
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    assert_eq!(owner.query.value().as_deref(), Some("data(t1)"));
    owner.finish();
    assert_eq!(owner.text(), "data(t2)");
    assert_eq!(cleaned.take(), ["data(t1)"]);
}

#[test]
fn keyed_resource_after_the_disposal_started_is_disposed_and_installs_no_driver() {
    // R11.4, R12.2 (prototype: helpers.ts keyedResource)
    let _serial = serial();
    let vm = ComponentVm::new("owner");
    vm.dispose().unwrap();
    let log = StartLog::new();
    let query = vm
        .reactive()
        .keyed_resource(
            KeyedResourceOptions::new(|| 1, |key: i32, _| Ok(key))
                .auto_load(true)
                .start_log(&log),
        )
        .unwrap();
    assert_eq!(query.status(), ConstructionStatus::Disposed);
    assert!(!log.installed());
}

#[test]
fn keyed_resource_inside_a_computed_returns_the_write_error_and_builds_nothing() {
    // R5.7, R16.7: the frame fails, and no member is registered
    let _serial = serial();
    let vm = ComponentVm::new("owner");
    let reactive = vm.reactive();
    let refused = Arc::new(AtomicBool::new(false));
    let builds = reactive
        .computed(
            "builds",
            with!(reactive, refused => move || {
                let built = reactive.keyed_resource(KeyedResourceOptions::new(|| 1, |key: i32, _| Ok(key)));
                refused.store(is_write(&built), Ordering::SeqCst);
                1
            }),
        )
        .unwrap();
    activate(&vm);
    assert!(is_write(&builds.try_get()));
    assert!(refused.load(Ordering::SeqCst));
    let ids: Vec<usize> = walk(&vm).unwrap().iter().map(TreeNodeRef::id).collect();
    assert_eq!(ids, [vm.id()]);
}

#[test]
fn keyed_resource_a_panicking_key_fails_that_load_with_its_text() {
    // R14.1: the loader reads `key()` when the load starts
    let _serial = serial();
    let vm = ComponentVm::new("owner");
    let topic = vm
        .reactive()
        .observable("topic", "bad".to_string())
        .unwrap();
    let loads = Loads::default();
    let query = vm
        .reactive()
        .keyed_resource(KeyedResourceOptions::new(
            with!(topic => move || {
                let topic = topic.get();
                assert!(topic != "bad", "bad topic");
                topic
            }),
            with!(loads => move |key, token| loads.call(key, token)),
        ))
        .unwrap();
    vm.construct().unwrap();
    join(query.load_async());
    assert_eq!(query.resource_status(), AsyncResourceStatus::Error);
    assert_eq!(
        query.error(),
        Some(VmxError::Other("bad topic".to_string()))
    );
    assert!(loads.keys().is_empty());
    vm.dispose().unwrap();
}

#[test]
fn keyed_resource_the_loader_reports_the_key_of_its_load() {
    // R14.1, R14.3, R14.4 rules 1 and 4: a key that a drain entry writes
    // after the Loading entry, before the loader starts, is the started key,
    // so the enable loads nothing (Swift #3081 testTheLoaderReportsTheKeyOfItsLoad)
    let _serial = serial();
    let owner = Owner::new(false);
    owner.vm.construct().unwrap();
    owner.set_hidden(true);
    let (query, topic) = (owner.query.clone(), owner.topic.clone());
    owner
        .vm
        .reactive()
        .effect(move || {
            if query.resource_status() == AsyncResourceStatus::Loading && topic.get() == "t1" {
                topic.set("t2".to_string()).unwrap();
            }
            None
        })
        .detach();
    let handle = owner.load();
    assert_eq!(owner.loads.keys(), ["t2"]);
    owner.finish();
    join(handle);
    owner.set_hidden(false);
    assert!(owner.starts().is_empty(), "t2 is the started key");
}

// ── follow_key and the destruct and construct cycle (keyed.test.ts) ──────────

#[test]
fn follow_key_disabling_cancels_a_load_in_flight_and_enabling_reloads_it() {
    // R14.4 rules 1 and 3 (prototype: keyed followKey case 1)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    assert_eq!(owner.status(), AsyncResourceStatus::Loading);
    owner.set_hidden(true);
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    owner.set_hidden(false);
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t1", "t1"]);
    assert_eq!(
        owner.log.starts(),
        [("t1".to_string(), Load), ("t1".to_string(), Load)]
    );
}

#[test]
fn follow_key_a_key_change_while_disabled_loads_the_new_key_at_the_enable() {
    // R14.4 rules 1 and 4 (prototype: keyed followKey case 2)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.set_hidden(true);
    owner.set_topic("t2");
    assert_eq!(owner.starts(), ["t1"]);
    owner.set_hidden(false);
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t1", "t2"]);
    assert_eq!(owner.starts(), ["t1", "t2"]);
}

#[test]
fn follow_key_destruct_cancels_a_load_and_construct_starts_it_again_also_with_a_new_key() {
    // R13.1 step 5, R13.2 step 3, R14.4 rules 1, 3 and 4 (prototype: keyed
    // followKey case 3)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.vm.destruct().unwrap();
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t1", "t1"]);
    owner.finish();
    owner.vm.destruct().unwrap();
    owner.set_topic("t3");
    assert_eq!(
        owner.starts(),
        ["t1", "t1"],
        "a stopped driver does not follow the key"
    );
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(3);
    assert_eq!(owner.loads.keys(), ["t1", "t1", "t3"]);
}

#[test]
fn follow_key_an_error_reloads_at_the_enable_and_cancel_when_disabled_false_keeps_the_load() {
    // R14.4 rules 1 and 3, R14.6 (prototype: keyed followKey case 4)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.fail();
    assert_eq!(owner.status(), AsyncResourceStatus::Error);
    owner.set_hidden(true);
    owner.set_hidden(false);
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t1", "t1"]);
    assert_eq!(
        owner.log.starts(),
        [("t1".to_string(), Load), ("t1".to_string(), Reload)]
    );

    let keep = Owner::with(Loads::default(), |options| {
        options.auto_load(true).cancel_when_disabled(false)
    });
    keep.vm.construct().unwrap();
    keep.loads.wait_calls(1);
    keep.set_hidden(true);
    assert_eq!(keep.status(), AsyncResourceStatus::Loading);
    assert_eq!(keep.loads.live().len(), 1);
}

#[test]
fn follow_key_a_panicking_key_keeps_the_previous_key_and_is_reported_once() {
    // R14.2, R14.4 rule 6, R16.5 (prototype: keyed followKey case 5)
    let _serial = serial();
    let vm = ComponentVm::new("fragile");
    let reactive = vm.reactive();
    let page = reactive.observable("page", 1).unwrap();
    let loaded: Log<i32> = Log::default();
    let resource = reactive
        .member_with(|hub, dispatcher| {
            AsyncResourceVm::with_services(
                "resource",
                hub,
                dispatcher,
                with!(page, loaded => move |_| {
                    loaded.push(page.peek());
                    Ok(page.peek())
                }),
            )
        })
        .unwrap();
    let log = StartLog::new();
    reactive
        .follow_key(
            &resource,
            FollowKeyOptions::new(with!(page => move || {
                let page = page.get();
                assert!(page >= 0, "bad page");
                page
            }))
            .auto_load(true)
            .start_log(&log),
        )
        .detach();
    vm.construct().unwrap();
    wait_until("the first load", || log.running() == 0);
    for value in [-1, -2, 2] {
        page.set(value).unwrap();
        wait_until("the starts", || log.running() == 0);
    }
    assert_eq!(loaded.take(), [1, 2]);
    assert_eq!(log.keys(), [1, 2]);
    assert_eq!(reports_with("bad page"), 1);
    vm.dispose().unwrap();
}

#[test]
fn follow_key_a_panicking_enabled_reads_false_and_is_reported_once() {
    // R14.3 (a panicking `enabled()` reads false), R14.4 rules 3 and 6
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let mode = vm.reactive().observable("mode", 0).unwrap();
    let log = StartLog::new();
    vm.reactive()
        .follow_key(
            &resource,
            following(&topic, &log)
                .enabled(with!(mode => move || {
                    let mode = mode.get();
                    assert!(mode >= 0, "bad mode");
                    mode == 0
                }))
                .auto_load(true),
        )
        .detach();
    vm.construct().unwrap();
    loads.wait_calls(1);
    mode.set(-1).unwrap();
    assert_eq!(
        resource.resource_status(),
        AsyncResourceStatus::Idle,
        "rule 3"
    );
    mode.set(-2).unwrap();
    assert_eq!(reports_with("bad mode"), 1);
    wait_until("the start finished", || log.running() == 0);
    mode.set(0).unwrap();
    assert_eq!(
        log.keys(),
        ["t1", "t1"],
        "the enable reloads the cancelled load"
    );
    mode.set(-3).unwrap();
    assert_eq!(reports_with("bad mode"), 1, "a new transition into error");
    tear_down(&vm, &loads, &log);
}

#[test]
fn follow_key_a_write_inside_key_fails_the_frame_and_applies_no_rule() {
    // R16.5, R16.7: the frame's failure is reported, and the driver keeps
    // its key and its enable (Swift #3081 testAFailedFrameChangesNothing)
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let other = vm.reactive().observable("other", 0).unwrap();
    let log = StartLog::new();
    vm.reactive()
        .follow_key(
            &resource,
            FollowKeyOptions::new(with!(topic, other => move || {
                let topic = topic.get();
                if topic == "bad" {
                    let _ = other.set(1);
                }
                topic
            }))
            .start_log(&log),
        )
        .detach();
    vm.construct().unwrap();
    let load = resource.load_async();
    loads.wait_calls(1);
    loads.finish_live();
    join(load);
    topic.set("bad".to_string()).unwrap();
    assert!(log.keys().is_empty(), "no rule applies");
    assert_eq!(reports_with("inside an evaluation frame"), 1);
    assert_eq!(other.peek(), 0, "the write was refused");
    topic.set("t2".to_string()).unwrap();
    assert_eq!(log.keys(), ["t2"]);
    tear_down(&vm, &loads, &log);
}

#[test]
fn follow_key_on_a_resource_that_is_not_idle_reloads_at_its_first_enable() {
    // R14.3: an unset started key differs from every key
    let _serial = serial();
    let loads = Loads::default();
    let vm = ComponentVm::new("owner");
    let reactive = vm.reactive();
    let topic = reactive.observable("topic", "t1".to_string()).unwrap();
    let resource = reactive
        .member_with(|hub, dispatcher| {
            AsyncResourceVm::with_initial_value(
                "resource",
                "",
                hub,
                dispatcher,
                with!(topic, loads => move |token| loads.call(topic.peek(), token)),
                "seed".to_string(),
                AsyncResourceRetention::DiscardPrevious,
                None,
            )
        })
        .unwrap();
    let log = StartLog::new();
    reactive
        .follow_key(&resource, following(&topic, &log))
        .detach();
    vm.construct().unwrap();
    assert_eq!(log.starts(), [("t1".to_string(), Reload)]);
    loads.wait_calls(1);
    tear_down(&vm, &loads, &log);
}

#[test]
fn follow_key_takes_the_key_of_a_consumer_load_at_its_loading_entry() {
    // R14.3: a follow_key driver reads `key()` when the resource enters
    // Loading, whoever started the load; rule 1 then finds the same key
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let hidden = vm.reactive().observable("hidden", false).unwrap();
    let log = StartLog::new();
    let handle = vm.reactive().follow_key(
        &resource,
        following(&topic, &log).enabled(with!(hidden => move || !hidden.get())),
    );
    vm.construct().unwrap();
    let load = resource.load_async();
    loads.wait_calls(1);
    loads.finish_live();
    join(load);
    hidden.set(true).unwrap();
    hidden.set(false).unwrap();
    assert!(log.keys().is_empty(), "t1 is the started key");
    topic.set("t2".to_string()).unwrap();
    assert_eq!(log.keys(), ["t2"]);
    drop(handle);
    tear_down(&vm, &loads, &log);
}

#[test]
fn follow_key_handle_removes_the_driver_once_and_cancels_its_load() {
    // R12.10, R14.4 rule 3 at the stop
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let log = StartLog::new();
    let handle = vm
        .reactive()
        .follow_key(&resource, following(&topic, &log).auto_load(true));
    vm.construct().unwrap();
    loads.wait_calls(1);
    handle.dispose();
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
    handle.dispose();
    drop(handle);
    wait_until("the start finished", || log.running() == 0);
    topic.set("t2".to_string()).unwrap();
    assert_eq!(log.keys(), ["t1"]);
    tear_down(&vm, &loads, &log);
}

#[test]
fn follow_key_after_the_disposal_started_returns_an_inert_handle() {
    // R12.2, R12.10
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    vm.dispose().unwrap();
    let log = StartLog::new();
    let handle = vm
        .reactive()
        .follow_key(&resource, following(&topic, &log).auto_load(true));
    assert!(handle.is_inert());
    assert!(!log.installed());
}

#[test]
fn follow_key_registered_in_the_construct_hook_is_removed_with_that_construct() {
    // R12.10: one copy runs after a destruct and a construct
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let log = StartLog::new();
    let reactive = vm.reactive();
    vm.on_construct(with!(reactive, resource, topic, log => move || {
        reactive.follow_key(&resource, following(&topic, &log).auto_load(true)).detach();
        Ok(())
    }));
    vm.construct().unwrap();
    loads.wait_calls(1);
    loads.finish_live();
    wait_until("the first start", || log.running() == 0);
    vm.destruct().unwrap();
    vm.construct().unwrap();
    // The new driver finds the resource Ready: an unset started key (R14.3).
    assert_eq!(log.keys(), ["t1", "t1"]);
    loads.wait_calls(2);
    topic.set("t2".to_string()).unwrap();
    assert_eq!(log.keys(), ["t1", "t1", "t2"], "one driver follows the key");
    tear_down(&vm, &loads, &log);
}

// ── Rapid key changes (attack-r1-keyed) ──────────────────────────────────────

#[test]
fn kr1_two_key_changes_inside_one_drain_start_one_load_with_the_latest_key() {
    // R12.11, R14.4 rule 2 (prototype: attack-r1-keyed KR1)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    let topic = owner.topic.clone();
    let id = owner.vm.id();
    let _bump = owner.vm.hub().subscribe(move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == id && message.property_name == "topic" && topic.peek() == "t2" {
                topic.set("t3".to_string()).unwrap();
            }
        }
    });
    owner.set_topic("t2");
    assert_eq!(owner.starts(), ["t1", "t3"]);
}

#[test]
fn kr2_superseded_loads_that_resolve_late_never_replace_the_latest_and_are_cleaned_up() {
    // R14.4 rule 2, spec/23 §6 (prototype: attack-r1-keyed KR2)
    let _serial = serial();
    let cleaned: Arc<Mutex<Vec<String>>> = Arc::default();
    let owner = Owner::with(Loads::stubborn(), |options| {
        options
            .auto_load(true)
            .cleanup_value(with!(cleaned => move |value: String| lock(&cleaned).push(value)))
    });
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    owner.set_topic("t3");
    owner.loads.wait_calls(3);
    assert_eq!(owner.loads.keys(), ["t1", "t2", "t3"]);
    owner.loads.open(2, Ok("data(t3)".to_string()));
    owner.settle();
    owner.loads.open(1, Ok("data(t2)".to_string()));
    owner.loads.open(0, Ok("data(t1)".to_string()));
    wait_until("the superseded values were cleaned", || {
        lock(&cleaned).len() == 2
    });
    assert_eq!(owner.text(), "data(t3)");
    let mut cleaned = lock(&cleaned).clone();
    cleaned.sort();
    assert_eq!(cleaned, ["data(t1)", "data(t2)"]);
    assert!(take_reports().is_empty());
}

#[test]
fn kr3_rapid_hide_and_show_while_loading_cancel_and_reload_and_the_last_load_wins() {
    // R14.4 rules 1 and 3 (prototype: attack-r1-keyed KR3)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    for hidden in [true, false, true, false] {
        owner.set_hidden(hidden);
    }
    assert_eq!(owner.starts(), ["t1", "t1", "t1"]);
    owner.loads.open_live(|_| Ok("third".to_string()));
    owner.settle();
    assert_eq!(owner.text(), "third");
}

#[test]
fn kr4_a_show_and_a_key_change_in_one_change_start_one_load_with_the_new_key() {
    // R7, R14.4 rule 1 (prototype: attack-r1-keyed KR4)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.set_hidden(true);
    owner
        .vm
        .reactive()
        .change(|| {
            owner.set_hidden(false);
            owner.set_topic("t2");
        })
        .unwrap();
    assert_eq!(owner.starts(), ["t1", "t2"]);
}

#[test]
fn kr5_a_hide_and_a_key_change_in_one_change_start_no_load_and_the_show_loads_the_new_key() {
    // R7, R14.4 rules 1, 3 and 4 (prototype: attack-r1-keyed KR5)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner
        .vm
        .reactive()
        .change(|| {
            owner.set_hidden(true);
            owner.set_topic("t2");
        })
        .unwrap();
    assert_eq!(owner.starts(), ["t1"]);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1", "t2"]);
}

#[test]
fn kr6_a_hide_and_a_show_inside_one_change_scope_cancel_and_reload_nothing() {
    // R6.5, R7 (prototype: attack-r1-keyed KR6)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner
        .vm
        .reactive()
        .change(|| {
            owner.set_hidden(true);
            owner.set_hidden(false);
        })
        .unwrap();
    assert_eq!(owner.starts(), ["t1"]);
    assert_eq!(owner.status(), AsyncResourceStatus::Loading);
    owner.finish();
    assert_eq!(owner.text(), "data(t1)");
}

#[test]
fn kr7_after_the_disposal_key_writes_start_nothing_and_nothing_is_reported() {
    // R13.3 steps 1 and 2 (prototype: attack-r1-keyed KR7)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.vm.dispose().unwrap();
    owner.settle();
    let _ = owner.topic.set("t2".to_string());
    let _ = owner.hidden.set(true);
    let _ = owner.hidden.set(false);
    assert_eq!(owner.starts(), ["t1"]);
    assert_eq!(owner.loads.keys(), ["t1"]);
    assert!(take_reports().is_empty());
}

/// A page key that compares by value (KR8).
#[derive(Clone, Debug, PartialEq)]
struct Page {
    page: i32,
}

#[test]
fn kr8_a_struct_key_under_partial_eq_does_not_reload_and_a_custom_equals_does() {
    // R14.4 rule 2, R19.1 (Rust note: `PartialEq` is structural)
    let _serial = serial();
    let starts = |custom: bool| {
        let vm = ComponentVm::new("paged");
        let reactive = vm.reactive();
        let page = reactive.observable("page", 1).unwrap();
        let viewers = reactive.observable("viewers", 1).unwrap();
        let log = StartLog::new();
        let mut options = KeyedResourceOptions::new(
            with!(page => move || Page { page: page.get() }),
            |key: Page, _| Ok(key.page),
        )
        .enabled(with!(viewers => move || viewers.get() > 0))
        .auto_load(true)
        .start_log(&log);
        if custom {
            options = options.equals(|_, _| false);
        }
        let _query = reactive.keyed_resource(options).unwrap();
        vm.construct().unwrap();
        wait_until("the first load", || log.running() == 0);
        viewers.set(2).unwrap();
        wait_until("the starts", || log.running() == 0);
        vm.dispose().unwrap();
        log.keys().len()
    };
    assert_eq!(starts(false), 1, "PartialEq: no reload");
    assert_eq!(
        starts(true),
        2,
        "an equality that reports a difference reloads once"
    );
}

#[test]
fn kr9_a_key_that_changes_and_changes_back_while_hidden_does_not_reload() {
    // R14.4 rules 1 and 4 (prototype: attack-r1-keyed KR9)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.set_hidden(true);
    owner.set_topic("t2");
    owner.set_topic("t1");
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"]);
    assert_eq!(owner.text(), "data(t1)");
}

#[test]
fn kr9b_a_load_cancelled_by_a_hide_reloads_at_the_show_also_after_a_key_round_trip() {
    // R14.4 rules 1 and 3 (prototype: attack-r1-keyed KR9b)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.set_hidden(true);
    owner.settle();
    owner.set_topic("t2");
    owner.set_topic("t1");
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1", "t1"]);
    owner.finish();
    assert_eq!(owner.text(), "data(t1)");
}

// ── Key errors, manual loads and observers (attack-r2-keyed) ─────────────────

#[test]
fn kd1_a_key_that_panics_at_the_first_evaluation_loads_once_it_returns_a_key() {
    // R14.3 (E needs a key), R14.4 rules 1 and 6 (prototype: attack-r2-keyed
    // KD1)
    let _serial = serial();
    let vm = ComponentVm::new("lazy");
    let reactive = vm.reactive();
    let ready = reactive.observable("ready", false).unwrap();
    let item = reactive.observable("item", "a".to_string()).unwrap();
    let log = StartLog::new();
    let query = reactive
        .keyed_resource(
            KeyedResourceOptions::new(
                with!(ready, item => move || {
                    assert!(ready.get(), "no key yet");
                    item.get()
                }),
                |key: String, _| Ok(format!("data({key})")),
            )
            .auto_load(true)
            .start_log(&log),
        )
        .unwrap();
    vm.construct().unwrap();
    assert_eq!(query.resource_status(), AsyncResourceStatus::Idle);
    assert!(log.keys().is_empty());
    ready.set(true).unwrap();
    wait_until("the load", || log.running() == 0);
    assert_eq!(log.keys(), ["a"]);
    assert_eq!(query.value().as_deref(), Some("data(a)"));
    assert_eq!(reports_with("no key yet"), 1);
    vm.dispose().unwrap();
}

#[test]
fn kd2_a_manual_load_while_disabled_clears_outdated() {
    // R14.3: every Loading entry clears `outdated` (prototype: attack-r2-keyed
    // KD2)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.set_hidden(true);
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    let handle = owner.load();
    owner.finish();
    join(handle);
    assert_eq!(owner.status(), AsyncResourceStatus::Ready);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"]);
    assert_eq!(owner.loads.keys(), ["t1", "t1"]);
}

/// When `owner.query` enters Loading with `topic` "t1", a hub observer of the
/// message writes "t2", and "t3" for "t2": a normalization that another part
/// of the app makes (KD3). It runs on the thread that publishes Loading.
fn normalize_on_loading(owner: &Owner) -> crate::Subscription {
    let query = owner.query.clone();
    let topic = owner.topic.clone();
    let id = query.id();
    owner.vm.hub().subscribe(move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == id
                && message.property_name == "state"
                && query.resource_status() == AsyncResourceStatus::Loading
            {
                let next = match topic.peek().as_str() {
                    "t1" => "t2",
                    "t2" => "t3",
                    _ => return,
                };
                topic.set(next.to_string()).unwrap();
            }
        }
    })
}

#[test]
fn kd3_a_key_written_by_an_observer_of_a_driver_started_loading_message_is_loaded_once() {
    // R14.3, R14.4 rule 2 (prototype: attack-r2-keyed KD3)
    let _serial = serial();
    let owner = Owner::new(true);
    let _normalize = normalize_on_loading(&owner);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    assert_eq!(
        owner.loads.keys(),
        ["t2"],
        "the first load used the written key"
    );
    assert_eq!(owner.starts(), ["t1"], "no second start");
    owner.finish();
    assert_eq!(owner.text(), "data(t2)");
}

#[test]
fn kd3c_the_observer_with_a_manual_load_at_top_level_loads_once() {
    // R14.3, R14.4 rule 2 (prototype: attack-r2-keyed KD3c; the manual
    // reload as Swift #3081 adds it: the resource started before, so rule 2
    // could fire)
    let _serial = serial();
    let owner = Owner::new(false);
    let _normalize = normalize_on_loading(&owner);
    owner.vm.construct().unwrap();
    let handle = owner.load();
    assert_eq!(owner.loads.keys(), ["t2"]);
    assert!(owner.starts().is_empty(), "no driver start");
    owner.finish();
    join(handle);
    assert_eq!(owner.text(), "data(t2)");
    let handle = owner.query.reload_async();
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t2", "t3"]);
    assert!(owner.starts().is_empty(), "no driver start for the reload");
    owner.finish();
    join(handle);
    assert_eq!(owner.text(), "data(t3)");
}

/// A key with a nested list (KD4).
#[derive(Clone, Debug, PartialEq)]
struct Filter {
    ids: Vec<String>,
}

#[test]
fn kd4_a_custom_equals_that_reports_a_difference_reloads_at_each_enable() {
    // R14.4 rule 1, R19.1 (prototype: attack-r2-keyed KD4; its R19.8 report is
    // in `equal_key_`)
    let _serial = serial();
    let vm = ComponentVm::new("filtered");
    let reactive = vm.reactive();
    let ids = reactive.observable("ids", vec![1, 2]).unwrap();
    let hidden = reactive.observable("hidden", false).unwrap();
    let log = StartLog::new();
    let _query = reactive
        .keyed_resource(
            KeyedResourceOptions::new(
                with!(ids => move || Filter { ids: ids.get().iter().map(i32::to_string).collect() }),
                |key: Filter, _| Ok(key.ids.len()),
            )
            .enabled(with!(hidden => move || !hidden.get()))
            .equals(|_, _| false)
            .auto_load(true)
            .start_log(&log),
        )
        .unwrap();
    vm.construct().unwrap();
    wait_until("the first load", || log.running() == 0);
    hidden.set(true).unwrap();
    hidden.set(false).unwrap();
    wait_until("the reload", || log.running() == 0);
    let loaded: Vec<String> = log.keys().iter().map(|key| key.ids.join(",")).collect();
    assert_eq!(loaded, ["1,2", "1,2"], "the equality decides");
    vm.dispose().unwrap();
}

#[test]
fn kd5_a_key_change_during_a_manual_load_reloads_with_the_new_key() {
    // R14.4 rule 2, spec/23 §6 (prototype: attack-r2-keyed KD5)
    let _serial = serial();
    let owner = Owner::new(false);
    owner.vm.construct().unwrap();
    let handle = owner.load();
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    assert_eq!(owner.loads.keys(), ["t1", "t2"]);
    assert_eq!(owner.log.starts(), [("t2".to_string(), Reload)]);
    join(handle);
    assert_eq!(
        owner.status(),
        AsyncResourceStatus::Loading,
        "the superseded load is ignored"
    );
    owner.finish();
    assert_eq!(owner.text(), "data(t2)");
}

#[test]
fn kd6_a_ready_resource_hidden_and_shown_with_the_same_key_is_not_reloaded() {
    // R14.4 rules 1 and 4 (prototype: attack-r2-keyed KD6)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.set_hidden(true);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"]);
}

// ── The policy options (R14.6) ───────────────────────────────────────────────

#[test]
fn policy_retry_on_enable_false_keeps_an_error_until_the_key_changes() {
    // R14.6 `retry_on_enable`, R14.4 rules 1 and 2
    let _serial = serial();
    let owner = Owner::with(Loads::default(), |options| {
        options.auto_load(true).retry_on_enable(false)
    });
    owner.vm.construct().unwrap();
    owner.fail();
    assert_eq!(owner.status(), AsyncResourceStatus::Error);
    owner.set_hidden(true);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"], "the Error alone starts no load");
    owner.set_topic("t2");
    assert_eq!(owner.starts(), ["t1", "t2"]);
}

#[test]
fn policy_resume_cancelled_first_load_false_keeps_a_cancelled_first_load_on_demand() {
    // R14.6 `resume_cancelled_first_load`, R14.4 rules 1 to 3
    let _serial = serial();
    let owner = Owner::with(Loads::default(), |options| {
        options.resume_cancelled_first_load(false)
    });
    owner.vm.construct().unwrap();
    let handle = owner.load();
    owner.set_hidden(true);
    join(handle);
    assert_eq!(
        owner.status(),
        AsyncResourceStatus::Idle,
        "the first load was cancelled"
    );
    owner.set_hidden(false);
    assert!(owner.starts().is_empty(), "no load at the enable");
    owner.set_topic("t2");
    assert!(owner.starts().is_empty(), "no load at a key change");
    let handle = owner.load();
    owner.set_topic("t3");
    assert_eq!(owner.log.starts(), [("t3".to_string(), Reload)]);
    owner.loads.wait_calls(3);
    join(handle);
    owner.finish();
    assert_eq!(owner.text(), "data(t3)");
}

#[test]
fn policy_resume_cancelled_first_load_false_still_marks_a_cancelled_reload_outdated() {
    // R14.6: the option changes only the case of a first load
    let _serial = serial();
    let owner = Owner::with(Loads::default(), |options| {
        options.resume_cancelled_first_load(false)
    });
    owner.vm.construct().unwrap();
    let handle = owner.load();
    owner.finish();
    join(handle);
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    owner.set_hidden(true);
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    owner.set_hidden(false);
    assert_eq!(
        owner.starts(),
        ["t2", "t2"],
        "the cancelled reload is outdated"
    );
}

#[test]
fn policy_the_default_resumes_a_cancelled_first_load_at_the_enable() {
    // R14.6 (default), R14.4 rules 1 and 3
    let _serial = serial();
    let owner = Owner::new(false);
    owner.vm.construct().unwrap();
    let handle = owner.load();
    owner.set_hidden(true);
    join(handle);
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.set_hidden(false);
    assert_eq!(owner.log.starts(), [("t1".to_string(), Load)]);
}

// ── A consumer reset (step 7) ────────────────────────────────────────────────

#[test]
fn reset_after_a_driver_load_starts_no_load_and_a_key_change_loads_the_new_key() {
    // #1622, ADR-0303; R14.4 rules 1 and 2 (inference: a reset is a consumer
    // cancel)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.query.reset();
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.set_hidden(true);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"]);
    owner.set_topic("t2");
    assert_eq!(
        owner.log.starts(),
        [("t1".to_string(), Load), ("t2".to_string(), Load)]
    );
    owner.finish();
    assert_eq!(owner.text(), "data(t2)");
}

#[test]
fn reset_during_a_driver_load_starts_no_load_and_a_key_change_loads_the_new_key() {
    // #1622, ADR-0303; R14.4 rules 1 and 2 (inference: a reset is a consumer
    // cancel)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.query.reset();
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    owner.set_hidden(true);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1"], "the reset is no disable");
    owner.set_topic("t2");
    assert_eq!(owner.starts(), ["t1", "t2"]);
    owner.finish();
    assert_eq!(owner.text(), "data(t2)");
}

// ── The error route (R14.7) ──────────────────────────────────────────────────

/// The texts that the load and the reload command's error streams receive.
fn error_logs(
    query: &AsyncResourceVm<String>,
) -> (Log, Log, crate::ValueSubscription, crate::ValueSubscription) {
    let (load, reload) = (Log::new(), Log::new());
    let on_load = query
        .load_command()
        .error_stream()
        .subscribe(with!(load => move |error| load.push(error.to_string())));
    let on_reload = query
        .reload_command()
        .error_stream()
        .subscribe(with!(reload => move |error| reload.push(error.to_string())));
    (load, reload, on_load, on_reload)
}

#[test]
fn error_route_panicking_subscribers_leave_both_error_streams_silent() {
    // R14.7, spec/03 §3.6: no subscriber failure rejects an intent; the hub
    // and the VM-local stream catch it, and it reaches no recorder
    let _serial = serial();
    let owner = Owner::new(true);
    let (load, reload, _on_load, _on_reload) = error_logs(&owner.query);
    let once = |text: &'static str| {
        let armed = AtomicBool::new(true);
        move || {
            if armed.swap(false, Ordering::SeqCst) {
                panic!("{text}");
            }
        }
    };
    let command = once("can_execute_changed subscriber");
    let _command = owner
        .query
        .load_command()
        .can_execute_changed()
        .subscribe(move |_| command());
    let local = once("property_changed subscriber");
    let _local = owner.query.property_changed().subscribe(move |_| local());
    owner.vm.construct().unwrap();
    owner.finish();
    assert_eq!(owner.text(), "data(t1)");
    assert!(load.take().is_empty() && reload.take().is_empty());
    assert!(
        take_reports().is_empty(),
        "the catches of the command's hub and of the VM-local stream reach the recorder 0 times"
    );
}

#[test]
fn error_route_a_loader_panic_on_a_load_start_reaches_the_load_command_once() {
    // R14.7: a Rust intent rejects only by a panic (inference)
    let _serial = serial();
    let loads = Loads::default();
    loads.panic_next();
    let owner = Owner::with(loads, |options| options.auto_load(true));
    let (load, reload, _on_load, _on_reload) = error_logs(&owner.query);
    owner.vm.construct().unwrap();
    owner.settle();
    assert_eq!(owner.log.starts(), [("t1".to_string(), Load)]);
    assert_eq!(load.take(), ["command panicked: loader exploded"]);
    assert!(reload.take().is_empty());
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    assert!(
        take_reports().is_empty(),
        "nothing reaches the stream-fed route"
    );
}

#[test]
fn error_route_a_loader_panic_on_a_reload_start_reaches_the_reload_command_once() {
    // R14.7: the command of the intent that the admission resolved
    let _serial = serial();
    let owner = Owner::new(true);
    let (load, reload, _on_load, _on_reload) = error_logs(&owner.query);
    owner.vm.construct().unwrap();
    owner.finish();
    owner.loads.panic_next();
    owner.set_topic("t2");
    owner.settle();
    assert_eq!(
        owner.log.starts(),
        [("t1".to_string(), Load), ("t2".to_string(), Reload)]
    );
    assert_eq!(reload.take(), ["command panicked: loader exploded"]);
    assert!(load.take().is_empty());
    assert_eq!(
        owner.status(),
        AsyncResourceStatus::Idle,
        "the panic restored the baseline, which a discarding reload emptied"
    );
    assert!(take_reports().is_empty());
}

#[test]
fn error_route_after_the_resource_is_disposed_nothing_is_sent() {
    // R14.7: a rejection after the resource's disposal is dropped
    let _serial = serial();
    let loads = Loads::default();
    loads.panic_next();
    let owner = Owner::with(loads, |options| options.auto_load(true));
    let (load, reload, _on_load, _on_reload) = error_logs(&owner.query);
    // The panic's rollback publishes Idle before the start's worker resumes
    // the panic; this observer disposes the resource then.
    let query = owner.query.clone();
    let _dispose = owner.query.property_changed().subscribe(move |name| {
        if name == "state" && query.resource_status() == AsyncResourceStatus::Idle {
            query.dispose().unwrap();
        }
    });
    owner.vm.construct().unwrap();
    owner.settle();
    assert_eq!(owner.query.status(), ConstructionStatus::Disposed);
    assert_eq!(owner.log.starts(), [("t1".to_string(), Load)]);
    assert!(load.take().is_empty() && reload.take().is_empty());
}

#[test]
fn error_route_the_command_route_skips_a_cancellation_and_a_disposed_command() {
    // R14.7, spec/04 §10.4: the fire-and-forget route that a driver's failed
    // start reuses
    let _serial = serial();
    let command = crate::AsyncRelayCommand::new(|_| Ok(()));
    let errors = Log::new();
    let _errors = command
        .error_stream()
        .subscribe(with!(errors => move |error| errors.push(error.to_string())));
    command.route_failure(VmxError::Cancelled);
    command.route_failure(VmxError::Other("failed".to_string()));
    command.dispose();
    command.route_failure(VmxError::Other("after the disposal".to_string()));
    assert_eq!(errors.take(), ["failed"]);
}

// ── Races of a start (steps 3 and 4) ─────────────────────────────────────────

#[test]
fn race_two_quick_key_changes_load_the_last_key_and_end_ready_for_it() {
    // R14.4 rules 2 and 5, spec/23 §6
    let _serial = serial();
    let owner = Owner::new(false);
    owner.vm.construct().unwrap();
    let handle = owner.load();
    owner.finish();
    join(handle);
    owner.set_topic("t2");
    owner.set_topic("t3");
    owner.quiesce();
    assert_eq!(owner.text(), "data(t3)");
    let starts = owner.starts();
    assert!(
        starts == ["t2", "t3"] || starts == ["t2"],
        "the second start, or a first load that already read t3: {starts:?}"
    );
}

#[test]
fn race_a_driver_start_cancelled_before_its_admission_enters_no_loading() {
    // Steps 3 and 4: the admission refuses a start whose token is cancelled,
    // and resolves a refresh to a load from Idle; a start is pending only
    // until its admission
    let _serial = serial();
    let loads = Loads::default();
    let (vm, _topic, resource) = member_owner(&loads);
    let recorder = vm.hub().record(64);
    let cancelled = Arc::new(DriverStart::default());
    assert!(cancelled.cancel(), "a pending start is refused");
    resource.start_for_driver(Arc::clone(&cancelled));
    wait_until("the refused start finished", || cancelled.is_finished());
    assert!(!cancelled.is_pending());
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
    assert!(names(&recorder).is_empty(), "no Loading was published");
    let start = Arc::new(DriverStart::default());
    assert!(start.is_pending());
    resource.start_for_driver(Arc::clone(&start));
    loads.wait_calls(1);
    assert!(
        !start.is_pending() && !start.is_finished(),
        "admitted, in flight"
    );
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Loading);
    loads.finish_live();
    wait_until("the start finished", || start.is_finished());
    assert_eq!(resource.value().as_deref(), Some("data(t1)"));
    // An admitted start is not refused, and its operation is the resource's
    // to cancel; the cancel reports whether an operation was Loading.
    assert!(!resource.cancel_loading(), "nothing is Loading");
    let start = Arc::new(DriverStart::default());
    resource.start_for_driver(Arc::clone(&start));
    loads.wait_calls(2);
    assert!(!start.cancel() && start.is_cancelled());
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Loading);
    assert!(resource.cancel_loading());
    wait_until("the cancelled start finished", || start.is_finished());
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
    assert_eq!(loads.keys(), ["t1", "t1"]);
    vm.dispose().unwrap();
}

/// A disable right after the first start that `auto_load` makes: the start
/// is refused or cancelled, the resource ends Idle, and the next enable
/// loads the same key once. With `held`, the start waits before its
/// admission until after the disable, so it is refused and calls no loader.
fn disable_right_after_the_first_start(held: bool, configure: impl FnOnce(Options) -> Options) {
    let owner = Owner::with(Loads::default(), |options| {
        configure(options.auto_load(true))
    });
    let hold = held.then(admission_hold::hold);
    owner.vm.construct().unwrap();
    owner.set_hidden(true);
    drop(hold);
    owner.settle();
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    assert!(owner.loads.live().is_empty());
    if held {
        assert!(
            owner.loads.keys().is_empty(),
            "the refused start loads nothing"
        );
    }
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1", "t1"]);
    owner.finish();
    assert_eq!(owner.text(), "data(t1)");
    assert_eq!(owner.starts(), ["t1", "t1"]);
}

#[test]
fn race_a_disable_right_after_the_first_start_cancels_it_and_the_enable_loads_once() {
    // R14.4 rules 1, 3 and 5 (steps 3 and 4)
    let _serial = serial();
    disable_right_after_the_first_start(false, |options| options);
}

#[test]
fn race_a_disable_right_after_the_first_start_without_resuming_loads_once_with_auto_load() {
    // R14.6 `resume_cancelled_first_load` false, R14.4 rules 1 and 3
    let _serial = serial();
    disable_right_after_the_first_start(false, |options| {
        options.resume_cancelled_first_load(false)
    });
}

#[test]
fn race_a_disable_before_the_first_admission_refuses_the_start_and_the_enable_loads_once() {
    // Steps 3 and 4, with the start held before its admission
    let _serial = serial();
    disable_right_after_the_first_start(true, |options| options);
}

#[test]
fn race_a_disable_before_the_first_admission_without_resuming_loads_once_with_auto_load() {
    // R14.6, steps 3 and 4, with the start held before its admission
    let _serial = serial();
    disable_right_after_the_first_start(true, |options| options.resume_cancelled_first_load(false));
}

#[test]
fn race_a_disable_refuses_every_start_that_waits_for_its_admission() {
    // R14.4 rule 3: two quick key changes make two starts; the disable
    // refuses both, and the enable reloads the latest key once
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    let hold = admission_hold::hold();
    owner.set_topic("t2");
    owner.set_topic("t3");
    owner.set_hidden(true);
    drop(hold);
    owner.settle();
    assert_eq!(owner.text(), "data(t1)");
    assert_eq!(owner.loads.keys(), ["t1"], "no refused start loads");
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1", "t2", "t3", "t3"]);
    owner.finish();
    assert_eq!(owner.text(), "data(t3)");
}

#[test]
fn race_a_consumer_load_while_a_refused_start_waits_is_a_loading_entry() {
    // R14.3: only a start that was admitted and then cancelled makes its
    // Loading entries stale; a refused start never enters Loading
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    let hold = admission_hold::hold();
    owner.set_topic("t2");
    owner.set_hidden(true);
    let handle = owner.query.reload_async();
    owner.loads.wait_calls(2);
    owner.set_hidden(false);
    assert_eq!(
        owner.starts(),
        ["t1", "t2"],
        "the consumer's entry cleared outdated"
    );
    drop(hold);
    owner.finish();
    join(handle);
    assert_eq!(owner.text(), "data(t2)");
}

#[test]
fn race_a_refused_start_is_a_load_in_flight_also_after_a_key_round_trip() {
    // Step 6, R14.4 rules 1 and 3: a start that waits for its admission is a
    // load in flight; the disable refuses it and marks it outdated (KR9b)
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    let hold = admission_hold::hold();
    owner.set_topic("t2");
    owner.set_topic("t1");
    owner.set_hidden(true);
    drop(hold);
    owner.settle();
    assert_eq!(owner.loads.keys(), ["t1"]);
    owner.set_hidden(false);
    assert_eq!(owner.starts(), ["t1", "t2", "t1"], "the enable reloads");
}

#[test]
fn race_a_start_that_a_disable_cancelled_does_not_hide_the_next_starts_entry() {
    // R14.3: while a cancelled start's worker still runs (here in a value
    // cleanup), the Loading entry of the start that the enable makes counts
    let _serial = serial();
    let loads = Loads::default();
    let vm = ComponentVm::new("owner");
    let reactive = vm.reactive();
    let topic = reactive.observable("topic", "t1".to_string()).unwrap();
    let hidden = reactive.observable("hidden", false).unwrap();
    let (entered, in_cleanup) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let blocking = Mutex::new(Some((entered, released)));
    let cleanup: crate::AsyncResourceCleanup<String> = Arc::new(move |value: String| {
        let gate = if value == "data(t1)" {
            lock(&blocking).take()
        } else {
            None
        };
        if let Some((entered, released)) = gate {
            let _ = entered.send(());
            let _ = released.recv();
        }
    });
    let resource = reactive
        .member_with(|hub, dispatcher| {
            AsyncResourceVm::with_services_and_options(
                "resource",
                hub,
                dispatcher,
                with!(topic, loads => move |token| loads.call(topic.peek(), token)),
                AsyncResourceRetention::DiscardPrevious,
                Some(cleanup),
            )
        })
        .unwrap();
    let log = StartLog::new();
    reactive
        .follow_key(
            &resource,
            following(&topic, &log)
                .enabled(with!(hidden => move || !hidden.get()))
                .auto_load(true),
        )
        .detach();
    vm.construct().unwrap();
    loads.wait_calls(1);
    loads.finish_live();
    wait_until("the first load", || log.running() == 0);
    topic.set("t2".to_string()).unwrap();
    in_cleanup
        .recv_timeout(BOUND)
        .expect("the reload discards data(t1) on its worker");
    hidden.set(true).unwrap();
    assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
    hidden.set(false).unwrap();
    loads.wait_calls(2);
    loads.finish_live();
    wait_until("the enable's load", || log.running() == 1);
    release.send(()).unwrap();
    wait_until("the cancelled start", || log.running() == 0);
    assert_eq!(resource.value().as_deref(), Some("data(t2)"));
    topic.set("t1".to_string()).unwrap();
    assert_eq!(
        log.keys(),
        ["t1", "t2", "t2", "t1"],
        "t2 was the started key"
    );
    tear_down(&vm, &loads, &log);
}

/// Hides `owner` on a helper thread, whose disable stops between its marks
/// and the resource's cancel; runs `meanwhile`, then lets the disable end. The
/// helper thread holds the drain gate at the pause, so `meanwhile` runs as
/// after a refused wait for it (R18.2): its library operations do not wait.
fn disable_with_a_pause(owner: &Owner, meanwhile: impl FnOnce()) {
    let pause = disable_pause::install();
    let hidden = owner.hidden.clone();
    let hide = thread::spawn(move || hidden.set(true).unwrap());
    assert!(pause.reached(BOUND), "the disable reached the pause");
    take_library_gate(false);
    meanwhile();
    take_library_gate(true);
    drop(pause);
    wait_until("the hide returned", || hide.is_finished());
    hide.join().unwrap();
}

#[test]
fn race_a_stale_loading_message_between_the_marks_and_the_cancel_changes_nothing() {
    // R14.3, R14.4 rule 3: the guard of `loading_entered` skips a late
    // Loading message of the start that the disable cancelled
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    disable_with_a_pause(&owner, || {
        assert_eq!(owner.status(), AsyncResourceStatus::Loading);
        owner.query.notify_property_changed("state");
    });
    assert_eq!(owner.status(), AsyncResourceStatus::Idle);
    owner.settle();
    owner.set_hidden(false);
    assert_eq!(
        owner.starts(),
        ["t1", "t1"],
        "the cancelled load stays outdated"
    );
}

#[test]
fn race_a_loading_entry_between_the_marks_and_the_cancel_keeps_its_state() {
    // R14.3, R14.6: when nothing was in flight at the cancel, the marks go
    // back only when no Loading entry came meanwhile
    let _serial = serial();
    let owner = Owner::with(Loads::default(), |options| {
        options.resume_cancelled_first_load(false)
    });
    owner.vm.construct().unwrap();
    disable_with_a_pause(&owner, || {
        let handle = owner.load();
        owner.finish();
        join(handle);
    });
    assert_eq!(owner.text(), "data(t1)");
    owner.set_hidden(false);
    assert!(owner.starts().is_empty(), "the data is current");
    owner.set_topic("t2");
    assert_eq!(owner.starts(), ["t2"], "the resource started before");
}

#[test]
fn race_a_destruct_refuses_a_start_that_waits_for_its_admission() {
    // R13.2 step 3, R14.4 rules 1 and 3
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    let hold = admission_hold::hold();
    owner.set_topic("t2");
    owner.vm.destruct().unwrap();
    drop(hold);
    owner.settle();
    assert_eq!(owner.text(), "data(t1)");
    assert_eq!(owner.loads.keys(), ["t1"]);
    owner.vm.construct().unwrap();
    assert_eq!(
        owner.starts(),
        ["t1", "t2", "t2"],
        "the construct reloads it"
    );
}

#[test]
fn race_a_disable_after_the_load_settled_sets_no_mark() {
    // R14.4 rules 3 and 4: nothing was in flight, so the marks go back
    let _serial = serial();
    for resume in [true, false] {
        let owner = Owner::with(Loads::default(), |options| {
            options.auto_load(true).resume_cancelled_first_load(resume)
        });
        owner.vm.construct().unwrap();
        owner.finish();
        owner.set_hidden(true);
        owner.set_hidden(false);
        assert_eq!(owner.starts(), ["t1"], "no reload of current data");
        owner.set_topic("t2");
        assert_eq!(
            owner.starts(),
            ["t1", "t2"],
            "the resource still started before"
        );
    }
}

// ── The release (R17.1) ──────────────────────────────────────────────────────

#[test]
fn release_after_the_owner_is_disposed_neither_the_driver_nor_the_owner_is_kept_alive() {
    // R13.3, R17.1, step 11
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.vm.dispose().unwrap();
    owner.settle();
    assert!(!owner.log.driver_alive(), "the driver is released");
    let weak = owner.vm.core.downgrade();
    let (log, loads) = (Arc::clone(&owner.log), owner.loads.clone());
    drop(owner);
    wait_until("the loads returned", || loads.active() == 0);
    assert_eq!(log.running(), 0);
    assert!(weak.upgrade().is_none(), "the owner is not kept alive");
}

#[test]
fn release_the_driver_keeps_no_start_that_finished() {
    // R17: each start drops the finished starts that the driver kept
    let _serial = serial();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.finish();
    for topic in ["t2", "t3", "t4"] {
        owner.set_topic(topic);
        owner.finish();
    }
    assert_eq!(owner.starts(), ["t1", "t2", "t3", "t4"]);
    wait_until("the watchers dropped their starts", || {
        owner.log.held() <= 1
    });
    assert_eq!(owner.log.held(), 1, "only the last start is kept");
}

#[test]
fn release_a_removed_driver_drops_its_closures_and_its_observer() {
    // R12.10, R17.1, step 11
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let probe = Arc::new(());
    let log = StartLog::new();
    let handle = vm.reactive().follow_key(
        &resource,
        FollowKeyOptions::new(with!(topic, probe => move || {
            let _probe = &probe;
            topic.get()
        }))
        .enabled(with!(probe => move || Arc::strong_count(&probe) > 0))
        .start_log(&log),
    );
    vm.construct().unwrap();
    assert_eq!(Arc::strong_count(&probe), 3);
    handle.dispose();
    assert_eq!(
        Arc::strong_count(&probe),
        1,
        "key() and enabled() are dropped"
    );
    wait_until("the driver is dropped", || !log.driver_alive());
    let load = resource.load_async();
    loads.wait_calls(1);
    loads.finish_live();
    join(load);
    assert!(log.keys().is_empty());
    tear_down(&vm, &loads, &log);
}

// ── Inside an evaluation frame (R16.7) ───────────────────────────────────────

#[test]
fn follow_key_in_frame_returns_an_inert_handle_and_fails_the_frame() {
    // R12.10, R16.7: the computed's frame fails with the write error, and a
    // later key change starts no load
    let _serial = serial();
    let loads = Loads::default();
    let (vm, topic, resource) = member_owner(&loads);
    let reactive = vm.reactive();
    let log = StartLog::new();
    let inert = Arc::new(AtomicBool::new(false));
    let follows = reactive
        .computed(
            "follows",
            with!(reactive, resource, topic, log, inert => move || {
                let handle = reactive.follow_key(&resource, following(&topic, &log).auto_load(true));
                inert.store(handle.is_inert(), Ordering::SeqCst);
                1
            }),
        )
        .unwrap();
    vm.construct().unwrap();
    activate(&vm);
    assert!(matches!(follows.0.try_get(), Err(ReactiveError::Write(_))));
    assert!(is_write(&follows.try_get()));
    assert!(inert.load(Ordering::SeqCst));
    assert!(!log.installed());
    topic.set("t2".to_string()).unwrap();
    assert!(log.keys().is_empty() && loads.keys().is_empty());
    tear_down(&vm, &loads, &log);
}

// ── The report of an equal key (R19.8) ───────────────────────────────────────

/// Turns the diagnostics on; the reports that a test captures.
fn capture_reports() -> Log {
    let reports = Log::new();
    set_development_diagnostics(Some(true));
    set_report_sink(Some(Box::new(
        with!(reports => move |message: &str| reports.push(message)),
    )));
    reports
}

const EQUAL_KEY: &str = "ComponentVm: a keyed resource reloaded with a key that is structurally \
                         equal to the key of its last load, because its equals reported a \
                         difference; pass an equality that compares the nested values, or a \
                         primitive key";

#[test]
fn equal_key_a_reload_that_a_custom_equals_causes_is_reported_once_and_the_loads_stay() {
    // R19.8, R14.4 rule 2 (prototype: fix-r1 R19.8, for a custom `equals`)
    let _serial = serial();
    let reports = capture_reports();
    let owner = Owner::with(Loads::default(), |options| {
        options.auto_load(true).equals(|_, _| false)
    });
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    assert_eq!(reports.take(), [""; 0], "the first load follows no key");
    owner.set_topic("t2");
    owner.loads.wait_calls(2);
    assert_eq!(reports.take(), [""; 0], "another key");
    owner.query_again();
    assert_eq!(reports.take(), [EQUAL_KEY], "reported before the load");
    owner.loads.wait_calls(3);
    owner.query_again();
    assert_eq!(reports.take(), [""; 0], "once per class");
    owner.loads.wait_calls(4);
    assert_eq!(owner.starts(), ["t1", "t2", "t2", "t2"]);
}

#[test]
fn equal_key_under_partial_eq_an_equal_key_starts_no_load_and_reports_nothing() {
    // R19.8: no default-equality case in Rust
    let _serial = serial();
    let reports = capture_reports();
    let owner = Owner::new(true);
    owner.vm.construct().unwrap();
    owner.loads.wait_calls(1);
    owner.query_again();
    assert_eq!(owner.starts(), ["t1"]);
    assert_eq!(reports.take(), [""; 0]);
}

#[test]
fn equal_key_an_enable_is_reported_only_when_the_key_alone_starts_the_load() {
    // R19.8, R14.4 rule 1, R14.6 (prototype: attack-r2-keyed KD4): a cancelled
    // load and the retry of an Error start a load whatever the key is
    let _serial = serial();
    let reports = capture_reports();
    for failing in [false, true] {
        for retry in [false, true] {
            reset_reports();
            let owner = Owner::with(Loads::default(), |options| {
                let options = options.auto_load(true).equals(|_, _| false);
                options.retry_on_enable(retry)
            });
            owner.vm.construct().unwrap();
            owner.loads.wait_calls(1);
            if failing {
                owner
                    .loads
                    .open_live(|_| Err(VmxError::Other("no".to_string())));
                wait_until("the load failed", || owner.log.running() == 0);
                assert_eq!(owner.status(), AsyncResourceStatus::Error);
            }
            owner.set_hidden(true);
            owner.set_hidden(false);
            assert_eq!(owner.starts(), ["t1", "t1"], "the enable starts a load");
            let expected: &[&str] = if failing && !retry { &[EQUAL_KEY] } else { &[] };
            assert_eq!(reports.take(), expected, "failing {failing}, retry {retry}");
            owner.loads.wait_calls(2);
        }
    }
}

#[test]
fn equal_key_a_panicking_partial_eq_reports_nothing_and_the_load_starts() {
    // R19.8, R19.12: the check of the keys is contained
    #[derive(Clone)]
    struct Key(i32);
    impl PartialEq for Key {
        fn eq(&self, _: &Self) -> bool {
            panic!("the keys cannot be compared")
        }
    }
    let _serial = serial();
    let reports = capture_reports();
    let vm = ComponentVm::new("owner");
    let reactive = vm.reactive();
    let viewers = reactive.signal(1);
    let log = StartLog::new();
    let options = KeyedResourceOptions::new(
        with!(viewers => move || Key(viewers.get().min(1))),
        |key: Key, _| Ok(key.0),
    );
    let _query = reactive
        .keyed_resource(options.auto_load(true).equals(|_, _| false).start_log(&log))
        .unwrap();
    vm.construct().unwrap();
    wait_until("the first load", || log.running() == 0);
    viewers.set(2).unwrap();
    wait_until("the reload", || log.running() == 0);
    assert_eq!(log.keys().len(), 2);
    assert_eq!(reports.take(), [""; 0]);
    assert!(take_reports().is_empty());
    vm.dispose().unwrap();
}
