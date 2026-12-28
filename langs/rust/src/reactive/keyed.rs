//! Keyed resources of a view-model (phase 7, crate-private): the keyed
//! driver of an `AsyncResourceVm`, `keyed_resource`, which builds the
//! resource as a member and installs a driver for it, and `follow_key`,
//! which installs a driver for a resource that exists already. A driver
//! loads when it is first enabled, reloads when the key changes (the latest
//! start wins), and cancels a load in flight when it is disabled.
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R14.1 to R14.7, with R12.1, R12.2 and R12.10 (a constructed-kind reaction
//! and its registration), R13.2 step 3 and R13.3 step 2 (the disable rule at
//! the stop), R16.5 and R16.7 (failures and frames), R17.1 (the release), and
//! R19.8 (the report of an equal key). Rust has no subclasses, so `follow_key`
//! on the resource itself has no Rust case (R14.2).
//!
//! The driver is a reaction, so it follows the internal switch of native
//! tracking: with it off, `follow_key` installs nothing and returns an inert
//! handle, and `keyed_resource` builds and registers the resource but
//! installs no driver.
//!
//! Threads: a start runs on a worker (`AsyncResourceVm::start_for_driver`),
//! so the resource enters Loading after the start returns, and the Loading
//! observer runs on the thread that publishes Loading. The driver's state has
//! its own `Mutex`, which is never held while `key()`, `enabled()`, an
//! equality, a loader or a VMx operation runs. The driver itself runs on the
//! thread that holds the drain gate, as every reaction does (R18.5).

#[cfg(test)]
use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use super::reactions::{Body, Cleanup, Equals, Reaction, ReactionHandle};
use super::{
    assert_writable, compare_values, diagnostics, lock, native, payload_text, report_stream_fed,
    run_frame, untracked, vmx_error, Consumer, Equality, Failure, NodeOwner, NodeValue, Payload,
    Reactive, Value,
};
use crate::async_resource_vm::DriverStart;
#[cfg(test)]
use crate::async_resource_vm::StartIntent;
use crate::{
    AsyncResourceCleanup, AsyncResourceRetention, AsyncResourceStatus, AsyncResourceVm,
    CancellationToken, Dispatcher, PropertyChangedSubscription, VmxError, VmxResult,
};

/// `key()` of a driver (§4.6).
type KeyFn<K> = Arc<dyn Fn() -> K + Send + Sync>;
/// `enabled()` of a driver (§4.6).
type EnabledFn = Arc<dyn Fn() -> bool + Send + Sync>;
/// `load(key, token)` of a keyed resource (§4.6).
type LoadFn<K, T> = Arc<dyn Fn(K, CancellationToken) -> VmxResult<T> + Send + Sync>;
/// The slot through which a keyed resource's loader reaches its driver.
type DriverSlot<K, T, D> = OnceLock<Weak<KeyedDriver<K, T, D>>>;

// ── The options (§4.6) ───────────────────────────────────────────────────────

/// The options of `follow_key` (R14.2 to R14.6, §4.6), built with
/// [`FollowKeyOptions::new`] and the setters.
pub(crate) struct FollowKeyOptions<K> {
    /// The key of the resource's data (R14.3).
    pub(crate) key: KeyFn<K>,
    /// Whether the driver is enabled; always when `None` (R14.3).
    pub(crate) enabled: Option<EnabledFn>,
    /// Rule 1: a resource that has not started before loads at the enable.
    pub(crate) auto_load: bool,
    /// Rule 3: a disable cancels a load in flight.
    pub(crate) cancel_when_disabled: bool,
    /// R14.6: rule 1 reloads a resource in Error.
    pub(crate) retry_on_enable: bool,
    /// R14.6: rule 3 marks a cancelled first load outdated.
    pub(crate) resume_cancelled_first_load: bool,
    /// The key equality; `PartialEq` when `None` (R19.1).
    pub(crate) equals: Option<Equals<K>>,
    /// The log of the driver's starts, for the tests.
    #[cfg(test)]
    pub(crate) start_log: Option<Arc<StartLog<K>>>,
}

/// The setters of the driver's options, on [`FollowKeyOptions`] and, through
/// its `driver` field, on [`KeyedResourceOptions`].
macro_rules! driver_setters {
    ($($driver:ident)?) => {
        /// Sets `enabled()` (R14.3).
        pub(crate) fn enabled(mut self, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
            self$(.$driver)?.enabled = Some(Arc::new(enabled));
            self
        }

        /// Sets `auto_load` (R14.4 rule 1; false by default).
        pub(crate) fn auto_load(mut self, auto_load: bool) -> Self {
            self$(.$driver)?.auto_load = auto_load;
            self
        }

        /// Sets `cancel_when_disabled` (R14.4 rule 3; true by default).
        pub(crate) fn cancel_when_disabled(mut self, cancel: bool) -> Self {
            self$(.$driver)?.cancel_when_disabled = cancel;
            self
        }

        /// Sets `retry_on_enable` (R14.6; true by default).
        pub(crate) fn retry_on_enable(mut self, retry: bool) -> Self {
            self$(.$driver)?.retry_on_enable = retry;
            self
        }

        /// Sets `resume_cancelled_first_load` (R14.6; true by default).
        pub(crate) fn resume_cancelled_first_load(mut self, resume: bool) -> Self {
            self$(.$driver)?.resume_cancelled_first_load = resume;
            self
        }

        /// Sets the key equality (`PartialEq` by default, R19.1).
        pub(crate) fn equals(mut self, equals: impl Fn(&K, &K) -> bool + Send + Sync + 'static) -> Self {
            self$(.$driver)?.equals = Some(Arc::new(equals));
            self
        }

        /// Logs the driver's starts in `log` (tests only).
        #[cfg(test)]
        pub(crate) fn start_log(mut self, log: &Arc<StartLog<K>>) -> Self {
            self$(.$driver)?.start_log = Some(Arc::clone(log));
            self
        }
    };
}

impl<K> FollowKeyOptions<K> {
    /// The options with `key` and the defaults of §4.6.
    pub(crate) fn new(key: impl Fn() -> K + Send + Sync + 'static) -> Self {
        Self {
            key: Arc::new(key),
            enabled: None,
            auto_load: false,
            cancel_when_disabled: true,
            retry_on_enable: true,
            resume_cancelled_first_load: true,
            equals: None,
            #[cfg(test)]
            start_log: None,
        }
    }

    driver_setters!();
}

/// The options of `keyed_resource` (R14.1, §4.6): the driver's, plus the
/// load, the name, the retention and the value cleanup of the resource.
pub(crate) struct KeyedResourceOptions<K, T> {
    /// The fields of [`FollowKeyOptions`].
    pub(crate) driver: FollowKeyOptions<K>,
    /// Loads the value of a key (R14.1).
    pub(crate) load: LoadFn<K, T>,
    /// The resource's name; `<owner name>:resource` when `None`.
    pub(crate) name: Option<String>,
    pub(crate) retention: AsyncResourceRetention,
    pub(crate) cleanup_value: Option<AsyncResourceCleanup<T>>,
}

impl<K, T> KeyedResourceOptions<K, T> {
    /// The options with `key`, `load` and the defaults of §4.6.
    pub(crate) fn new(
        key: impl Fn() -> K + Send + Sync + 'static,
        load: impl Fn(K, CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    ) -> Self {
        Self {
            driver: FollowKeyOptions::new(key),
            load: Arc::new(load),
            name: None,
            retention: AsyncResourceRetention::DiscardPrevious,
            cleanup_value: None,
        }
    }

    driver_setters!(driver);

    /// Sets the resource's name.
    pub(crate) fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the resource's retention (spec/23).
    pub(crate) fn retention(mut self, retention: AsyncResourceRetention) -> Self {
        self.retention = retention;
        self
    }

    /// Sets the resource's value cleanup (spec/23).
    pub(crate) fn cleanup_value(mut self, cleanup: impl Fn(T) + Send + Sync + 'static) -> Self {
        self.cleanup_value = Some(Arc::new(cleanup));
        self
    }
}

// ── The helpers (R14.1, R14.2) ───────────────────────────────────────────────

impl<D: Dispatcher> Reactive<D> {
    /// A keyed resource (R14.1): an `AsyncResourceVm` member of this
    /// view-model, named `options.name` or `<owner name>:resource`, with the
    /// hint `""`, this view-model's hub and dispatcher, `retention` and
    /// `cleanup_value`. Each load reads `key()` untracked when its loader
    /// starts and runs `load` with it; a panicking `key()` fails that load
    /// with its text. A keyed driver follows `key()` and `enabled()` (R14.4,
    /// R14.6). The resource never loads at its own construct and never
    /// cancels at its own destruct (R14.5). The member is registered as
    /// [`Self::member`] does it; after the disposal started it is disposed at
    /// once and no driver is installed (R11.4, R12.2).
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error, and nothing is built (R16.7); the errors of
    /// [`Self::member_with`].
    pub(crate) fn keyed_resource<K: NodeValue, T: Clone + Send + Sync + 'static>(
        &self,
        options: KeyedResourceOptions<K, T>,
    ) -> VmxResult<AsyncResourceVm<T, D>> {
        assert_writable("keyed_resource()").map_err(vmx_error)?;
        let KeyedResourceOptions {
            driver,
            load,
            name,
            retention,
            cleanup_value,
        } = options;
        let name = name.unwrap_or_else(|| {
            let owner = self.core.upgrade().map(|core| core.name());
            format!("{}:resource", owner.unwrap_or_default())
        });
        // The loader tells the driver the key of each load (R14.3) through
        // a slot that holds the driver weakly.
        let slot: Arc<DriverSlot<K, T, D>> = Arc::default();
        let loader = {
            let key = Arc::clone(&driver.key);
            let slot = Arc::clone(&slot);
            move |token: CancellationToken| {
                let key = untracked(|| catch_unwind(AssertUnwindSafe(|| key())))
                    .map_err(|payload| VmxError::Other(payload_text(&*payload)))?;
                if let Some(driver) = slot.get().and_then(Weak::upgrade) {
                    driver.note_load_key(&key, &token);
                }
                load(key, token)
            }
        };
        let resource = self.member_with(|hub, dispatcher| {
            AsyncResourceVm::with_hint(name, "", hub, dispatcher, loader, retention, cleanup_value)
        })?;
        self.install_driver("keyed_resource()", &resource, driver, Some(&slot))
            .detach();
        Ok(resource)
    }

    /// A keyed driver for `resource`, which exists already (R14.2): its
    /// loader reads its own inputs, and the driver reads `key()` untracked
    /// when the resource enters Loading. Returns the handle that removes the
    /// driver (R12.10). Registration as `effect` (R12.2): inside an
    /// evaluation frame, which it marks failed (R16.7), after the disposal
    /// started, or with native tracking off, it installs nothing and returns
    /// an inert handle.
    pub(crate) fn follow_key<K: NodeValue, T: Clone + Send + Sync + 'static>(
        &self,
        resource: &AsyncResourceVm<T, D>,
        options: FollowKeyOptions<K>,
    ) -> ReactionHandle {
        self.install_driver("follow_key()", resource, options, None)
    }

    /// Registers the driver of `resource` as a constructed-kind reaction
    /// (R12.1). Its Loading observer subscribes before the reaction starts,
    /// so a load that the start makes is seen.
    fn install_driver<K: NodeValue, T: Clone + Send + Sync + 'static>(
        &self,
        what: &str,
        resource: &AsyncResourceVm<T, D>,
        options: FollowKeyOptions<K>,
        slot: Option<&DriverSlot<K, T, D>>,
    ) -> ReactionHandle {
        self.register_reaction(what, "keyedDriver", false, || {
            let driver = KeyedDriver::new(resource.clone(), options);
            driver.observe();
            if let Some(slot) = slot {
                let _ = slot.set(Arc::downgrade(&driver));
            }
            #[cfg(test)]
            if let Some(log) = &driver.start_log {
                let any: Arc<dyn Any + Send + Sync> = driver.clone();
                let _ = log.driver.set(Arc::downgrade(&any));
            }
            Box::new(DriverBody(driver))
        })
    }
}

