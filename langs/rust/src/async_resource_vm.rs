//! One cancellable asynchronously acquired presentation value.
//!
//! Spec: `spec/23-async-resource-vm.md`; ADR-0100.

use crate::{
    lock, spawn_worker, wait, AsyncRelayCommand, CancellationToken, ComponentVm,
    ConstructionStatus, Dispatcher, MessageHub, NullDispatcher, RelayCommand, TreeNode, VmNode,
    VmxError, VmxResult,
};
use std::fmt;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// The current acquisition phase of an [`AsyncResourceVm`].
pub enum AsyncResourceStatus {
    /// No acquisition has completed or is running.
    Idle,
    /// A loader invocation is currently in flight.
    Loading,
    /// The latest acquisition completed with a value.
    Ready,
    /// The latest acquisition failed.
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Controls whether a reload exposes the previous stable value while loading.
pub enum AsyncResourceRetention {
    /// Discard and clean up the previous value before starting the next load.
    DiscardPrevious,
    /// Retain the previous value until the next load reaches a stable state.
    RetainPrevious,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Observable acquisition state, including any retained value or failure.
pub enum AsyncResourceState<T> {
    /// No value or operation is present.
    Idle,
    /// Acquisition is in progress.
    Loading {
        /// The retained stable value, when retention is enabled.
        previous: Option<T>,
    },
    /// Acquisition completed successfully.
    Ready {
        /// The accepted resource value.
        value: T,
    },
    /// Acquisition completed with an error.
    Error {
        /// The retained stable value, when available.
        previous: Option<T>,
        /// The loader failure.
        error: VmxError,
    },
}

impl<T> AsyncResourceState<T> {
    /// Returns this state's phase without cloning its payload.
    pub fn status(&self) -> AsyncResourceStatus {
        match self {
            Self::Idle => AsyncResourceStatus::Idle,
            Self::Loading { .. } => AsyncResourceStatus::Loading,
            Self::Ready { .. } => AsyncResourceStatus::Ready,
            Self::Error { .. } => AsyncResourceStatus::Error,
        }
    }

    /// Borrows the ready or retained value, when one is present.
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Loading {
                previous: Some(value),
            }
            | Self::Ready { value }
            | Self::Error {
                previous: Some(value),
                ..
            } => Some(value),
            _ => None,
        }
    }

