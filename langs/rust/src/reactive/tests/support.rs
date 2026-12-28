//! Test support: the serial guard, a test view-model that owns nodes, an owner
//! whose disposal a test controls, recorders, and probes of a view-model's
//! registrations.

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::reactive::diagnostics::{
    drop_waiting, reset_reports, set_diagnostics_scheduler, set_report_sink,
};
use crate::reactive::{
    activate_node, graph, payload_text, set_development_diagnostics, take_reports, with_local,
    Derived, Frame, Node, NodeOwner, NodeValue, OwnerCore, Reactive, Source,
};
use crate::{
    lock, ComponentVm, Dispatcher, Message, MessageHub, MessageRecorder, NullDispatcher,
    PropertyChangedStream, PropertyChangedSubscription, Subscription, VirtualTimeScheduler,
    VmxError, VmxResult,
};

static SERIAL: Mutex<()> = Mutex::new(());

/// Serializes the reactive tests, because the drain queue, the override and
/// the diagnostics are process-wide. A test starts with the override at
/// `Some(false)`, so no diagnostic runs and the drain bound (R9.6) is off in
/// every build: a test that needs either one, or the `None` default, sets the
/// override itself. The later tasks of the diagnostics go to `scheduler`,
/// which the test advances. The guard resets every setting when it drops,
/// also after a panic. While it lives, the library operations of its thread
/// take the drain gate, as they do on every thread once #2168 turns native
/// tracking on.
pub(crate) struct ReactiveTestGuard {
    pub(crate) scheduler: VirtualTimeScheduler,
    _guard: MutexGuard<'static, ()>,
}

pub(crate) fn serial() -> ReactiveTestGuard {
    let guard = SERIAL.lock().unwrap_or_else(PoisonError::into_inner);
    let scheduler = VirtualTimeScheduler::new();
    set_development_diagnostics(Some(false));
    set_diagnostics_scheduler(Some(Arc::new(scheduler.clone())));
    set_report_sink(None);
    reset_reports();
    take_reports();
    take_library_gate(true);
    ReactiveTestGuard {
        scheduler,
        _guard: guard,
    }
}

impl Drop for ReactiveTestGuard {
    fn drop(&mut self) {
        take_library_gate(false);
        set_development_diagnostics(None);
        set_diagnostics_scheduler(None);
        set_report_sink(None);
        reset_reports();
        drop_waiting();
    }
}

/// Makes the library operations of this thread take the drain gate, or not.
pub(crate) fn take_library_gate(gated: bool) {
    with_local(|local| local.gated = gated);
}

/// A shared list that closures append to.
pub(crate) struct Log<T = String>(Arc<Mutex<Vec<T>>>);

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Default for Log<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }
}

impl Log {
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

impl<T> Log<T> {
    pub(crate) fn push(&self, item: impl Into<T>) {
        lock(&self.0).push(item.into());
    }

    /// The items so far, and clears the list.
    pub(crate) fn take(&self) -> Vec<T> {
        std::mem::take(&mut *lock(&self.0))
    }

    pub(super) fn len(&self) -> usize {
        lock(&self.0).len()
    }
}

/// A view-model that owns graph nodes: a `ComponentVm` and its owner.
pub(super) struct TestVm {
    pub(super) vm: ComponentVm,
    pub(super) owner: Arc<NodeOwner>,
    /// The computeds in creation order; `activate` baselines them.
    computeds: Mutex<Vec<Arc<Node>>>,
}

impl TestVm {
    pub(super) fn new(name: &str) -> Self {
        Self::build(ComponentVm::new(name), true)
    }

    /// A view-model whose development switch is `development_diagnostics` (R19.11).
    pub(super) fn with_switch(name: &str, development_diagnostics: bool) -> Self {
        Self::build(ComponentVm::new(name), development_diagnostics)
    }

    pub(super) fn on_hub(name: &str, hub: &MessageHub) -> Self {
        let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
        Self::build(vm, true)
    }