// ── The driver (R14.3, R14.4) ────────────────────────────────────────────────

/// The switches of the rules (R14.4, R14.6).
#[derive(Clone, Copy)]
struct Policy {
    auto_load: bool,
    cancel_when_disabled: bool,
    retry_on_enable: bool,
    resume_cancelled_first_load: bool,
}

/// The driver's state (R14.3).
#[derive(Default)]
struct DriverData {
    /// The key of the last load that entered Loading; `None` differs from
    /// every key.
    started_key: Option<Value>,
    /// The key of the last evaluation whose `key()` returned (rule 6).
    last_key: Option<Value>,
    /// The resource entered Loading at least once, or it was not Idle at the
    /// installation; R14.6 can clear it.
    started_before: bool,
    /// Set when rule 3 cancels a load in flight; every Loading entry and
    /// every start clears it.
    outdated: bool,
    /// The load in flight is a first one: it entered Loading, or the driver
    /// started it, while the resource had not started before (R14.6).
    first_in_flight: bool,
    /// The effective enable E.
    effective: bool,
    /// `key()` and `enabled()` panicked at the last evaluation: each is
    /// reported once per transition into error (rule 6).
    key_failed: bool,
    enabled_failed: bool,
    /// The Loading entries acted on; the disable rule compares it.
    entries: u64,
    /// The driver's starts that had neither finished nor been cancelled at
    /// the last start.
    starts: Vec<Arc<DriverStart>>,
}