    /// Borrows the loader failure when this is an error state.
    pub fn error(&self) -> Option<&VmxError> {
        match self {
            Self::Error { error, .. } => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum StableState<T> {
    Idle,
    Ready(T),
    Error(Option<T>, VmxError),
}

impl<T> StableState<T> {
    fn value(&self) -> Option<&T> {
        match self {
            Self::Ready(value) | Self::Error(Some(value), _) => Some(value),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Operation<T> {
    identity: u64,
    token: CancellationToken,
    baseline: StableState<T>,
}

/// A value of the published state. Reads copy the handle under the machine
/// lock and run `T::clone` after the lock is released (#1925). The `Mutex`
/// keeps the VM `Send` and `Sync` for a `T` that is only `Send`.
type ValueHandle<T> = Arc<Mutex<T>>;

fn handle<T>(value: T) -> ValueHandle<T> {
    Arc::new(Mutex::new(value))
}

/// Builds the public state from a snapshot of handles, with no machine lock held.
fn materialize<T: Clone>(state: AsyncResourceState<ValueHandle<T>>) -> AsyncResourceState<T> {
    let read = |value: ValueHandle<T>| lock(&value).clone();
    match state {
        AsyncResourceState::Idle => AsyncResourceState::Idle,
        AsyncResourceState::Loading { previous } => AsyncResourceState::Loading {
            previous: previous.map(read),
        },
        AsyncResourceState::Ready { value } => AsyncResourceState::Ready { value: read(value) },
        AsyncResourceState::Error { previous, error } => AsyncResourceState::Error {
            previous: previous.map(read),
            error,
        },
    }
}

struct Machine<T> {
    state: AsyncResourceState<ValueHandle<T>>,
    stable: StableState<T>,
    operation: Option<Operation<T>>,
    teardown: Option<ResourceTeardown<T>>,
    dispose_hook: Option<DisposeHook>,
    identity: u64,
    disposed: bool,
}

struct ResourceTeardown<T> {
    operation: Option<Operation<T>>,
    accepted: Option<T>,
    dispose_hook: Option<DisposeHook>,
}

#[derive(Clone)]
struct Commands {
    load: AsyncRelayCommand,
    reload: AsyncRelayCommand,
    cancel: RelayCommand,
}

type Loader<T> = Arc<dyn Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static>;
/// The value-cleanup callback of [`AsyncResourceVm::with_options`] and
/// [`AsyncResourceVm::with_services_and_options`]. Pass `Some(Arc::new(|value| ...))`,
/// or `None` for no cleanup.
pub type AsyncResourceCleanup<T> = Arc<dyn Fn(T) + Send + Sync + 'static>;
type DisposeHook = Arc<Mutex<dyn FnMut() -> VmxResult<()> + Send + 'static>>;

struct Inner<T, D: Dispatcher> {
    component: ComponentVm<(), D>,
    loader: Loader<T>,
    retention: AsyncResourceRetention,
    cleanup: Option<AsyncResourceCleanup<T>>,
    machine: Mutex<Machine<T>>,
    commands: Mutex<Option<Commands>>,
}

#[derive(Clone)]
/// A cancellable, command-backed asynchronous resource state machine.
///
/// A loader failure becomes the `Error` state. A current loader that returns
/// `Err(VmxError::Cancelled)` restores the saved stable state, as
/// [`cancel`](Self::cancel) does, and installs no error (ADR-0199).
///
/// Residual of #1925, not changed: the value is cloned with `T::clone` while
/// this VM's machine lock is held on these paths: starting a load, which copies
/// the stable baseline and the previous value under `RetainPrevious`; the `Ok`
/// completion of a load; the error completion of a load under `RetainPrevious`;
/// the rollback of a panicked loader; and the cancellation restore. A `T::clone`
/// that calls back into this VM on one of those paths, for example
/// `resource_status()`, may block and not return. This is derived from the code
/// and was not probed. [`state`](Self::state) and [`value`](Self::value) clone
/// the value with no machine lock held.
pub struct AsyncResourceVm<T, D: Dispatcher = NullDispatcher> {
    inner: Arc<Inner<T, D>>,
    load_command: AsyncRelayCommand,
    reload_command: AsyncRelayCommand,
    cancel_command: RelayCommand,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StartIntent {
    Load,
    Reload,
    Refresh,
    EnsureLoaded,
}

/// One start of a keyed driver (proposal R14.4 rule 5, R14.7; #2156): what
/// its admission decided, whether the disable rule cancelled it, and whether
/// its watcher finished. The admission and the disable rule decide a
/// pending start with one compare-and-swap, so exactly one of them wins.
#[derive(Default)]
pub(crate) struct DriverStart {
    /// `PENDING`, then `LOAD` or `RELOAD` (admitted) or `REFUSED`.
    admission: AtomicU8,
    /// Set by the disable rule.
    cancelled: AtomicBool,
    /// Set once the start's worker returned and its failure was routed.
    finished: AtomicBool,
}

const PENDING: u8 = 0;
const LOAD: u8 = 1;
const RELOAD: u8 = 2;
const REFUSED: u8 = 3;

impl DriverStart {
    /// The disable rule (R14.4 rule 3): marks the start cancelled, and
    /// refuses it when it still waits for its admission. True when it
    /// refused it: the start then never enters `Loading`. The operation of
    /// an admitted start is the resource's to cancel (`cancel_loading`).
    pub(crate) fn cancel(&self) -> bool {
        self.cancelled.store(true, Ordering::SeqCst);
        self.admission
            .compare_exchange(PENDING, REFUSED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// The admission, under the machine lock: records `intent`, the intent
    /// that the refresh resolved to, or returns false for a refused start.
    fn admit(&self, intent: StartIntent) -> bool {
        let admitted = if intent == StartIntent::Load {
            LOAD
        } else {
            RELOAD
        };
        self.admission
            .compare_exchange(PENDING, admitted, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// The intent that the admission resolved, once admitted.
    fn resolved(&self) -> Option<StartIntent> {
        match self.admission.load(Ordering::SeqCst) {
            LOAD => Some(StartIntent::Load),
            RELOAD => Some(StartIntent::Reload),
            _ => None,
        }
    }

    /// True once the start was admitted: it entered `Loading`.
    pub(crate) fn is_admitted(&self) -> bool {
        self.resolved().is_some()
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// True once the watcher joined the start's worker.
    pub(crate) fn is_finished(&self) -> bool {
        self.finished.load(Ordering::SeqCst)
    }

    /// True while neither the admission nor the disable rule decided the
    /// start (tests only).
    #[cfg(test)]
    pub(crate) fn is_pending(&self) -> bool {
        !self.is_finished() && self.admission.load(Ordering::SeqCst) == PENDING
    }
}

/// Whether `intent` admits an operation from `status`.
///
/// Called under the machine lock, so the status it reads is the one the
/// operation replaces. `Refresh` loads from `Idle` and reloads otherwise.
/// `EnsureLoaded` loads from `Idle` and retries from `Error`; in `Loading` and
/// `Ready` it admits nothing and the caller completes at once.
fn admits(intent: StartIntent, status: AsyncResourceStatus) -> bool {
    match intent {
        StartIntent::Load => status == AsyncResourceStatus::Idle,
        StartIntent::Reload => status != AsyncResourceStatus::Idle,
        StartIntent::Refresh => true,
        StartIntent::EnsureLoaded => {
            matches!(
                status,
                AsyncResourceStatus::Idle | AsyncResourceStatus::Error
            )
        }
    }
}

impl<T> AsyncResourceVm<T, NullDispatcher>
where
    T: Clone + Send + 'static,
{
    /// Creates a resource VM that discards previous values and needs no cleanup.
    pub fn new<F>(name: impl Into<String>, loader: F) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::with_options(name, loader, AsyncResourceRetention::DiscardPrevious, None)
    }

    /// Creates a resource VM with explicit retention and optional value cleanup.
    pub fn with_options<F>(
        name: impl Into<String>,
        loader: F,
        retention: AsyncResourceRetention,
        cleanup: Option<AsyncResourceCleanup<T>>,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::with_services_and_options(
            name,
            MessageHub::new(),
            NullDispatcher::new(),
            loader,
            retention,
            cleanup,
        )
    }
}

impl<T, D> AsyncResourceVm<T, D>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    /// Creates a resource VM with explicit component services.
    pub fn with_services<F>(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        loader: F,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::with_services_and_options(
            name,
            hub,
            dispatcher,
            loader,
            AsyncResourceRetention::DiscardPrevious,
            None,
        )
    }

    /// Creates a resource VM with a static presentation hint, explicit services, retention, and
    /// cleanup. The hint is fixed at construction; [`hint`](Self::hint) returns it.
    pub fn with_hint<F>(
        name: impl Into<String>,
        hint: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        loader: F,
        retention: AsyncResourceRetention,
        cleanup: Option<AsyncResourceCleanup<T>>,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::build(
            name, hint, hub, dispatcher, loader, retention, cleanup, None,
        )
    }

    /// Creates a resource VM that starts in `Ready` with `initial_value`, with the hint,
    /// services, retention and cleanup of [`with_hint`](Self::with_hint).
    ///
    /// Construction calls no loader and publishes no notification, and the first new value
    /// comes from a reload. The seed is an accepted value: a discard-mode reload releases it
    /// when the reload starts, a retained reload keeps it while `Loading` and `Error`, and
    /// [`reset`](Self::reset) or disposal releases it through `cleanup`. If construction
    /// panics, `cleanup` is not called for the seed.
    #[allow(clippy::too_many_arguments)]
    pub fn with_initial_value<F>(
        name: impl Into<String>,
        hint: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        loader: F,
        initial_value: T,
        retention: AsyncResourceRetention,
        cleanup: Option<AsyncResourceCleanup<T>>,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::build(
            name,
            hint,
            hub,
            dispatcher,
            loader,
            retention,
            cleanup,
            Some(initial_value),
        )
    }

    /// Builds the resource VM. A seed starts the machine in `Ready`, with the same value as
    /// the visible state and the stable state, so every later transition treats it as an
    /// accepted value.
    #[allow(clippy::too_many_arguments)]
    fn build<F>(
        name: impl Into<String>,
        hint: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        loader: F,
        retention: AsyncResourceRetention,
        cleanup: Option<AsyncResourceCleanup<T>>,
        initial: Option<T>,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        let component = ComponentVm::with_services(name, hub, dispatcher);
        component.core.set_hint(hint.into());
        crate::reactive::set_class(&component.core, "AsyncResourceVm");
        let (state, stable) = match initial {
            Some(value) => {
                let stable = StableState::Ready(value);
                (state_from_stable(&stable), stable)
            }
            None => (AsyncResourceState::Idle, StableState::Idle),
        };
        let inner = Arc::new(Inner {
            component,
            loader: Arc::new(loader),
            retention,
            cleanup,
            machine: Mutex::new(Machine {
                state,
                stable,
                operation: None,
                teardown: None,
                dispose_hook: None,
                identity: 0,
                disposed: false,
            }),
            commands: Mutex::new(None),
        });

        let load_inner = Arc::downgrade(&inner);
        let load_predicate = Arc::downgrade(&inner);
        let load_command = AsyncRelayCommand::new(move |token| {
            load_inner
                .upgrade()
                .map_or(Ok(()), |inner| run_intent(inner, StartIntent::Load, token))
        })
        .with_can_execute(move || {
            load_predicate
                .upgrade()
                .is_some_and(|inner| can_load(&inner))
        })
        .untracked_predicate();

        let reload_inner = Arc::downgrade(&inner);
        let reload_predicate = Arc::downgrade(&inner);
        let reload_command = AsyncRelayCommand::new(move |token| {
            reload_inner.upgrade().map_or(Ok(()), |inner| {
                run_intent(inner, StartIntent::Reload, token)
            })
        })
        .with_can_execute(move || {
            reload_predicate
                .upgrade()
                .is_some_and(|inner| can_reload(&inner))
        })
        .untracked_predicate();

        let cancel_inner = Arc::downgrade(&inner);
        let cancel_predicate = Arc::downgrade(&inner);
        let cancel_command = RelayCommand::new_shared(move || {
            if let Some(inner) = cancel_inner.upgrade() {
                let _ = cancel_current(&inner);
            }
        })
        .with_can_execute(move || {
            cancel_predicate
                .upgrade()
                .is_some_and(|inner| can_cancel(&inner))
        })
        .untracked_predicate();

        *lock(&inner.commands) = Some(Commands {
            load: load_command.clone(),
            reload: reload_command.clone(),
            cancel: cancel_command.clone(),
        });

        let dispose_inner = Arc::downgrade(&inner);
        inner.component.on_dispose(move || {
            dispose_inner
                .upgrade()
                .map_or(Ok(()), |inner| finish_resource_dispose(&inner))
        });

        Self {
            inner,
            load_command,
            reload_command,
            cancel_command,
        }
    }

    /// Creates a resource VM with explicit services, retention, and cleanup.
    pub fn with_services_and_options<F>(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        loader: F,
        retention: AsyncResourceRetention,
        cleanup: Option<AsyncResourceCleanup<T>>,
    ) -> Self
    where
        F: Fn(CancellationToken) -> VmxResult<T> + Send + Sync + 'static,
    {
        Self::with_hint(name, "", hub, dispatcher, loader, retention, cleanup)
    }

    /// Returns the canonical component family discriminator.
    pub fn view_model_type(&self) -> crate::ViewModelType {
        self.inner.component.view_model_type()
    }

    /// Returns the stable component identity.
    pub fn id(&self) -> usize {
        self.inner.component.id()
    }

    /// Returns the immutable component name.
    pub fn name(&self) -> String {
        self.inner.component.name()
    }

    /// Returns the immutable static presentation hint.
    pub fn hint(&self) -> String {
        self.inner.component.hint()
    }

    /// Returns a snapshot of the complete current acquisition state.
    ///
    /// The value is cloned after the VM's machine lock is released, so a
    /// `Clone` may call `resource_status()` or another read of this VM. A
    /// `Clone` must not call `state()` or `value()` on the same VM: the value's
    /// own lock is held during its clone (#1925).
    pub fn state(&self) -> AsyncResourceState<T> {
        track_state(&self.inner);
        let snapshot = lock(&self.inner.machine).state.clone();
        materialize(snapshot)
    }

    /// Returns the current acquisition phase.
    pub fn resource_status(&self) -> AsyncResourceStatus {
        track_state(&self.inner);
        lock(&self.inner.machine).state.status()
    }

    /// Clones the ready or retained value, when available.
    ///
    /// The clone runs after the VM's machine lock is released, so a `Clone` may
    /// call `resource_status()` or another read of this VM. A `Clone` must not
    /// call `value()` or `state()` on the same VM: the value's own lock is held
    /// during its clone (#1925).
    pub fn value(&self) -> Option<T> {
        track_state(&self.inner);
        let value = lock(&self.inner.machine).state.value().cloned();
        value.map(|value| lock(&value).clone())
    }

    /// Clones the current loader failure, when present.
    pub fn error(&self) -> Option<VmxError> {
        track_state(&self.inner);
        lock(&self.inner.machine).state.error().cloned()
    }

    /// Replaces the hook invoked during construction.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_construct<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.component.on_construct(hook);
    }

    /// Replaces the hook invoked during destruction.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_destruct<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.component.on_destruct(hook);
    }

    /// Replaces the hook invoked during disposal.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_dispose<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        let hook: DisposeHook = Arc::new(Mutex::new(hook));
        // A hook set after disposal is dropped after the lock is released (ADR-0289).
        let rejected: Option<DisposeHook> = {
            let mut machine = lock(&self.inner.machine);
            if machine.disposed {
                Some(hook)
            } else {
                machine.dispose_hook = Some(hook);
                None
            }
        };
        drop(rejected);
    }

    /// Transitions the component to constructed state without starting a load.
    pub fn construct(&self) -> VmxResult<()> {
        self.inner.component.construct()
    }

    /// Transitions the component to destructed state without cancelling a load.
    pub fn destruct(&self) -> VmxResult<()> {
        self.inner.component.destruct()
    }

    /// Destructs and then reconstructs the component.
    pub fn reconstruct(&self) -> VmxResult<()> {
        self.inner.component.reconstruct()
    }

    /// Returns the current component lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.inner.component.status()
    }

    /// Reports whether the component is constructed.
    pub fn is_constructed(&self) -> bool {
        self.inner.component.is_constructed()
    }

    /// Reports whether this constructed component can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.inner.component.can_select()
    }

    /// Selects this component through its owning selectable parent.
    pub fn select(&self) {
        self.inner.component.select();
    }

    /// Reports whether this component can deselect itself through its parent.
    pub fn can_deselect(&self) -> bool {
        self.inner.component.can_deselect()
    }

    /// Deselects this component through its owning selectable parent.
    pub fn deselect(&self) {
        self.inner.component.deselect();
    }

    /// Reports whether this component is current in its owning container.
    pub fn is_current(&self) -> bool {
        self.inner.component.is_current()
    }

    /// Compatibility alias for [`Self::is_current`].
    pub fn is_selected(&self) -> bool {
        self.is_current()
    }

    /// Marks this component as expanded.
    pub fn expand(&self) {
        self.inner.component.expand();
    }

    /// Marks this component as collapsed.
    pub fn collapse(&self) {
        self.inner.component.collapse();
    }

    /// Toggles this component's expansion state.
    pub fn toggle_expansion(&self) {
        self.inner.component.toggle_expansion();
    }

    /// Reports whether this component is expanded.
    pub fn is_expanded(&self) -> bool {
        self.inner.component.is_expanded()
    }

    /// Returns the current parent identity, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.inner.component.parent_id()
    }

    /// Returns the stable command that selects this component through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.inner.component.select_command()
    }

    /// Returns the stable command that deselects this component through its parent.
    pub fn deselect_command(&self) -> RelayCommand {
        self.inner.component.deselect_command()
    }

    /// Returns the inert baseline next-sibling command.
    pub fn select_next_command(&self) -> RelayCommand {
        self.inner.component.select_next_command()
    }

    /// Returns the inert baseline previous-sibling command.
    pub fn select_previous_command(&self) -> RelayCommand {
        self.inner.component.select_previous_command()
    }

    /// Returns the stable component reconstruction command.
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.inner.component.reconstruct_command()
    }

    /// Returns the command that starts the initial load.
    pub fn load_command(&self) -> AsyncRelayCommand {
        self.load_command.clone()
    }

    /// Returns the command that reloads from a non-idle state.
    pub fn reload_command(&self) -> AsyncRelayCommand {
        self.reload_command.clone()
    }

    /// Returns the command that cancels the active acquisition.
    pub fn cancel_command(&self) -> RelayCommand {
        self.cancel_command.clone()
    }

    /// Starts a load on a dedicated thread and returns its join handle.
    pub fn load_async(&self) -> JoinHandle<VmxResult<()>> {
        self.start_intent("load_async()", StartIntent::Load)
    }

    /// Starts a reload on a dedicated thread and returns its join handle.
    pub fn reload_async(&self) -> JoinHandle<VmxResult<()>> {
        self.start_intent("reload_async()", StartIntent::Reload)
    }

    /// Starts `intent` on a dedicated thread. Inside an evaluation frame the
    /// intent is refused before it starts anything: the handle returns the
    /// write error (R5.7, R16.7).
    fn start_intent(&self, operation: &str, intent: StartIntent) -> JoinHandle<VmxResult<()>> {
        if let Err(error) = crate::reactive::refuse_in_frame(operation) {
            let error = crate::reactive::vmx_error(error);
            return spawn_worker(move || Err(error));
        }
        let inner = self.inner.clone();
        spawn_worker(move || run_intent(inner, intent, CancellationToken::new()))
    }

    /// Refreshes on a dedicated thread and returns its join handle.
    ///
    /// From `Idle` it starts a load, as [`load_async`](Self::load_async) does.
    /// From `Loading`, `Ready` or `Error` it starts a reload, as
    /// [`reload_async`](Self::reload_async) does; a reload in `Loading`
    /// supersedes the current operation. A disposed resource starts nothing.
    pub fn refresh_async(&self) -> JoinHandle<VmxResult<()>> {
        self.start_intent("refresh_async()", StartIntent::Refresh)
    }

    /// Ensures a value on a dedicated thread and returns its join handle.
    ///
    /// From `Idle` it starts a load, and from `Error` a retry, as
    /// [`reload_async`](Self::reload_async) does. From `Loading` or `Ready` it
    /// starts nothing and completes at once: it does not wait for a current
    /// operation. A disposed resource starts nothing.
    pub fn ensure_loaded_async(&self) -> JoinHandle<VmxResult<()>> {
        self.start_intent("ensure_loaded_async()", StartIntent::EnsureLoaded)
    }

    /// The keyed driver's start (proposal R14.4 rule 5, R14.7; #2156). A
    /// worker runs a refresh: the admission resolves it to a load from `Idle`
    /// and a reload otherwise and records that intent in `start`, unless the
    /// disable rule refused the start first. A watcher thread joins the
    /// worker. A loader panic, which
    /// resumes on the worker, or an error other than a cancellation reaches
    /// the error channels of the resolved intent's command, as a
    /// fire-and-forget failure does (spec/04 §10.4); after the resource's
    /// disposal nothing is sent. The watcher then marks `start` finished.
    pub(crate) fn start_for_driver(&self, start: Arc<DriverStart>) {
        let inner = Arc::clone(&self.inner);
        let admitted = Arc::clone(&start);
        #[cfg(test)]
        let hold = admission_hold::current();
        let worker = spawn_worker(move || {
            #[cfg(test)]
            admission_hold::wait_for(hold);
            let token = CancellationToken::new();
            admit_and_run(inner, StartIntent::Refresh, token, Some(&admitted))
        });
        let resource = Arc::downgrade(&self.inner);
        drop(spawn_worker(move || {
            let failure = match worker.join() {
                Err(payload) => Some(crate::commands::panic_error(&*payload)),
                Ok(Err(error)) => Some(error),
                Ok(Ok(())) => None,
            };
            if let (Some(error), Some(intent)) = (failure, start.resolved()) {
                if let Some(inner) = resource.upgrade() {
                    route_driver_failure(&inner, intent, error);
                }
            }
            start.finished.store(true, Ordering::SeqCst);
        }));
    }

    /// The disable rule's cancel (proposal R14.4 rule 3; #2156): cancels the
    /// operation in `Loading` as [`cancel`](Self::cancel) does, and reports
    /// whether there was one, decided under the machine lock. Without one it
    /// changes nothing.
    pub(crate) fn cancel_loading(&self) -> bool {
        crate::reactive::mutation_or("cancel()", false, || {
            let cancelled = cancel_current(&self.inner);
            if cancelled {
                self.load_command.cancel();
                self.reload_command.cancel();
            }
            cancelled
        })
    }

    /// Cancels the active acquisition, if any.
    pub fn cancel(&self) {
        crate::reactive::mutation_or("cancel()", (), || {
            let _ = cancel_current(&self.inner);
            self.load_command.cancel();
            self.reload_command.cancel();
        });
    }

    /// Returns the resource to `Idle` (ADR-0303).
    ///
    /// From `Loading`, `Ready` or `Error` this cancels the current operation and
    /// both async commands, releases the accepted or retained value through the
    /// cleanup callback exactly once, and publishes one `state` change. A loader
    /// result that arrives later is stale: it is cleaned and not installed. From
    /// `Idle` and after disposal it does nothing and never calls the loader.
    pub fn reset(&self) {
        crate::reactive::mutation_or("reset()", (), || reset_resource(&self.inner));
    }

    /// Cancels work, cleans up the retained value, and disposes owned commands.
    pub fn dispose(&self) -> VmxResult<()> {
        crate::reactive::lifecycle("dispose()", || self.dispose_now())
    }

    fn dispose_now(&self) -> VmxResult<()> {
        // R13.3 steps 1 and 2: the reactions are torn down before the
        // machine and the component. With native tracking off there is no
        // reaction, and the component's disposal sets the flag.
        if crate::reactive::native_tracking_enabled() {
            self.node_core().start_reactive_disposal();
        }
        {
            let mut machine = lock(&self.inner.machine);
            if !machine.disposed {
                machine.disposed = true;
                machine.identity = machine.identity.wrapping_add(1);
                let operation = machine.operation.take();
                let stable = std::mem::replace(&mut machine.stable, StableState::Idle);
                machine.teardown = Some(ResourceTeardown {
                    operation,
                    accepted: owned_value(stable),
                    dispose_hook: machine.dispose_hook.take(),
                });
            }
        }
        self.inner.component.dispose()
    }
}

impl<T, D: Dispatcher> PartialEq for AsyncResourceVm<T, D> {
    fn eq(&self, other: &Self) -> bool {
        self.inner.component.id() == other.inner.component.id()
    }
}

impl<T, D: Dispatcher> Eq for AsyncResourceVm<T, D> {}

impl<T, D: Dispatcher> fmt::Debug for AsyncResourceVm<T, D> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AsyncResourceVm")
            .field("id", &self.inner.component.id())
            .field("name", &self.inner.component.name())
            .field("status", &self.inner.component.status())
            .finish()
    }
}