    fn build(vm: ComponentVm, development_diagnostics: bool) -> Self {
        let owner = NodeOwner::new(vm.core.downgrade(), "ComponentVm", development_diagnostics);
        Self {
            vm,
            owner,
            computeds: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn state<T: NodeValue>(&self, name: &'static str, initial: T) -> Source<T> {
        Source::state(Some(&self.owner), name, initial)
    }

    pub(super) fn state_with<T: NodeValue>(
        &self,
        name: &'static str,
        initial: T,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> Source<T> {
        Source::state_with(Some(&self.owner), name, initial, equals)
    }

    pub(super) fn computed<T: NodeValue>(
        &self,
        name: &'static str,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
    ) -> Derived<T> {
        self.register(Derived::computed(Some(&self.owner), name, evaluate))
    }

    pub(super) fn computed_with<T: NodeValue>(
        &self,
        name: &'static str,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> Derived<T> {
        self.register(Derived::computed_with(
            Some(&self.owner),
            name,
            evaluate,
            equals,
        ))
    }

    fn register<T: NodeValue>(&self, derived: Derived<T>) -> Derived<T> {
        lock(&self.computeds).push(Arc::clone(&derived.node));
        derived
    }

    pub(super) fn memo<T: NodeValue>(
        &self,
        evaluate: impl Fn(Option<&T>) -> T + Send + Sync + 'static,
    ) -> Derived<T> {
        Derived::memo(Some(&self.owner), "memo", evaluate)
    }

    /// An effect at graph level: a reaction frame of kind `effect`.
    pub(super) fn effect(&self, run: impl Fn() + Send + Sync + 'static) -> Arc<Frame> {
        Frame::reaction(&self.owner, "effect", run)
    }

    /// Activates the computeds in creation order (R4.1 at graph level).
    pub(super) fn activate(&self) {
        let computeds = lock(&self.computeds).clone();
        for node in &computeds {
            activate_node(node);
        }
    }

    /// Records the property names of this view-model's hub.
    pub(super) fn names(&self) -> Names {
        Names::of(&self.vm.hub())
    }

    /// Subscribes `handler` to the VM-local names.
    pub(super) fn on_local(
        &self,
        handler: impl Fn(&str) + Send + Sync + 'static,
    ) -> PropertyChangedSubscription {
        self.vm.property_changed().subscribe(handler)
    }

    /// Records `hub:<sender>.<name>` and `local:<vm>.<name>` in delivery order.
    pub(super) fn deliveries(&self) -> Deliveries {
        deliveries(&self.vm.hub(), &self.vm.property_changed(), &self.vm.name())
    }
}

/// Records `hub:<sender>.<name>` from `hub` and `local:<vm_name>.<name>` from
/// `local` in delivery order. Subscribing to `local` activates its view-model
/// (R4.2 b).
pub(super) fn deliveries(
    hub: &MessageHub,
    local: &PropertyChangedStream,
    vm_name: &str,
) -> Deliveries {
    let log = Log::new();
    let hub = hub.subscribe(with!(log => move |message| {
        if let Message::PropertyChanged(message) = message {
            log.push(format!("hub:{}.{}", message.sender_name, message.property_name));
        }
    }));
    let vm_name = vm_name.to_string();
    let local =
        local.subscribe(with!(log => move |name| log.push(format!("local:{vm_name}.{name}"))));
    Deliveries {
        log,
        _hub: hub,
        _local: local,
    }
}

/// The property names that a hub accepts, as `<sender>.<name>`.
pub(super) struct Names(MessageRecorder);

impl Names {
    pub(super) fn of(hub: &MessageHub) -> Self {
        Self(hub.record(64))
    }

    /// The names so far, and clears the recorder.
    pub(super) fn take(&self) -> Vec<String> {
        let names = self
            .0
            .messages()
            .into_iter()
            .filter_map(|message| match message {
                Message::PropertyChanged(message) => {
                    Some(format!("{}.{}", message.sender_name, message.property_name))
                }
                _ => None,
            })
            .collect();
        self.0.clear();
        names
    }
}

pub(super) struct Deliveries {
    pub(super) log: Log,
    _hub: Subscription,
    _local: PropertyChangedSubscription,
}

/// An owner whose disposal the test controls; it records its announcements.
pub(super) struct Gate {
    name: &'static str,
    gone: Arc<AtomicBool>,
    announced: Log,
}

impl OwnerCore for Gate {
    fn name(&self) -> Option<String> {
        Some(self.name.to_string())
    }

    fn is_disposed(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    fn announce(&self, name: Cow<'static, str>) {
        self.announced.push(name.into_owned());
    }
}

/// A gate owner labeled `<class>(<name>)`, its disposal flag and its
/// announcements.
pub(super) fn gate(
    class: &'static str,
    name: &'static str,
    announced: &Log,
) -> (Arc<NodeOwner>, Arc<AtomicBool>) {
    let gone = Arc::new(AtomicBool::new(false));
    let core = Gate {
        name,
        gone: Arc::clone(&gone),
        announced: announced.clone(),
    };
    (NodeOwner::new(core, class, true), gone)
}

pub(super) fn names(nodes: &[Arc<Node>]) -> Vec<String> {
    nodes.iter().map(|node| node.name.to_string()).collect()
}

/// The names of the nodes that `frame` read in its last run.
pub(super) fn frame_sources(frame: &Frame) -> Vec<String> {
    names(&lock(&frame.data).sources)
}

pub(super) fn frame_versions(frame: &Frame) -> Vec<u64> {
    lock(&frame.data).versions.clone()
}

/// The names of the nodes that `derived` read in its last evaluation.
pub(super) fn sources<T>(derived: &Derived<T>) -> Vec<String> {
    names(&lock(&derived.node.data).sources)
}

/// The number of live consumers that read `node`.
pub(super) fn observers(node: &Node) -> usize {
    lock(&node.data)
        .observers
        .values()
        .filter(|observer| observer.is_live())
        .count()
}

/// The queued announcements of `owner` (R9.8).
pub(super) fn queued_announcements(owner: &Arc<NodeOwner>) -> usize {
    graph()
        .queued_announcements
        .get(&owner.key())
        .copied()
        .unwrap_or(0)
}

/// True when the drain queue is empty and no drain runs.
pub(super) fn idle() -> bool {
    let graph = graph();
    graph.queue.is_empty() && graph.drainer.is_none() && graph.queued_announcements.is_empty()
}

/// The names that the view-model of `reactive` registered, in name order.
pub(super) fn registered<D: Dispatcher>(reactive: &Reactive<D>) -> Vec<String> {
    let state = reactive
        .core
        .upgrade()
        .and_then(|core| core.with_reactive(|reactive| reactive.state.clone()));
    state.map_or_else(Vec::new, |state| {
        lock(&state.registry).names.keys().cloned().collect()
    })
}

/// The owner of the nodes that the view-model of `reactive` registers.
pub(super) fn owner_of<D: Dispatcher>(reactive: &Reactive<D>) -> Arc<NodeOwner> {
    let core = reactive.core.upgrade().expect("the view-model is alive");
    let state = core.with_reactive(|reactive| reactive.state.clone());
    Arc::clone(&state.expect("the view-model registered a node").owner)
}

/// The usage error of R3.3.
pub(super) fn is_usage<T>(result: &VmxResult<T>) -> bool {
    matches!(result, Err(VmxError::InvalidArgument(_)))
}

/// The write error of R16.7, as `VmxError::Other` until #2166.
pub(super) fn is_write<T>(result: &VmxResult<T>) -> bool {
    matches!(result, Err(VmxError::Other(text)) if text.contains("inside an evaluation frame"))
}

/// The cycle error of R16.8, as `VmxError::Other` until #2166.
pub(super) fn is_cycle_error<T>(result: &VmxResult<T>) -> bool {
    matches!(result, Err(VmxError::Other(text)) if text.contains("read during its own evaluation"))
}

/// The text of a panic that `f` raised.
pub(super) fn panic_of(f: impl FnOnce()) -> String {
    let payload: Box<dyn Any + Send> =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).expect_err("the call panics");
    payload_text(&*payload)
}