/// What one evaluation selects (R14.3): E and the key, the previous one when
/// `key()` panicked.
struct Selection {
    enabled: bool,
    key: Option<Value>,
}

/// The keyed driver of one resource (R14.3, R14.4). Its reaction's body
/// holds it; the Loading observer and a keyed resource's loader hold it
/// weakly, so it keeps no view-model alive.
struct KeyedDriver<K, T, D: Dispatcher> {
    resource: AsyncResourceVm<T, D>,
    policy: Policy,
    equality: Equality,
    /// `key()` and `enabled()`, until the release (R17.1).
    closures: Mutex<Option<(KeyFn<K>, Option<EnabledFn>)>>,
    /// The subscription to the resource's `state` announcements, until the
    /// release.
    observation: Mutex<Option<PropertyChangedSubscription>>,
    data: Mutex<DriverData>,
    #[cfg(test)]
    start_log: Option<Arc<StartLog<K>>>,
}

impl<K: NodeValue, T: Clone + Send + Sync + 'static, D: Dispatcher> KeyedDriver<K, T, D> {
    fn new(resource: AsyncResourceVm<T, D>, options: FollowKeyOptions<K>) -> Arc<Self> {
        let started_before = untracked(|| resource.resource_status()) != AsyncResourceStatus::Idle;
        let equality = match options.equals {
            Some(equals) => Equality::custom(move |a: &K, b: &K| equals(a, b)),
            None => Equality::partial_eq::<K>(),
        };
        Arc::new(Self {
            resource,
            policy: Policy {
                auto_load: options.auto_load,
                cancel_when_disabled: options.cancel_when_disabled,
                retry_on_enable: options.retry_on_enable,
                resume_cancelled_first_load: options.resume_cancelled_first_load,
            },
            equality,
            closures: Mutex::new(Some((options.key, options.enabled))),
            observation: Mutex::default(),
            data: Mutex::new(DriverData {
                started_before,
                ..DriverData::default()
            }),
            #[cfg(test)]
            start_log: options.start_log,
        })
    }

    /// Subscribes to the resource's Loading entries, holding the driver
    /// weakly.
    fn observe(self: &Arc<Self>) {
        let driver = Arc::downgrade(self);
        let subscription = self.resource.property_changed().subscribe(move |name| {
            if name == "state" {
                if let Some(driver) = driver.upgrade() {
                    driver.loading_entered();
                }
            }
        });
        let replaced = lock(&self.observation).replace(subscription);
        drop(replaced);
    }

    fn status(&self) -> AsyncResourceStatus {
        untracked(|| self.resource.resource_status())
    }

    /// R14.3: an entry into Loading, whoever started the load, sets "started
    /// before", clears `outdated` and takes `key()`, read untracked, as
    /// `started_key`; a keyed resource's loader then reports the exact key
    /// of its load (`note_load_key`). A `state` message counts only when the
    /// resource reads Loading at its delivery, and not while a start that
    /// was admitted and that the disable rule then cancelled still runs.
    fn loading_entered(&self) {
        if self.status() != AsyncResourceStatus::Loading {
            return;
        }
        let key = self.read_key();
        let replaced = {
            let mut data = lock(&self.data);
            // Checked under the lock that the disable rule sets its marks
            // with, after it marked the starts cancelled: an entry of such a
            // start that comes late changes nothing.
            let cancelled = data
                .starts
                .iter()
                .any(|start| !start.is_finished() && start.is_admitted() && start.is_cancelled());
            if cancelled {
                return;
            }
            data.first_in_flight = !data.started_before;
            data.started_before = true;
            data.outdated = false;
            data.entries += 1;
            key.and_then(|key| data.started_key.replace(key))
        };
        drop(replaced);
    }

    /// `key()` read untracked; `None` when it panics, which keeps the
    /// previous started key (rule 6) and reports nothing.
    fn read_key(&self) -> Option<Value> {
        let key = lock(&self.closures)
            .as_ref()
            .map(|(key, _)| Arc::clone(key))?;
        let read = untracked(|| catch_unwind(AssertUnwindSafe(|| key())));
        read.ok().map(|key| Arc::new(key) as Value)
    }

    /// R14.1, R14.3: a keyed resource's loader reports the key of its load.
    /// A load whose token is cancelled, superseded or cancelled, reports
    /// nothing.
    fn note_load_key(&self, key: &K, token: &CancellationToken) {
        let key: Value = Arc::new(key.clone());
        let replaced = {
            let mut data = lock(&self.data);
            if token.is_cancelled() {
                return;
            }
            data.started_key.replace(key)
        };
        drop(replaced);
    }

    // ── The reaction (R12.1, R14.4) ─────────────────────────────────────────

    /// The start (`first`) or a run: rule 1 when E turns true, rule 2 while
    /// it stays true, rule 3 when it turns false, and nothing while it stays
    /// false (rule 4). The rules run untracked, after the frame.
    fn run(&self, reaction: &Arc<Reaction>, first: bool) {
        let Some(Selection { enabled, key }) = self.select(reaction) else {
            return;
        };
        // A driver that another thread stopped meanwhile applies no rule.
        if !reaction.is_started() {
            return;
        }
        let was = std::mem::replace(&mut lock(&self.data).effective, enabled) && !first;
        let owner = &reaction.frame().owner;
        untracked(|| match (was, key) {
            (false, Some(key)) if enabled => self.enable(&key, owner),
            (true, Some(key)) if enabled => self.follow(&key, owner),
            (true, _) => self.disable(),
            _ => {}
        });
    }

    /// `enabled()` and `key()` in the driver's evaluation frame (R14.3),
    /// each panic caught on its own. A panicking `enabled()` reads false and
    /// a panicking `key()` keeps the previous key, each reported once per
    /// transition into error (rule 6, R16.5). `None` once released, or when a
    /// write, a registration or a cycle failed the frame (R16.7, R16.8): that
    /// failure is reported, and the driver keeps its state and applies no
    /// rule.
    fn select(&self, reaction: &Arc<Reaction>) -> Option<Selection> {
        let (key, enabled) = lock(&self.closures).clone()?;
        let run = run_frame(Consumer::Frame(Arc::clone(reaction.frame())), true, || {
            let enabled = enabled.map(|enabled| catch_unwind(AssertUnwindSafe(|| enabled())));
            (enabled, catch_unwind(AssertUnwindSafe(|| key())))
        });
        native::commit_deferred();
        let (enabled, key) = match (run.result, run.failed) {
            (Ok(selected), None) => selected,
            (Ok(_), Some(error)) => {
                report_stream_fed(Failure::Error(error));
                return None;
            }
            (Err(payload), _) => {
                report_stream_fed(Failure::Payload(payload));
                return None;
            }
        };
        let (on, enabled_panic) = match enabled {
            None => (true, None),
            Some(Ok(on)) => (on, None),
            Some(Err(payload)) => (false, Some(payload)),
        };
        let (key, key_panic): (Option<Value>, Option<Payload>) = match key {
            Ok(key) => (Some(Arc::new(key)), None),
            Err(payload) => (None, Some(payload)),
        };
        let (selection, replaced, report_enabled, report_key) = {
            let mut data = lock(&self.data);
            let report_enabled = enabled_panic.is_some() && !data.enabled_failed;
            data.enabled_failed = enabled_panic.is_some();
            let report_key = key_panic.is_some() && !data.key_failed;
            data.key_failed = key_panic.is_some();
            let replaced = key.and_then(|key| data.last_key.replace(key));
            let key = data.last_key.clone();
            let selection = Selection {
                enabled: on && key.is_some(),
                key,
            };
            (selection, replaced, report_enabled, report_key)
        };
        drop(replaced);
        for payload in [
            enabled_panic.filter(|_| report_enabled),
            key_panic.filter(|_| report_key),
        ]
        .into_iter()
        .flatten()
        {
            report_stream_fed(Failure::Payload(payload));
        }
        Some(selection)
    }

    /// True when `key` differs from the started key by the driver's
    /// equality; an unset started key differs from every key (R14.3).
    fn differs(&self, started: Option<&Value>, key: &Value) -> bool {
        started.is_none_or(|started| !compare_values(&self.equality, started, key))
    }

    /// R19.8: only the difference between `key` and the started key starts
    /// the next load. In development two keys that a custom equality finds
    /// different and `PartialEq` equal are reported; the load still runs.
    fn note_reload(&self, owner: &Arc<NodeOwner>, started: Option<&Value>, key: &Value) {
        if let (Equality::Custom(_), Some(started)) = (&self.equality, started) {
            diagnostics::note_equal_key::<K>(owner, started, key);
        }
    }

    /// Rule 1: a resource that has not started before loads only with
    /// `auto_load`; otherwise the driver loads when `outdated` is set, in
    /// Error unless `retry_on_enable` is false (R14.6), or when the key
    /// differs from the started key.
    fn enable(&self, key: &Value, owner: &Arc<NodeOwner>) {
        let (started_before, outdated, started) = {
            let data = lock(&self.data);
            (data.started_before, data.outdated, data.started_key.clone())
        };
        if !started_before {
            if self.policy.auto_load {
                self.start_load(key);
            }
            return;
        }
        let retry = self.policy.retry_on_enable && self.status() == AsyncResourceStatus::Error;
        let by_key = !outdated && !retry && self.differs(started.as_ref(), key);
        if by_key {
            self.note_reload(owner, started.as_ref(), key);
        }
        if outdated || retry || by_key {
            self.start_load(key);
        }
    }

    /// Rule 2: a resource that started before loads when the key differs
    /// from the started key; the latest start wins (spec/23 §6).
    fn follow(&self, key: &Value, owner: &Arc<NodeOwner>) {
        let (started_before, started) = {
            let data = lock(&self.data);
            (data.started_before, data.started_key.clone())
        };
        if started_before && self.differs(started.as_ref(), key) {
            self.note_reload(owner, started.as_ref(), key);
            self.start_load(key);
        }
    }

    /// Rule 3: with `cancel_when_disabled`, a load in flight is cancelled and
    /// marked outdated. Every start that has not finished is cancelled, and
    /// one that still waits for its admission is refused, so it enters no
    /// Loading. The marks are set before the resource is cancelled, so a
    /// Loading entry after the cancel clears them. When no start was refused
    /// and no operation was Loading, nothing was in flight: the marks go
    /// back, unless a Loading entry came meanwhile. With
    /// `resume_cancelled_first_load` false, a cancelled first load sets no
    /// mark, and the resource counts as one that has not started before
    /// (R14.6).
    fn disable(&self) {
        if !self.policy.cancel_when_disabled {
            return;
        }
        let starts = lock(&self.data).starts.clone();
        let mut refused = false;
        for start in starts.iter().filter(|start| !start.is_finished()) {
            refused |= start.cancel();
        }
        let saved = {
            let mut data = lock(&self.data);
            let saved = (data.outdated, data.started_before, data.entries);
            if data.first_in_flight && !self.policy.resume_cancelled_first_load {
                data.started_before = false;
            } else {
                data.outdated = true;
            }
            saved
        };
        #[cfg(test)]
        disable_pause::point();
        if self.resource.cancel_loading() || refused {
            return;
        }
        let mut data = lock(&self.data);
        if data.entries == saved.2 {
            (data.outdated, data.started_before) = (saved.0, saved.1);
        }
    }

    /// Rule 5: a refresh, a load from Idle and a reload otherwise, decided
    /// under the resource's machine lock. Starting clears `outdated`. The
    /// watcher of the start routes its failure (R14.7). The tests' start log
    /// records `key`.
    #[cfg_attr(not(test), allow(unused_variables))]
    fn start_load(&self, key: &Value) {
        let start = Arc::new(DriverStart::default());
        let dropped = {
            let mut data = lock(&self.data);
            data.outdated = false;
            data.first_in_flight = !data.started_before;
            // A cancelled start needs no further cancel: a refused one never
            // runs, and the disable cancelled an admitted one's operation. It
            // leaves the list, so its watcher does not hold back the guard
            // of `loading_entered` for this start's entries.
            let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut data.starts)
                .into_iter()
                .partition(|start| start.is_finished() || start.is_cancelled());
            data.starts = kept;
            data.starts.push(Arc::clone(&start));
            dropped
        };
        drop(dropped);
        #[cfg(test)]
        if let Some(log) = &self.start_log {
            let intent = if self.status() == AsyncResourceStatus::Idle {
                StartIntent::Load
            } else {
                StartIntent::Reload
            };
            log.record(super::typed::<K>(key), intent, &start);
        }
        self.resource.start_for_driver(start);
    }
}