impl<T: Clone + Send + 'static, D: Dispatcher> AsyncResourceVm<T, D> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        self.inner.component.node_core()
    }
}

impl<T: Clone + Send + 'static, D: Dispatcher> AsyncResourceVm<T, D> {
    /// Returns the hot stream of this resource's background lifecycle failures.
    ///
    /// The resource has no background mode: its component never runs a hook in
    /// the background, so this stream stays silent for the whole life of the
    /// resource. It completes when the resource is disposed.
    pub fn background_errors(&self) -> crate::LifecycleErrorStream {
        self.inner.component.background_errors()
    }
}

impl_component_family!(
    { T: Clone + Send + 'static, D: Dispatcher } AsyncResourceVm<T, D>,
    hand_background_errors
);

impl<T, D> TreeNode for AsyncResourceVm<T, D>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
}

fn finish_resource_dispose<T, D>(inner: &Inner<T, D>) -> VmxResult<()>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let teardown = lock(&inner.machine).teardown.take();
    if let Some(teardown) = teardown {
        if let Some(operation) = teardown.operation {
            operation.token.cancel();
        }
        if let Some(commands) = lock(&inner.commands).clone() {
            commands.load.dispose();
            commands.reload.dispose();
            commands.cancel.dispose();
        }
        if let Some(value) = teardown.accepted {
            cleanup(inner, value);
        }
        return teardown.dispose_hook.map_or(Ok(()), |hook| (lock(&hook))());
    }
    Ok(())
}