/// The driver as a reaction's body.
struct DriverBody<K, T, D: Dispatcher>(Arc<KeyedDriver<K, T, D>>);

impl<K: NodeValue, T: Clone + Send + Sync + 'static, D: Dispatcher> Body for DriverBody<K, T, D> {
    fn run(&self, reaction: &Arc<Reaction>, first: bool) -> Result<(), Payload> {
        self.0.run(reaction, first);
        Ok(())
    }

    /// Rule 3 at the driver's stop (R13.2 step 3, R13.3 step 2, R12.10).
    fn stop(&self) -> Option<Cleanup> {
        if !std::mem::replace(&mut lock(&self.0.data).effective, false) {
            return None;
        }
        let driver = Arc::clone(&self.0);
        Some(Box::new(move || driver.disable()))
    }

    /// R17.1: `key()`, `enabled()` and the Loading observer go.
    fn release(&self) {
        let released = (
            lock(&self.0.closures).take(),
            lock(&self.0.observation).take(),
        );
        drop(released);
    }
}

// ── The start log (tests only) ───────────────────────────────────────────────

/// The starts of one driver, in order, with the intent that rule 5 picks
/// from the status before the start, and the driver itself, held weakly.
#[cfg(test)]
pub(crate) struct StartLog<K> {
    starts: Mutex<Vec<(K, StartIntent, Arc<DriverStart>)>>,
    driver: OnceLock<Weak<dyn Any + Send + Sync>>,
}