fn can_load<T, D: Dispatcher>(inner: &Inner<T, D>) -> bool {
    let machine = lock(&inner.machine);
    !machine.disposed && machine.state.status() == AsyncResourceStatus::Idle
}

fn can_reload<T, D: Dispatcher>(inner: &Inner<T, D>) -> bool {
    let machine = lock(&inner.machine);
    !machine.disposed && machine.state.status() != AsyncResourceStatus::Idle
}

fn can_cancel<T, D: Dispatcher>(inner: &Inner<T, D>) -> bool {
    let machine = lock(&inner.machine);
    !machine.disposed && machine.state.status() == AsyncResourceStatus::Loading
}

fn run_intent<T, D>(
    inner: Arc<Inner<T, D>>,
    intent: StartIntent,
    external_token: CancellationToken,
) -> VmxResult<()>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    admit_and_run(inner, intent, external_token, None)
}

/// [`run_intent`]; for a keyed driver's start (`driver`), the admission also
/// records the intent that `intent` resolved to, or refuses a start that the
/// disable rule refused first (proposal R14.4 rules 3 and 5).
fn admit_and_run<T, D>(
    inner: Arc<Inner<T, D>>,
    intent: StartIntent,
    external_token: CancellationToken,
    driver: Option<&DriverStart>,
) -> VmxResult<()>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let (operation, previous, discarded, replaced_state) = {
        let mut machine = lock(&inner.machine);
        let status = machine.state.status();
        if machine.disposed || !admits(intent, status) {
            return Ok(());
        }
        if let Some(start) = driver {
            let resolved = if status == AsyncResourceStatus::Idle {
                StartIntent::Load
            } else {
                StartIntent::Reload
            };
            // A start that the disable rule refused enters no Loading, so no
            // observer sees a cancelled start.
            if !start.admit(resolved) {
                return Ok(());
            }
        }

        machine.identity = machine.identity.wrapping_add(1);
        let previous = machine.operation.take();
        let discarded = if inner.retention == AsyncResourceRetention::DiscardPrevious
            && machine.stable.value().is_some()
        {
            let stable = std::mem::replace(&mut machine.stable, StableState::Idle);
            owned_value(stable)
        } else {
            None
        };
        // No clone of a user value is dropped while the machine lock is held.
        let operation = Operation {
            identity: machine.identity,
            token: CancellationToken::new(),
            baseline: machine.stable.clone(),
        };
        let previous_value = if inner.retention == AsyncResourceRetention::RetainPrevious {
            operation.baseline.value().cloned()
        } else {
            None
        };
        let replaced_state = std::mem::replace(
            &mut machine.state,
            AsyncResourceState::Loading {
                previous: previous_value.map(handle),
            },
        );
        machine.operation = Some(operation.clone());
        (operation, previous, discarded, replaced_state)
    };
    // The replaced state is dropped after the machine lock is released.
    drop(replaced_state);

    if let Some(previous) = previous {
        previous.token.cancel();
    }
    if let Some(value) = discarded {
        cleanup(&inner, value);
    }
    {
        let machine = lock(&inner.machine);
        if machine.disposed
            || machine
                .operation
                .as_ref()
                .is_none_or(|current| current.identity != operation.identity)
        {
            return Ok(());
        }
    }
    notify_state(&inner);

    let should_start = {
        let machine = lock(&inner.machine);
        !machine.disposed
            && machine
                .operation
                .as_ref()
                .is_some_and(|current| current.identity == operation.identity)
    };
    if !should_start {
        return Ok(());
    }

    // The loader runs on its own worker so this thread can return as soon as
    // the operation is cancelled, even while an uncooperative loader keeps
    // running. This thread blocks until the loader reports or either token
    // is cancelled; it does not poll.
    let signal = Arc::new(LoadSignal::default());
    let reporter = LoaderReporter(Some(signal.clone()));
    let loader_inner = inner.clone();
    let loader_operation = operation.clone();
    spawn_worker(move || {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let result = (loader_inner.loader)(loader_operation.token.clone());
            complete_operation(&loader_inner, &loader_operation, result);
        }));
        if outcome.is_err() {
            rollback_panicked_operation(&loader_inner, &loader_operation);
        }
        reporter.finish(outcome);
    });

    let wake: Arc<dyn Fn() + Send + Sync> = {
        let signal = signal.clone();
        Arc::new(move || signal.wake())
    };
    let _external_registration = external_token.on_cancel(wake.clone());
    let _operation_registration = operation.token.on_cancel(wake);
    let mut report = lock(&signal.report);
    loop {
        // Checked under the signal lock: a cancellation listener takes the
        // same lock before notifying, so no wakeup is lost.
        if external_token.is_cancelled() {
            drop(report);
            let _ = cancel_operation(&inner, operation.identity);
            return Ok(());
        }
        if operation.token.is_cancelled() {
            return Ok(());
        }
        match report.take() {
            Some(LoaderReport::Finished(Ok(()))) => return Ok(()),
            Some(LoaderReport::Finished(Err(panic))) => {
                drop(report);
                resume_unwind(panic)
            }
            Some(LoaderReport::Disconnected) => {
                drop(report);
                panic!("async resource loader worker disconnected before reporting completion")
            }
            None => {}
        }
        #[cfg(test)]
        load_waits::record();
        report = wait(&signal.changed, report);
    }
}

/// What a loader worker tells the thread waiting on its load.
enum LoaderReport {
    Finished(std::thread::Result<()>),
    Disconnected,
}

/// Wakes the thread waiting on a load when its loader reports or a token the
/// waiter watches is cancelled.
#[derive(Default)]
struct LoadSignal {
    report: Mutex<Option<LoaderReport>>,
    changed: Condvar,
}

impl LoadSignal {
    fn wake(&self) {
        let _report = lock(&self.report);
        self.changed.notify_all();
    }
}

/// Reports the loader's outcome once, or `Disconnected` if the loader worker
/// unwinds before reporting.
struct LoaderReporter(Option<Arc<LoadSignal>>);

impl LoaderReporter {
    fn finish(mut self, outcome: std::thread::Result<()>) {
        if let Some(signal) = self.0.take() {
            deliver_report(&signal, LoaderReport::Finished(outcome));
        }
    }
}

impl Drop for LoaderReporter {
    fn drop(&mut self) {
        if let Some(signal) = self.0.take() {
            deliver_report(&signal, LoaderReport::Disconnected);
        }
    }
}

fn deliver_report(signal: &LoadSignal, outcome: LoaderReport) {
    *lock(&signal.report) = Some(outcome);
    signal.changed.notify_all();
}

fn rollback_panicked_operation<T, D>(inner: &Inner<T, D>, operation: &Operation<T>)
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let released = {
        let mut machine = lock(&inner.machine);
        if machine.disposed
            || machine.operation.as_ref().map(|current| current.identity)
                != Some(operation.identity)
        {
            None
        } else {
            let replaced_operation = machine.operation.take();
            let replaced_state =
                std::mem::replace(&mut machine.state, state_from_stable(&operation.baseline));
            Some((replaced_operation, replaced_state))
        }
    };
    // Replaced values are dropped after the machine lock is released.
    let notify = released.is_some();
    drop(released);
    if notify {
        notify_state(inner);
    }
}