#[cfg(test)]
impl<K: Clone> StartLog<K> {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            starts: Mutex::default(),
            driver: OnceLock::new(),
        })
    }

    fn record(&self, key: K, intent: StartIntent, start: &Arc<DriverStart>) {
        lock(&self.starts).push((key, intent, Arc::clone(start)));
    }

    /// The keys of the starts.
    pub(crate) fn keys(&self) -> Vec<K> {
        lock(&self.starts)
            .iter()
            .map(|(key, ..)| key.clone())
            .collect()
    }

    /// The keys and intents of the starts.
    pub(crate) fn starts(&self) -> Vec<(K, StartIntent)> {
        lock(&self.starts)
            .iter()
            .map(|(key, intent, _)| (key.clone(), *intent))
            .collect()
    }

    /// The starts whose watcher has not finished.
    pub(crate) fn running(&self) -> usize {
        lock(&self.starts)
            .iter()
            .filter(|(.., start)| !start.is_finished())
            .count()
    }

    /// The starts that something besides this log still holds: the driver
    /// keeps a start until a later start finds its watcher finished.
    pub(crate) fn held(&self) -> usize {
        lock(&self.starts)
            .iter()
            .filter(|(.., start)| Arc::strong_count(start) > 1)
            .count()
    }

    /// Whether a driver logs here and is still alive.
    pub(crate) fn driver_alive(&self) -> bool {
        self.driver.get().and_then(Weak::upgrade).is_some()
    }

    /// Whether a driver was installed with this log.
    pub(crate) fn installed(&self) -> bool {
        self.driver.get().is_some()
    }
}