/// Implements [`AsyncResourceVm::reset`]. Installs `Idle` as the visible and
/// stable state under the machine lock, then cancels the operation and both
/// async commands, releases the accepted value, and publishes one `state` change.
fn reset_resource<T, D>(inner: &Inner<T, D>)
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let (identity, operation, accepted, replaced_state) = {
        let mut machine = lock(&inner.machine);
        if machine.disposed || machine.state.status() == AsyncResourceStatus::Idle {
            return;
        }
        machine.identity = machine.identity.wrapping_add(1);
        let operation = machine.operation.take();
        let stable = std::mem::replace(&mut machine.stable, StableState::Idle);
        let replaced_state = std::mem::replace(&mut machine.state, AsyncResourceState::Idle);
        (
            machine.identity,
            operation,
            owned_value(stable),
            replaced_state,
        )
    };
    // The replaced state and the operation are dropped after the machine lock is released.
    drop(replaced_state);
    if let Some(operation) = operation {
        operation.token.cancel();
    }
    let commands = lock(&inner.commands).clone();
    if let Some(commands) = commands {
        commands.load.cancel();
        commands.reload.cancel();
    }
    if let Some(value) = accepted {
        cleanup(inner, value);
    }
    // Publishes only while this reset is still the latest change, as a stale
    // completion does: a disposal or a later operation publishes on its own.
    let current = {
        let machine = lock(&inner.machine);
        !machine.disposed && machine.identity == identity
    };
    if current {
        notify_state(inner);
    }
}

/// Sends a keyed driver's failed start to the error channels of the command
/// of `intent`, the intent that its admission resolved (proposal R14.7).
/// Nothing is sent once the resource's disposal started.
fn route_driver_failure<T, D: Dispatcher>(
    inner: &Inner<T, D>,
    intent: StartIntent,
    error: VmxError,
) {
    if lock(&inner.machine).disposed {
        return;
    }
    let commands = lock(&inner.commands).clone();
    if let Some(commands) = commands {
        let command = match intent {
            StartIntent::Load => commands.load,
            _ => commands.reload,
        };
        command.route_failure(error);
    }
}

/// Cancels the current operation; true when there was one to cancel.
fn cancel_current<T, D>(inner: &Inner<T, D>) -> bool
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let identity = lock(&inner.machine)
        .operation
        .as_ref()
        .map(|operation| operation.identity);
    identity.is_some_and(|identity| cancel_operation(inner, identity))
}

/// Cancels operation `identity` when it is still current; true when it was.
fn cancel_operation<T, D>(inner: &Inner<T, D>, identity: u64) -> bool
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let Some(operation) = restore_baseline(inner, identity) else {
        return false;
    };
    operation.token.cancel();
    notify_state(inner);
    true
}

/// Restores the stable state when the current loader cancels itself. The
/// loader has returned, so the waiting load returns on the loader's report,
/// after this publication. The token is cancelled last for that reason.
fn restore_after_loader_cancellation<T, D>(inner: &Inner<T, D>, identity: u64)
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    if let Some(operation) = restore_baseline(inner, identity) {
        notify_state(inner);
        operation.token.cancel();
    }
}

/// Ends the current operation `identity` and installs its saved stable state.
/// Returns `None` when the operation is stale or the resource is disposed.
fn restore_baseline<T, D>(inner: &Inner<T, D>, identity: u64) -> Option<Operation<T>>
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    let (operation, replaced_state) = {
        let mut machine = lock(&inner.machine);
        if machine.disposed
            || machine
                .operation
                .as_ref()
                .map(|operation| operation.identity)
                != Some(identity)
        {
            return None;
        }
        machine.identity = machine.identity.wrapping_add(1);
        let operation = machine.operation.take().expect("operation checked above");
        let replaced_state =
            std::mem::replace(&mut machine.state, state_from_stable(&operation.baseline));
        (operation, replaced_state)
    };
    // The replaced state is dropped after the machine lock is released.
    drop(replaced_state);
    Some(operation)
}

fn complete_operation<T, D>(inner: &Inner<T, D>, operation: &Operation<T>, result: VmxResult<T>)
where
    T: Clone + Send + 'static,
    D: Dispatcher,
{
    match result {
        Ok(value) => {
            let (previous, committed_identity, replaced) = {
                let mut machine = lock(&inner.machine);
                if machine.disposed
                    || machine.operation.as_ref().map(|current| current.identity)
                        != Some(operation.identity)
                {
                    drop(machine);
                    cleanup(inner, value);
                    return;
                }
                let replaced_operation = machine.operation.take();
                let stable =
                    std::mem::replace(&mut machine.stable, StableState::Ready(value.clone()));
                let replaced_state = std::mem::replace(
                    &mut machine.state,
                    AsyncResourceState::Ready {
                        value: handle(value),
                    },
                );
                (
                    owned_value(stable),
                    machine.identity,
                    (replaced_operation, replaced_state),
                )
            };
            // Replaced values are dropped after the machine lock is released.
            drop(replaced);
            if let Some(previous) = previous {
                cleanup(inner, previous);
            }
            let notify = {
                let machine = lock(&inner.machine);
                !machine.disposed
                    && machine.identity == committed_identity
                    && machine.operation.is_none()
            };
            if notify {
                notify_state(inner);
            }
        }
        // A loader's own cancellation restores the saved stable state, as
        // `cancel` does (ADR-0199, spec/23 §7). A stale one changes nothing.
        Err(VmxError::Cancelled) => restore_after_loader_cancellation(inner, operation.identity),
        Err(error) => {
            let released = {
                let mut machine = lock(&inner.machine);
                if machine.disposed
                    || machine.operation.as_ref().map(|current| current.identity)
                        != Some(operation.identity)
                {
                    None
                } else {
                    let replaced_operation = machine.operation.take();
                    let previous = if inner.retention == AsyncResourceRetention::RetainPrevious {
                        machine.stable.value().cloned()
                    } else {
                        None
                    };
                    let replaced_stable = std::mem::replace(
                        &mut machine.stable,
                        StableState::Error(previous.clone(), error.clone()),
                    );
                    let replaced_state = std::mem::replace(
                        &mut machine.state,
                        AsyncResourceState::Error {
                            previous: previous.map(handle),
                            error,
                        },
                    );
                    Some((replaced_operation, replaced_stable, replaced_state))
                }
            };
            // Replaced values are dropped after the machine lock is released.
            let notify = released.is_some();
            drop(released);
            if notify {
                notify_state(inner);
            }
        }
    }
}

fn state_from_stable<T: Clone>(state: &StableState<T>) -> AsyncResourceState<ValueHandle<T>> {
    match state {
        StableState::Idle => AsyncResourceState::Idle,
        StableState::Ready(value) => AsyncResourceState::Ready {
            value: handle(value.clone()),
        },
        StableState::Error(previous, error) => AsyncResourceState::Error {
            previous: previous.clone().map(handle),
            error: error.clone(),
        },
    }
}

fn owned_value<T>(state: StableState<T>) -> Option<T> {
    match state {
        StableState::Ready(value) | StableState::Error(Some(value), _) => Some(value),
        _ => None,
    }
}

fn cleanup<T, D: Dispatcher>(inner: &Inner<T, D>, value: T) {
    if let Some(cleanup) = &inner.cleanup {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cleanup(value)));
    }
}

/// Records a read of `state`, the resource's native node, which `state`,
/// `resource_status`, `value` and `error` read (R15.1).
fn track_state<T, D: Dispatcher>(inner: &Inner<T, D>) {
    crate::reactive::track_native(&inner.component.core, "state");
}

/// Publishes `state`: a library publication that commits the node first
/// (R9.8, R15.2). An intent's thread publishes, so the change settles there.
fn notify_state<T, D: Dispatcher>(inner: &Inner<T, D>) {
    crate::reactive::publication(&inner.component.core, &["state"], || {
        inner.component.notify_property_changed("state");
        let commands = lock(&inner.commands).clone();
        if let Some(commands) = commands {
            commands.load.raise_can_execute_changed();
            commands.reload.raise_can_execute_changed();
            commands.cancel.raise_can_execute_changed();
        }
    });
}

// Unit-test instrumentation only: while a test holds the admissions, the
// worker of each keyed driver start made meanwhile waits before its
// admission until the hold drops, so a test can disable while starts wait.
#[cfg(test)]
pub(crate) mod admission_hold {
    use crate::{lock, wait};
    use std::sync::{Arc, Condvar, Mutex};

    type Gate = Arc<(Mutex<bool>, Condvar)>;

    static HOLD: Mutex<Option<Gate>> = Mutex::new(None);

    /// Holds the admissions of the starts made until the guard drops.
    pub(crate) struct Held(Gate);

    pub(crate) fn hold() -> Held {
        let gate = Gate::default();
        *lock(&HOLD) = Some(Arc::clone(&gate));
        Held(gate)
    }

    impl Drop for Held {
        fn drop(&mut self) {
            *lock(&HOLD) = None;
            *lock(&self.0 .0) = true;
            self.0 .1.notify_all();
        }
    }

    pub(super) fn current() -> Option<Gate> {
        lock(&HOLD).clone()
    }

    pub(super) fn wait_for(gate: Option<Gate>) {
        if let Some(gate) = gate {
            let mut open = lock(&gate.0);
            while !*open {
                open = wait(&gate.1, open);
            }
        }
    }
}

// Unit-test instrumentation only: counts the times a load's waiting thread
// blocks before the load settles, and reports each block to an optional
// observer before the thread waits.
#[cfg(test)]
mod load_waits {
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc::Sender;

    thread_local! {
        static WAITS: Cell<usize> = const { Cell::new(0) };
        static OBSERVER: RefCell<Option<Sender<()>>> = const { RefCell::new(None) };
    }

    pub(super) fn record() {
        WAITS.with(|waits| waits.set(waits.get() + 1));
        OBSERVER.with(|observer| {
            if let Some(observer) = observer.borrow().as_ref() {
                let _ = observer.send(());
            }
        });
    }

    pub(super) fn counted<R>(observer: Option<Sender<()>>, work: impl FnOnce() -> R) -> (R, usize) {
        OBSERVER.with(|slot| *slot.borrow_mut() = observer);
        let before = WAITS.with(Cell::get);
        let result = work();
        (result, WAITS.with(Cell::get) - before)
    }
}

#[cfg(test)]
mod tests {
    use super::{load_waits, run_intent, StartIntent};
    use crate::sync_support::worker_spawns;
    use crate::{AsyncResourceStatus, AsyncResourceVm, CancellationToken};
    use std::sync::{mpsc, Mutex};
    use std::thread;
    use std::time::Duration;

    const BOUND: Duration = Duration::from_secs(5);
    // How long a parked waiter is given to block again before its report is
    // released. It bounds only the no-polling probe, never the block count.
    const QUIET_PERIOD: Duration = Duration::from_millis(250);
    // Further blocks, each within QUIET_PERIOD of the one before, that mark a
    // polling waiter. A waiter parked on its loader blocks again only after a
    // spurious wakeup, which some runners produce more than once.
    const POLLING_BLOCKS: usize = 5;

    // Runs one load on a helper thread, so a waiter that never wakes fails
    // the bound instead of hanging the test, and returns how often it blocked.
    // `observer` receives one message per block, before the block.
    fn waits_for_one_load(
        resource: &AsyncResourceVm<i32>,
        intent: StartIntent,
        observer: Option<mpsc::Sender<()>>,
    ) -> usize {
        let inner = resource.inner.clone();
        let (reported, report) = mpsc::channel();
        thread::spawn(move || {
            let (result, waits) = load_waits::counted(observer, || {
                run_intent(inner, intent, CancellationToken::new())
            });
            let _ = reported.send((result, waits));
        });
        let (result, waits) = report
            .recv_timeout(BOUND)
            .expect("the waiting load returned");
        result.expect("the load returned Ok");
        waits
    }

    #[test]
    fn a_waiting_load_blocks_until_its_loader_reports_instead_of_polling() {
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let resource = AsyncResourceVm::new("resource", move |_| {
            let _ = released.lock().unwrap().recv();
            Ok(1)
        });
        let (blocked, parked) = mpsc::channel();
        let reporter = thread::spawn(move || {
            // The loader reports only after the waiter's first block, not
            // after a wall-clock delay, so the report never precedes the block.
            parked.recv_timeout(BOUND).expect("the waiter blocked");
            // Probe for blocks after the first. A waiter parked on its loader
            // makes none, or a few after spurious wakeups, so a probe times out.
            // A polling waiter blocks on every poll and fills every probe, so
            // the report then reaches it after more than POLLING_BLOCKS blocks,
            // which the bound below rejects.
            for _ in 0..POLLING_BLOCKS {
                if parked.recv_timeout(QUIET_PERIOD).is_err() {
                    break;
                }
            }
            release.send(()).unwrap();
        });

        let waits = waits_for_one_load(&resource, StartIntent::Load, Some(blocked));
        reporter.join().unwrap();

        assert_eq!(resource.value(), Some(1));
        assert!(
            waits <= POLLING_BLOCKS,
            "the waiter blocked {waits} times before its loader reported (at most {POLLING_BLOCKS} tolerated)"
        );
    }

    #[test]
    fn cancellation_wakes_a_waiting_load_without_polling() {
        let (release, released) = mpsc::channel::<()>();
        let released = Mutex::new(released);
        let resource = AsyncResourceVm::new("resource", move |_| {
            let _ = released.lock().unwrap().recv();
            Ok(1)
        });
        let (blocked, parked) = mpsc::channel();
        let canceller = {
            let resource = resource.clone();
            thread::spawn(move || {
                // The cancellation is ordered after the waiter's first block,
                // not after a wall-clock delay, so it never lands before the
                // waiter has blocked on this load.
                parked.recv_timeout(BOUND).expect("the waiter blocked");
                // Probe for blocks after the first, before cancelling. A waiter
                // parked on its loader makes none, or a few after spurious
                // wakeups, so a probe times out. A polling waiter blocks on every
                // poll and fills every probe.
                let mut further = 0usize;
                while further < POLLING_BLOCKS && parked.recv_timeout(QUIET_PERIOD).is_ok() {
                    further += 1;
                }
                resource.cancel();
                further
            })
        };

        let waits = waits_for_one_load(&resource, StartIntent::Load, Some(blocked));
        let further = canceller.join().unwrap();
        release.send(()).unwrap();

        assert_eq!(resource.resource_status(), AsyncResourceStatus::Idle);
        // Fewer than POLLING_BLOCKS further blocks are tolerated, as in the
        // sibling test, because a condition variable may wake spuriously inside
        // the probe. POLLING_BLOCKS further blocks mean the waiter polls.
        assert!(
            further < POLLING_BLOCKS,
            "the waiter blocked {further} more times within {QUIET_PERIOD:?} of its first block (a polling waiter reaches {POLLING_BLOCKS})"
        );
        // The first block and the tolerated spurious wakeups.
        assert!(
            waits <= POLLING_BLOCKS,
            "the waiter blocked {waits} times before its cancellation (at most {POLLING_BLOCKS} tolerated)"
        );
    }