// ── The disable pause (tests only) ───────────────────────────────────────────

/// Unit-test instrumentation only: the first disable after a test installed
/// a pause waits between its marks and the resource's cancel until the pause
/// drops, so a test can act in that window from another thread.
#[cfg(test)]
pub(crate) mod disable_pause {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use crate::{lock, wait};

    /// (reached, released)
    #[derive(Default)]
    struct Gate {
        state: Mutex<(bool, bool)>,
        changed: Condvar,
    }

    static PAUSE: Mutex<Option<Arc<Gate>>> = Mutex::new(None);

    /// The installed pause; dropping it releases the disable.
    pub(crate) struct Pause(Arc<Gate>);

    pub(crate) fn install() -> Pause {
        let gate = Arc::new(Gate::default());
        *lock(&PAUSE) = Some(Arc::clone(&gate));
        Pause(gate)
    }

    impl Pause {
        /// Waits until a disable reached the pause; false after `bound`.
        pub(crate) fn reached(&self, bound: Duration) -> bool {
            let deadline = Instant::now() + bound;
            let mut state = lock(&self.0.state);
            while !state.0 {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                state = self
                    .0
                    .changed
                    .wait_timeout(state, left)
                    .map_or_else(|poisoned| poisoned.into_inner().0, |(state, _)| state);
            }
            true
        }
    }

    impl Drop for Pause {
        fn drop(&mut self) {
            let installed = lock(&PAUSE).take();
            drop(installed);
            lock(&self.0.state).1 = true;
            self.0.changed.notify_all();
        }
    }

    pub(super) fn point() {
        let Some(gate) = lock(&PAUSE).take() else {
            return;
        };
        let mut state = lock(&gate.state);
        state.0 = true;
        gate.changed.notify_all();
        while !state.1 {
            state = wait(&gate.changed, state);
        }
    }
}