    #[test]
    fn each_load_uses_one_waiting_worker_and_one_loader_worker() {
        let resource = AsyncResourceVm::new("resource", |_| Ok(1));

        let (load, waiting_workers) = worker_spawns::counted(|| resource.load_async());
        load.join().unwrap().unwrap();
        let (reload, loader_workers) = worker_spawns::counted(|| {
            run_intent(
                resource.inner.clone(),
                StartIntent::Reload,
                CancellationToken::new(),
            )
        });
        reload.unwrap();

        assert_eq!((waiting_workers, loader_workers), (1, 1));
        assert_eq!(resource.value(), Some(1));
    }

    /// Native tracking of `state` (R15.1, R15.2, R9.8). Each intent runs on the
    /// test thread through `run_intent`: the loader cancels the external token
    /// `ext`, waits for its own token and returns `Cancelled`, so the Loading send
    /// and the restore send of `cancel_operation` both run on the test thread.
    /// Ready cannot be observed there: `complete_operation` runs on the loader's
    /// worker, and the late result is stale.
    mod reactive {
        use super::super::{run_intent, StartIntent};
        use crate::reactive::tests::support::{serial, Log};
        use crate::reactive::{activate, Computed};
        use crate::{
            AsyncResourceVm, CancellationToken, ComponentVm, Message, MessageHub, NullDispatcher,
            VmxError, VmxResult,
        };
        use std::sync::{mpsc, Arc, Mutex};
        use std::thread;
        use std::time::Duration;

        /// Clones the named handles into a closure, as in the reactive tests.
        macro_rules! with {
            ($($name:ident),* => $body:expr) => {{
                $(let $name = $name.clone();)*
                $body
            }};
        }

        /// A loader that cancels `ext`, then returns `Cancelled` once its own
        /// token is cancelled.
        fn cancelling(
            ext: &CancellationToken,
        ) -> impl Fn(CancellationToken) -> VmxResult<i32> + Send + Sync + 'static {
            let ext = ext.clone();
            move |token| {
                let (cancelled, wait) = mpsc::channel();
                let cancelled = Mutex::new(cancelled);
                let _registration = token.on_cancel(Arc::new(move || {
                    let _ = cancelled.lock().unwrap().send(());
                }));
                ext.cancel();
                while !token.is_cancelled() {
                    let _ = wait.recv_timeout(Duration::from_secs(5));
                }
                Err(VmxError::Cancelled)
            }
        }

        /// A resource that W owns, and W's activated computed over its state.
        fn owned(
            hub: &MessageHub,
            ext: &CancellationToken,
        ) -> (AsyncResourceVm<i32>, ComponentVm, Computed<String>) {
            let resource = AsyncResourceVm::with_services(
                "resource",
                hub.clone(),
                NullDispatcher::new(),
                cancelling(ext),
            );
            let w = ComponentVm::with_services("w", hub.clone(), NullDispatcher::new());
            w.own_member(&resource).unwrap();
            let status = w
                .reactive()
                .computed(
                    "phase",
                    with!(resource => move || format!("{:?}", resource.resource_status())),
                )
                .unwrap();
            (resource, w, status)
        }

        fn load_on_this_thread(resource: &AsyncResourceVm<i32>, ext: &CancellationToken) {
            run_intent(resource.inner.clone(), StartIntent::Load, ext.clone()).unwrap();
        }

        #[test]
        fn a_state_change_re_evaluates_a_computed_over_state_on_the_intent_thread() {
            // R15.1, R15.2: `AsyncResourceVm::state`; a hub observer of the state
            // message reads the owner's computed fresh (prototype:
            // attack-r2-ordering OR1, with a resource that W owns).
            let _serial = serial();
            let hub = MessageHub::new();
            let ext = CancellationToken::new();
            let (resource, w, status) = owned(&hub, &ext);
            activate(&w);
            assert_eq!(status.get(), "Idle");
            let seen = Log::new();
            let test_thread = thread::current().id();
            let resource_id = resource.id();
            let _observer = hub.subscribe(with!(resource, status, seen => move |message| {
                assert_eq!(thread::current().id(), test_thread, "a delivery off the test thread");
                if let Message::PropertyChanged(message) = message {
                    if message.sender_id == resource_id && message.property_name == "state" {
                        seen.push(format!(
                            "state={:?} status={}",
                            resource.resource_status(),
                            status.get()
                        ));
                    }
                }
            }));
            let recorder = hub.record(64);
            load_on_this_thread(&resource, &ext);
            assert_eq!(
                seen.take(),
                ["state=Loading status=Loading", "state=Idle status=Idle"]
            );
            let names: Vec<String> = recorder
                .messages()
                .into_iter()
                .filter_map(|message| match message {
                    Message::PropertyChanged(message) => {
                        Some(format!("{}.{}", message.sender_name, message.property_name))
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(
                names,
                ["resource.state", "w.phase", "resource.state", "w.phase"]
            );
        }

        #[test]
        fn a_local_observer_subscribed_before_the_owner_activated_reads_its_computed_fresh() {
            // R15.2 (prototype: attack-r2-ordering OR3, with a resource that W owns)
            let _serial = serial();
            let hub = MessageHub::new();
            let ext = CancellationToken::new();
            let (resource, w, status) = owned(&hub, &ext);
            let seen = Log::new();
            let _local = resource
                .property_changed()
                .subscribe(with!(resource, status, seen => move |name| {
                    if name == "state" {
                        seen.push(format!("state={:?} status={}", resource.resource_status(), status.get()));
                    }
                }));
            activate(&w);
            load_on_this_thread(&resource, &ext);
            assert_eq!(
                seen.take(),
                ["state=Loading status=Loading", "state=Idle status=Idle"]
            );
        }

        #[test]
        fn a_state_send_delivers_the_queued_announcements_of_the_resource_first() {
            // R9.8: `notify_state` is a send outside the graph.
            let _serial = serial();
            let hub = MessageHub::new();
            let ext = CancellationToken::new();
            let p = AsyncResourceVm::with_services(
                "p",
                hub.clone(),
                NullDispatcher::new(),
                cancelling(&ext),
            );
            let reactive = p.reactive();
            let a = reactive.observable("a", 0).unwrap();
            reactive
                .computed("b", with!(a => move || a.get() + 1))
                .unwrap();
            activate(&p);
            let p_id = p.id();
            let started = std::sync::atomic::AtomicBool::new(false);
            let _load = hub.subscribe(with!(p, ext => move |message| {
                if let Message::PropertyChanged(message) = message {
                    if message.sender_id == p_id
                        && message.property_name == "a"
                        && !started.swap(true, std::sync::atomic::Ordering::SeqCst)
                    {
                        load_on_this_thread(&p, &ext);
                    }
                }
            }));
            let recorder = hub.record(64);
            a.set(1).unwrap();
            let names: Vec<String> = recorder
                .messages()
                .into_iter()
                .filter_map(|message| match message {
                    Message::PropertyChanged(message) => Some(message.property_name.to_string()),
                    _ => None,
                })
                .collect();
            assert_eq!(names, ["a", "b", "state", "state"]);
        }
    }
}
