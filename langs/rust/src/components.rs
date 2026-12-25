//! Modeled leaf view models, read-only wrappers, and builders.
//!
//! Spec: `spec/05-component-vm.md`.

use super::{
    clone_locked, fmt, lock, retain_first_failure, Arc, ComponentCore, ConstructionStatus,
    Dispatcher, LifecycleOperation, MessageHub, ModelHint, Mutex, NullDispatcher,
    PropertyChangedSubscription, RelayCommand, Subscription, TreeNode, VmNode, VmxError, VmxResult,
};
use std::any::Any;
use std::cell::RefCell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicU64, Ordering};

/// A callback that receives the new model after an accepted model change.
///
/// [`ComponentVmBuilder::on_model_changed`] and
/// [`ComponentVmOptions::on_model_changed`] install it (spec/05 §3.2).
pub type ModelChangedCallback<M> = Arc<dyn Fn(&M) + Send + Sync>;

/// Identifies the role a view model plays in the VM hierarchy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewModelType {
    /// A modeled or unmodeled leaf component.
    Component,
    /// A modeled leaf component whose model is immutable.
    ReadOnlyComponent,
    /// A heterogeneous fixed-slot aggregate.
    Aggregate,
    /// A homogeneous non-selectable group.
    Group,
    /// A homogeneous selectable composite.
    Composite,
}

/// The built-in command set of a view-model, built on its first read (#2504).
///
/// A set first built after `dispose` is disposed at once, so it holds no
/// subscription; a read after disposal returns the same disposed set.
#[derive(Default)]
pub(crate) struct LazyCommands {
    state: Mutex<LazyCommandsState>,
}

#[derive(Default)]
struct LazyCommandsState {
    commands: Option<ComponentCommands>,
    disposed: bool,
}

impl LazyCommands {
    /// Returns the set, building it with `build` on the first read.
    pub(crate) fn get_or_build(
        &self,
        build: impl FnOnce() -> ComponentCommands,
    ) -> ComponentCommands {
        let mut state = lock(&self.state);
        if let Some(commands) = &state.commands {
            return commands.clone();
        }
        let commands = build();
        if state.disposed {
            commands.dispose();
        }
        state.commands = Some(commands.clone());
        commands
    }

    /// Reports whether the set has been built (test-only).
    #[cfg(all(test, feature = "test-seams"))]
    pub(crate) fn is_built(&self) -> bool {
        lock(&self.state).commands.is_some()
    }

    /// Marks the slot disposed and disposes a built set after releasing the lock.
    pub(crate) fn dispose(&self) {
        let built = {
            let mut state = lock(&self.state);
            state.disposed = true;
            state.commands.clone()
        };
        if let Some(commands) = built {
            commands.dispose();
        }
    }
}

#[derive(Clone)]
pub(crate) struct ComponentCommands {
    select: RelayCommand,
    deselect: RelayCommand,
    select_next: RelayCommand,
    select_previous: RelayCommand,
    reconstruct: RelayCommand,
    status_subscription: Arc<PropertyChangedSubscription>,
    selection_subscription: Arc<Subscription>,
}

impl ComponentCommands {
    pub(crate) fn new<D: Dispatcher, F>(core: &ComponentCore<D>, reconstruct_action: F) -> Self
    where
        F: Fn() -> VmxResult<()> + Send + Sync + 'static,
    {
        Self::with_liveness(core, || true, reconstruct_action)
    }

    /// Builds the commands of a container whose reconstruct action holds the
    /// container weakly. The reconstruct predicate is also false once
    /// `alive` is false, so a stored command that outlives its container is
    /// disabled rather than enabled with no effect (#1483). An error that
    /// `reconstruct_action` returns is reported on the reconstruct command's
    /// error stream (ADR-0263).
    pub(crate) fn with_liveness<D: Dispatcher, A, F>(
        core: &ComponentCore<D>,
        alive: A,
        reconstruct_action: F,
    ) -> Self
    where
        A: Fn() -> bool + Send + Sync + 'static,
        F: Fn() -> VmxResult<()> + Send + Sync + 'static,
    {
        let select = {
            let action_core = core.clone();
            let predicate_core = core.clone();
            RelayCommand::new_shared(move || action_core.select_via_parent())
                .with_can_execute(move || predicate_core.can_select())
                .untracked_predicate()
        };
        let deselect = {
            let action_core = core.clone();
            let predicate_core = core.clone();
            RelayCommand::new_shared(move || action_core.deselect_via_parent())
                .with_can_execute(move || predicate_core.can_deselect())
                .untracked_predicate()
        };
        let reconstruct = {
            let predicate_core = core.clone();
            RelayCommand::new_reporting(reconstruct_action)
                .with_can_execute(move || alive() && predicate_core.can_reconstruct())
                .untracked_predicate()
        };
        let select_next = RelayCommand::noop()
            .with_can_execute(|| false)
            .untracked_predicate();
        let select_previous = RelayCommand::noop()
            .with_can_execute(|| false)
            .untracked_predicate();
        // The commands refresh from the core's VM-local status trigger, which
        // fires after each published status (#1608). A shared hub therefore
        // gains no subscriber per command set, and a null hub still refreshes.
        let status_subscription = {
            let commands = [
                select.clone(),
                deselect.clone(),
                select_next.clone(),
                select_previous.clone(),
                reconstruct.clone(),
            ];
            Arc::new(core.status_trigger().subscribe(move |_property| {
                for command in &commands {
                    command.raise_can_execute_changed();
                }
            }))
        };
        // Select and Deselect also re-raise when IsCurrent or the Parent link
        // changes (ADR-0242). The notification is private to this core.
        let selection_subscription = {
            let commands = [select.clone(), deselect.clone()];
            Arc::new(core.selection_inputs_hub().subscribe(move |_message| {
                for command in &commands {
                    command.raise_can_execute_changed();
                }
            }))
        };
        Self {
            select,
            deselect,
            select_next,
            select_previous,
            reconstruct,
            status_subscription,
            selection_subscription,
        }
    }

    pub(crate) fn select(&self) -> RelayCommand {
        self.select.clone()
    }

    pub(crate) fn deselect(&self) -> RelayCommand {
        self.deselect.clone()
    }

    pub(crate) fn select_next(&self) -> RelayCommand {
        self.select_next.clone()
    }

    pub(crate) fn select_previous(&self) -> RelayCommand {
        self.select_previous.clone()
    }

    pub(crate) fn reconstruct(&self) -> RelayCommand {
        self.reconstruct.clone()
    }

    /// Disposes the set. A getter that builds the set after its view-model's
    /// disposal calls it, perhaps inside an evaluation frame, so the
    /// commands' disposal is not refused there (R5.7).
    pub(crate) fn dispose(&self) {
        self.status_subscription.dispose();
        self.selection_subscription.dispose();
        self.select.dispose_now();
        self.deselect.dispose_now();
        self.select_next.dispose_now();
        self.select_previous.dispose_now();
        self.reconstruct.dispose_now();
    }
}

/// One in-flight construct or destruct of a [`ComponentVm`] that walks the
/// component's member view-models (spec/02 §6.1, ADR-0162, ADR-0203).
///
/// This is the Rust analogue of the protected child-transition helper that
/// subclasses of the component base use in the other flavors. Rust has no
/// subclassing, so a consumer view-model type composes a `ComponentVm`, keeps
/// its member view-models in fields, and gives the component a walk closure:
/// a stored walk through [`ComponentVm::on_construct_children`] and
/// [`ComponentVm::on_destruct_children`], which every construct, destruct,
/// reconstruct and reconstruct command runs, or a walk for one call through
/// [`ComponentVm::construct_with_children`],
/// [`ComponentVm::destruct_with_children`], and
/// [`ComponentVm::reconstruct_with_children`]. The component runs its own
/// transition and, after its `on_construct` or `on_destruct` hook succeeds,
/// passes a `ChildTransitions` to the walk closure, on the thread that runs
/// the hook: the background dispatcher for a construct or destruct of a
/// component built with `background(true)`. The closure adds steps:
///
/// - [`transition`](Self::transition) constructs or destructs one child. Steps
///   run in the order they are added, one child at a time: a child starts only
///   after the previous one settled. A child already at the target status is
///   skipped; a child already `Constructing` or `Destructing` is joined, not
///   started again.
/// - [`then`](Self::then) runs a callback once every earlier step settled,
///   before the component publishes its terminal status.
///
/// A child that is still `Constructing` or `Destructing` when its call returns
/// (a background child) keeps the component in its transient status; the
/// remaining steps run, and the component publishes its terminal status, once
/// that child settles. A child that settles anywhere other than the target, or
/// a failing `then` callback, fails the walk: the component rolls back to its
/// prior settled status (`Destructed` after a failed construct, `Constructed`
/// after a failed destruct), and no later step runs. A failure found while the
/// walk method runs is returned from it; a failure found after a background
/// child settles reaches [`ComponentVm::background_errors`]. Siblings that
/// already reached the target are not undone.
///
/// The steps take no order option: pass the children in the order the walk
/// needs, for example in reverse for a reverse-order destruct.
///
/// A reconstruct runs the destruct walk and then the construct walk on the
/// calling thread, also for a component built with `background(true)`
/// (spec/11 §4); background members still settle in the background.
///
/// The handle borrows the transition, so it exists only inside the walk
/// closure; using it from anywhere else does not compile. That is the Rust
/// form of the other flavors' "callable only from the component's own hook"
/// usage error:
///
/// ```compile_fail,E0521
/// use vmx::{ChildTransitions, ComponentVm, VmxResult};
///
/// fn escape<'a>(walk: &ChildTransitions<'a>, slot: &mut Option<&ChildTransitions<'a>>) {
///     *slot = Some(walk);
/// }
///
/// let vm = ComponentVm::new("parent");
/// let mut escaped = None;
/// let run = |walk: &ChildTransitions<'_>| -> VmxResult<()> {
///     escape(walk, &mut escaped);
///     Ok(())
/// };
/// vm.construct_with_children(run).unwrap();
/// ```
///
/// A consumer type with two members:
///
/// ```
/// use vmx::{Command, ComponentVm, ConstructionStatus, VmxResult};
///
/// struct Dashboard {
///     component: ComponentVm,
///     chart: ComponentVm,
///     table: ComponentVm,
/// }
///
/// impl Dashboard {
///     fn new() -> VmxResult<Self> {
///         let dashboard = Self {
///             component: ComponentVm::new("dashboard"),
///             chart: ComponentVm::new("chart"),
///             table: ComponentVm::new("table"),
///         };
///         dashboard.component.own_member(&dashboard.chart)?;
///         dashboard.component.own_member(&dashboard.table)?;
///         // The walks capture the members, never the component (#750).
///         let (chart, table) = (dashboard.chart.clone(), dashboard.table.clone());
///         dashboard.component.on_construct_children(move |walk| {
///             walk.transition(&chart)?;
///             walk.transition(&table)
///         });
///         let (chart, table) = (dashboard.chart.clone(), dashboard.table.clone());
///         dashboard.component.on_destruct_children(move |walk| {
///             walk.transition(&table)?;
///             walk.transition(&chart)
///         });
///         Ok(dashboard)
///     }
/// }
///
/// let dashboard = Dashboard::new().unwrap();
/// dashboard.component.construct().unwrap();
/// assert_eq!(dashboard.table.status(), ConstructionStatus::Constructed);
/// dashboard.component.reconstruct_command().execute();
/// assert_eq!(dashboard.chart.status(), ConstructionStatus::Constructed);
/// dashboard.component.destruct().unwrap();
/// assert_eq!(dashboard.chart.status(), ConstructionStatus::Destructed);
/// dashboard.component.dispose().unwrap();
/// assert_eq!(dashboard.chart.status(), ConstructionStatus::Disposed);
/// ```
pub struct ChildTransitions<'a, D: Dispatcher = NullDispatcher> {
    core: &'a ComponentCore<D>,
    operation: LifecycleOperation,
    /// The first step that failed while the walk closure ran.
    failure: RefCell<Option<VmxError>>,
    /// Keeps the handle on the thread that runs the walk.
    _walk_thread: PhantomData<*const ()>,
}

impl<'a, D: Dispatcher> ChildTransitions<'a, D> {
    fn new(core: &'a ComponentCore<D>, operation: LifecycleOperation) -> Self {
        Self {
            core,
            operation,
            failure: RefCell::new(None),
            _walk_thread: PhantomData,
        }
    }

    /// Constructs (in a construct walk) or destructs (in a destruct walk)
    /// `child` as the next step, after every earlier step settled.
    ///
    /// The step skips a child already at the target status and joins a child
    /// already in the transient status instead of starting it again, so its
    /// hook does not run twice. A background child keeps the parent transient
    /// until it settles.
    ///
    /// Returns the failure of a step that settled while this call ran.
    /// After a step failed, later calls start no child and return the same
    /// failure, and the walk fails even when the closure drops the error.
    /// Once the component is disposed, the step starts no child and returns
    /// `Ok(())` (spec/02 §2.4).
    pub fn transition<N: VmNode>(&self, child: &N) -> VmxResult<()> {
        self.step(|| self.core.transition_or_join_child(child, self.operation))
    }

    /// Runs `after` once every earlier step settled at the target, before the
    /// parent publishes its terminal status. An `Err` (or a panic) from
    /// `after` rolls the parent back like a failing child.
    ///
    /// When a background child is still in flight, `after` is queued on the
    /// parent and runs when that child settles. It must therefore not capture
    /// the parent `ComponentVm` or a value that holds it: the parent would then
    /// own itself, and a parent waiting on a child that never settles would
    /// never be freed (#750). Capture the members (for example clones of the hub or of the children) instead.
    ///
    /// Once the component is disposed, `after` does not run, and this returns
    /// `Ok(())` (spec/02 §2.4).
    pub fn then<F>(&self, after: F) -> VmxResult<()>
    where
        F: FnOnce() -> VmxResult<()> + Send + 'static,
    {
        self.step(|| self.core.child_then(after))
    }

    fn step(&self, run: impl FnOnce() -> VmxResult<()>) -> VmxResult<()> {
        if let Some(error) = self.failure.borrow().clone() {
            return Err(error);
        }
        let result = run();
        if let Err(error) = &result {
            self.failure
                .borrow_mut()
                .get_or_insert_with(|| error.clone());
        }
        result
    }

    /// The walk's result: the closure's own error first, then the first step
    /// failure the closure did not propagate.
    fn finish(self, result: VmxResult<()>) -> VmxResult<()> {
        result?;
        self.failure.into_inner().map_or(Ok(()), Err)
    }
}

/// Runs `walk` as the member walk of the transition `operation` in flight
/// on `core`.
fn run_walk<D, F>(core: &ComponentCore<D>, operation: LifecycleOperation, walk: F) -> VmxResult<()>
where
    D: Dispatcher,
    F: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()>,
{
    let transitions = ChildTransitions::new(core, operation);
    let result = walk(&transitions);
    transitions.finish(result)
}

/// Runs `operation` on `core` and, after its hook, the walk closure, on the
/// calling thread.
fn walk_children<D, F>(
    core: &ComponentCore<D>,
    operation: LifecycleOperation,
    walk: F,
) -> VmxResult<()>
where
    D: Dispatcher,
    F: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()>,
{
    core.transition_with(operation, || run_walk(core, operation, walk))
}

/// Runs `operation` on `core` and, after its hook, the walk closure, where
/// the hook runs: on the background dispatcher for a component built with
/// `background(true)`, otherwise on the calling thread (ADR-0203).
fn walk_children_where_hook_runs<D, F>(
    core: &ComponentCore<D>,
    operation: LifecycleOperation,
    walk: F,
) -> VmxResult<()>
where
    D: Dispatcher,
    F: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
{
    core.transition_with_walk(
        operation,
        Box::new(move |core| run_walk(core, operation, walk)),
    )
}

/// A member walk stored on a [`ComponentVm`] (ADR-0203).
type StoredWalk<D> = Arc<Mutex<dyn FnMut(&ChildTransitions<'_, D>) -> VmxResult<()> + Send>>;

/// The stored construct and destruct member walks that clones of a
/// [`ComponentVm`] share.
struct MemberWalks<D: Dispatcher> {
    construct: Mutex<Option<StoredWalk<D>>>,
    destruct: Mutex<Option<StoredWalk<D>>>,
}

impl<D: Dispatcher> MemberWalks<D> {
    fn new() -> Self {
        Self {
            construct: Mutex::new(None),
            destruct: Mutex::new(None),
        }
    }

    fn slot(&self, operation: LifecycleOperation) -> &Mutex<Option<StoredWalk<D>>> {
        match operation {
            LifecycleOperation::Destruct => &self.destruct,
            _ => &self.construct,
        }
    }

    fn get(&self, operation: LifecycleOperation) -> Option<StoredWalk<D>> {
        lock(self.slot(operation)).clone()
    }

    fn set(&self, operation: LifecycleOperation, walk: StoredWalk<D>) {
        // A replaced walk can hold the last handle to a member; drop it
        // after the slot guard is released.
        let replaced = lock(self.slot(operation)).replace(walk);
        drop(replaced);
    }
}

/// Runs a stored walk as a one-call walk.
fn call_stored<D: Dispatcher>(
    walk: Option<StoredWalk<D>>,
) -> impl FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static {
    move |transitions| walk.map_or(Ok(()), |walk| (lock(&walk))(transitions))
}

/// Runs a construct or destruct of a component with its stored walk, if any.
fn transition_component<D: Dispatcher>(
    core: &ComponentCore<D>,
    walks: &MemberWalks<D>,
    operation: LifecycleOperation,
) -> VmxResult<()> {
    match walks.get(operation) {
        Some(walk) => walk_children_where_hook_runs(core, operation, call_stored(Some(walk))),
        None => core.transition(operation),
    }
}

/// Reconstructs a component: the hooks only, as one synchronous operation,
/// when no walk is stored; otherwise like
/// [`ComponentVm::reconstruct_with_children`] with the stored walks.
fn reconstruct_component<D: Dispatcher>(
    core: &ComponentCore<D>,
    walks: &MemberWalks<D>,
) -> VmxResult<()> {
    core.admit_reconstruct()?;
    let destruct = walks.get(LifecycleOperation::Destruct);
    let construct = walks.get(LifecycleOperation::Construct);
    if destruct.is_none() && construct.is_none() {
        return core.reconstruct();
    }
    reconstruct_walking(core, call_stored(destruct), call_stored(construct))
}

/// The destruct walk, then the construct walk once the destruct reaches
/// `Destructed` (spec/02 §6.1). Both run on the calling thread.
fn reconstruct_walking<D, FD, FC>(
    core: &ComponentCore<D>,
    destruct: FD,
    construct: FC,
) -> VmxResult<()>
where
    D: Dispatcher,
    FD: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()>,
    FC: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
{
    walk_children(core, LifecycleOperation::Destruct, destruct)?;
    core.construct_after_destruct(move |core| {
        walk_children(core, LifecycleOperation::Construct, construct)
    })
}

/// A modeled leaf viewmodel whose name and hint are fixed at construction.
///
/// ```compile_fail
/// use vmx::ComponentVm;
///
/// let vm = ComponentVm::new("component");
/// vm.set_hint("changed".to_string());
/// ```
///
/// Core components expose baseline selection operations but do not opt in to
/// the independent [`crate::Selectable`] capability:
///
/// ```compile_fail
/// use vmx::{ComponentVm, Selectable};
///
/// fn requires_selectable<T: Selectable>(_: &T) {}
/// requires_selectable(&ComponentVm::new("component"));
/// ```
#[derive(Clone)]
pub struct ComponentVm<M = (), D: Dispatcher = NullDispatcher> {
    pub(crate) core: ComponentCore<D>,
    model: Arc<Mutex<M>>,
    /// Counts model replacements; only changed while the model lock is held.
    model_generation: Arc<AtomicU64>,
    model_hint: Option<ModelHint<M>>,
    /// The hint last published as `modeled_hint`; clones share it with the model (ADR-0396).
    published_hint: Arc<Mutex<Option<String>>>,
    on_model_changed: Option<ModelChangedCallback<M>>,
    view_model_type: ViewModelType,
    /// `None` only for a component built by `with_model_without_commands`.
    commands: Option<Arc<LazyCommands>>,
    walks: Arc<MemberWalks<D>>,
}

/// What a model install that replaced the retained model produced (CVM-013).
pub(crate) struct ModelInstall<M> {
    /// The model generation the install produced.
    generation: u64,
    /// The new model's modeled hint, when the component has a hinter.
    hint: Option<String>,
    /// The model the install replaced.
    previous: M,
    /// A copy of the installed model, made after the compare, when the caller asked for one.
    copy: Option<M>,
}

impl ComponentVm<(), NullDispatcher> {
    /// Creates an unmodeled component with null services.
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_services(name, MessageHub::new(), NullDispatcher::new())
    }
}

impl<D: Dispatcher> ComponentVm<(), D> {
    /// Creates an unmodeled component with explicit services.
    pub fn with_services(name: impl Into<String>, hub: MessageHub, dispatcher: D) -> Self {
        Self::with_model(name, (), hub, dispatcher)
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ComponentVm<M, D> {
    /// Creates a modeled component with explicit services.
    pub fn with_model(name: impl Into<String>, model: M, hub: MessageHub, dispatcher: D) -> Self {
        let core = ComponentCore::new("ComponentVm", name, hub, dispatcher);
        let walks = Arc::new(MemberWalks::new());
        // The command set is built on its first read (#2504).
        Self::assemble(core, model, walks, Some(Arc::new(LazyCommands::default())))
    }

    /// Creates a modeled component that builds no command set, so it adds no
    /// hub subscriptions for commands. Its command accessors panic. Only a
    /// hierarchical node uses it for its inner component, and that node keeps
    /// its own commands.
    pub(crate) fn with_model_without_commands(
        name: impl Into<String>,
        model: M,
        hub: MessageHub,
        dispatcher: D,
    ) -> Self {
        let core = ComponentCore::new("ComponentVm", name, hub, dispatcher);
        let walks = Arc::new(MemberWalks::new());
        Self::assemble(core, model, walks, None)
    }

    fn assemble(
        core: ComponentCore<D>,
        model: M,
        walks: Arc<MemberWalks<D>>,
        commands: Option<Arc<LazyCommands>>,
    ) -> Self {
        Self {
            core,
            model: Arc::new(Mutex::new(model)),
            model_generation: Arc::new(AtomicU64::new(0)),
            model_hint: None,
            published_hint: Arc::new(Mutex::new(None)),
            on_model_changed: None,
            view_model_type: ViewModelType::Component,
            commands,
            walks,
        }
    }

    /// Returns this component with a model-derived presentation hint.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier hint, so call this before you clone or share the handle.
    pub fn with_model_hint<F>(self, hint: F) -> Self
    where
        F: Fn(&M) -> String + Send + Sync + 'static,
    {
        Self {
            model_hint: Some(Arc::new(hint)),
            ..self
        }
    }

    /// Returns the stable component identity.
    pub fn id(&self) -> usize {
        self.core.id()
    }

    /// Returns the immutable component name.
    pub fn name(&self) -> String {
        self.core.name()
    }

    /// Returns the immutable role discriminator for this component.
    pub fn view_model_type(&self) -> ViewModelType {
        self.view_model_type
    }

    /// Returns the immutable static presentation hint.
    pub fn hint(&self) -> String {
        self.core.hint()
    }

    /// Computes the current model-derived presentation hint. Without a hinter this
    /// returns an empty string and clones nothing.
    pub fn modeled_hint(&self) -> String {
        crate::reactive::track_native(&self.core, "modeled_hint");
        match &self.model_hint {
            None => String::new(),
            Some(hint) => {
                let model = lock(&self.model).clone();
                hint(&model)
            }
        }
    }

    /// Returns a snapshot of the current model. This clones the model; for a model
    /// that owns heap data, use `M = Arc<T>`, so a clone copies a pointer.
    pub fn model(&self) -> M {
        crate::reactive::track_native(&self.core, "model");
        clone_locked(&self.model)
    }

    /// The model, read untracked: for a getter of a wrapper that is a native
    /// node of its own (R15.1).
    pub(crate) fn peek_model(&self) -> M {
        clone_locked(&self.model)
    }

    /// Publishes a model change without replacing the retained model.
    pub fn republish_model(&self) {
        if crate::reactive::refuse_in_frame("republish_model()").is_err() {
            return;
        }
        // R15.2: `modeled_hint` is computed from the live model, so an
        // in-place change that is republished changes it too.
        let natives: &[&'static str] = if self.model_hint.is_some() {
            &["model", "modeled_hint"]
        } else {
            &["model"]
        };
        crate::reactive::publication(&self.core, natives, || {
            self.core.notify_property_changed("model");
        });
    }

    /// Replaces the model and publishes effective model and modeled-hint changes.
    ///
    /// The hint of the new model, and on the first assignment the hint of the
    /// replaced model, are computed before anything is committed, so a hinter that
    /// panics changes nothing. After the `model` notification, a `modeled_hint`
    /// notification (sent when the hint differs from the last published hint,
    /// ADR-0396) and the builder's `on_model_changed` callback receive the new
    /// model. A nested assignment from a `model` observer already did both for a
    /// newer model, so this call stops there (CVM-013). Equal assignments and
    /// assignments after disposal are inert.
    pub fn set_model(&self, model: M) {
        let _previous = self.replace_model(model);
    }

    /// Replaces the model like [`set_model`](Self::set_model), and returns the
    /// model it replaced when the assignment took effect. It returns `None` for an
    /// equal value and after disposal, when nothing changed.
    pub fn replace_model(&self, model: M) -> Option<M> {
        crate::reactive::mutation_or("replace_model()", None, || self.replace_now(model))
    }

    fn replace_now(&self, model: M) -> Option<M> {
        if self.core.peek_status() == ConstructionStatus::Disposed {
            return None;
        }
        let install = self.install_model(model, self.on_model_changed.is_some())?;
        // R15.2: the model and its hint are installed together (ADR-0282), so
        // they commit as one write before anything is delivered.
        crate::reactive::commit_native(&self.core, &["model", "modeled_hint"]);
        let ModelInstall {
            generation,
            hint,
            previous,
            copy,
        } = install;
        self.core.notify_property_changed("model");
        if self.model_generation() == generation {
            if let Some(new_hint) = hint {
                if self.publish_hint_if_changed(new_hint, generation) {
                    self.core.notify_property_changed("modeled_hint");
                }
            }
            if let (Some(callback), Some(copy)) = (&self.on_model_changed, copy) {
                callback(&copy);
            }
        }
        Some(previous)
    }

    /// Stores `new_hint` as the last published hint, and reports whether `modeled_hint`
    /// must be published: it must when the hint differs from the last one published.
    /// Nothing is stored when `generation` is no longer the current model generation,
    /// so a writer whose model another writer replaced cannot store a stale hint.
    fn publish_hint_if_changed(&self, new_hint: String, generation: u64) -> bool {
        let mut published = lock(&self.published_hint);
        if self.model_generation() != generation {
            return false;
        }
        if published.as_deref() == Some(new_hint.as_str()) {
            return false;
        }
        *published = Some(new_hint);
        true
    }

    /// Installs `model` unless it equals the live model, and describes the install.
    /// The hint of the new model is computed before the install, with no lock held.
    /// On the first assignment, the hint of the replaced model is also computed
    /// before the install, with no lock held. So a failing hinter leaves the model
    /// unchanged (CVM-013), and a hinter that reads this component cannot deadlock.
    /// Only the install that wins the generation check stores that first hint as
    /// the last published hint (ADR-0396), so a nested assignment compares against
    /// the initial hint. `PartialEq` runs on a copy with no lock held, so an `eq`
    /// may read this component; the install re-checks the model generation under
    /// the lock and starts again when another writer got there first. A hinter
    /// runs only for a changed model. `keep_copy` asks for a copy of the installed
    /// model, made after the compare, so an equal assignment clones once. The
    /// install takes the `model` lock, then the `published_hint` lock.
    pub(crate) fn install_model(&self, model: M, keep_copy: bool) -> Option<ModelInstall<M>> {
        loop {
            let (generation, live) = {
                let current = lock(&self.model);
                (
                    self.model_generation.load(Ordering::SeqCst),
                    current.clone(),
                )
            };
            if live == model {
                return None;
            }
            let unseeded = lock(&self.published_hint).is_none();
            let seed = if unseeded {
                self.model_hint.as_ref().map(|hint| hint(&live))
            } else {
                None
            };
            let new_hint = self.model_hint.as_ref().map(|hint| hint(&model));
            let copy = keep_copy.then(|| model.clone());
            let mut current = lock(&self.model);
            if self.model_generation.load(Ordering::SeqCst) != generation {
                continue;
            }
            if let Some(seed) = seed {
                let mut published = lock(&self.published_hint);
                if published.is_none() {
                    *published = Some(seed);
                }
            }
            let installed = self.model_generation.fetch_add(1, Ordering::SeqCst) + 1;
            let previous = std::mem::replace(&mut *current, model);
            return Some(ModelInstall {
                generation: installed,
                hint: new_hint,
                previous,
                copy,
            });
        }
    }

    /// Installs `model` without comparing it and returns the value it
    /// replaced, so the caller can drop that value after releasing its own
    /// locks. No model code runs while the model lock is held.
    pub(crate) fn store_model(&self, model: M) -> M {
        let mut current = lock(&self.model);
        self.model_generation.fetch_add(1, Ordering::SeqCst);
        std::mem::replace(&mut *current, model)
    }

    /// Returns the model generation. A reader that saw a model installed by
    /// [`store_model`](Self::store_model) or `replace_model` then sees a
    /// generation past the one read before that install.
    pub(crate) fn model_generation(&self) -> u64 {
        self.model_generation.load(Ordering::SeqCst)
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
        self.core
            .set_hook(LifecycleOperation::Construct, Arc::new(Mutex::new(hook)));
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
        self.core
            .set_hook(LifecycleOperation::Destruct, Arc::new(Mutex::new(hook)));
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
        self.core
            .set_hook(LifecycleOperation::Dispose, Arc::new(Mutex::new(hook)));
    }

    /// Replaces the member walk that runs after the `on_construct` hook in
    /// every construct of the component, including the construct phase of
    /// [`Self::reconstruct`] and of [`Self::reconstruct_command`] (spec/02
    /// §6.1, ADR-0203).
    ///
    /// See [`ChildTransitions`] for the walk contract. The walk runs where
    /// the hook runs: on the background dispatcher for a construct of a
    /// component built with `background(true)`, on the calling thread
    /// otherwise and in a reconstruct (spec/11 §4). The component keeps the
    /// walk until it is replaced, so the walk must not capture the component
    /// or a value that holds it (#750); capture the members.
    pub fn on_construct_children<F>(&self, walk: F)
    where
        F: FnMut(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
    {
        self.walks
            .set(LifecycleOperation::Construct, Arc::new(Mutex::new(walk)));
    }

    /// Replaces the member walk that runs after the `on_destruct` hook in
    /// every destruct of the component, including the destruct phase of
    /// [`Self::reconstruct`] and of [`Self::reconstruct_command`], as
    /// [`Self::on_construct_children`] does for a construct. Pass the members
    /// in reverse for a reverse-order destruct.
    pub fn on_destruct_children<F>(&self, walk: F)
    where
        F: FnMut(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
    {
        self.walks
            .set(LifecycleOperation::Destruct, Arc::new(Mutex::new(walk)));
    }

    /// Transitions the component to constructed state.
    ///
    /// After the `on_construct` hook, this runs the walk set with
    /// [`Self::on_construct_children`], if any.
    pub fn construct(&self) -> VmxResult<()> {
        transition_component(&self.core, &self.walks, LifecycleOperation::Construct)
    }

    /// Constructs the component and, after its `on_construct` hook, runs
    /// `walk` in place of the stored construct walk to construct its member
    /// view-models (spec/02 §6.1, ADR-0162, ADR-0203).
    ///
    /// See [`ChildTransitions`] for the walk contract: steps run in order,
    /// a background child keeps the component `Constructing` until it
    /// settles, and a failing step rolls the component back to `Destructed`.
    /// A component that is already `Constructed` returns `Ok(())` without
    /// running `walk`, and a rejected transition runs nothing. The hook and
    /// `walk` run on the calling thread, or on the background dispatcher for
    /// a component built with `background(true)`: then this returns
    /// `Ok(())` with the component `Constructing`, and a failure reaches
    /// [`Self::background_errors`] (spec/11 §4).
    ///
    /// # Errors
    ///
    /// The transition's own errors and the first failing step.
    pub fn construct_with_children<F>(&self, walk: F) -> VmxResult<()>
    where
        F: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
    {
        walk_children_where_hook_runs(&self.core, LifecycleOperation::Construct, walk)
    }

    /// Destructs the component and, after its `on_destruct` hook, runs `walk`
    /// in place of the stored destruct walk to destruct its member
    /// view-models (spec/02 §6.1, ADR-0162, ADR-0203).
    ///
    /// See [`ChildTransitions`]. A failing step rolls the component back to
    /// `Constructed`. A component that is already `Destructed` returns
    /// `Ok(())` without running `walk`. The walk runs where the hook runs,
    /// as for [`Self::construct_with_children`]. Pass the members in reverse
    /// for a reverse-order destruct.
    ///
    /// # Errors
    ///
    /// The transition's own errors and the first failing step.
    pub fn destruct_with_children<F>(&self, walk: F) -> VmxResult<()>
    where
        F: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
    {
        walk_children_where_hook_runs(&self.core, LifecycleOperation::Destruct, walk)
    }

    /// Destructs the component through `destruct`, then constructs it through
    /// `construct`, in place of the stored walks (spec/02 §6.1, ADR-0162).
    /// Admission matches [`Self::reconstruct`].
    ///
    /// The construct walk starts once the destruct reaches `Destructed`: now
    /// when the destruct settled synchronously, otherwise when its last
    /// background child settles. A failure of a deferred construct walk
    /// reaches [`Self::background_errors`]. A destruct that rolls back skips
    /// the construct walk. `construct` may be stored on the component until
    /// then, so it must not capture the component or a value that holds it
    /// (#750); capture the members.
    ///
    /// Like [`Self::reconstruct`], this runs the component's own hooks and
    /// both walks on the calling thread also for a component built with
    /// `background(true)` (spec/11 §4); background members still settle in
    /// the background.
    pub fn reconstruct_with_children<FD, FC>(&self, destruct: FD, construct: FC) -> VmxResult<()>
    where
        FD: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()>,
        FC: FnOnce(&ChildTransitions<'_, D>) -> VmxResult<()> + Send + 'static,
    {
        self.core.admit_reconstruct()?;
        reconstruct_walking(&self.core, destruct, construct)
    }

    /// Constructs the component and runs `action` while it is Constructing,
    /// so a container can cascade into its children inside its own legal
    /// transition. A rejected transition runs nothing.
    pub(crate) fn construct_with<F>(&self, action: F) -> VmxResult<()>
    where
        F: FnOnce() -> VmxResult<()>,
    {
        self.core
            .transition_with(LifecycleOperation::Construct, action)
    }

    /// Transitions the component to destructed state.
    ///
    /// After the `on_destruct` hook, this runs the walk set with
    /// [`Self::on_destruct_children`], if any.
    pub fn destruct(&self) -> VmxResult<()> {
        transition_component(&self.core, &self.walks, LifecycleOperation::Destruct)
    }

    /// Destructs and then constructs the component, on the calling thread
    /// also for a component built with `background(true)` (spec/11 §4).
    ///
    /// Each phase runs its hook and then the stored walk of
    /// [`Self::on_destruct_children`] or [`Self::on_construct_children`]
    /// (spec/02 §6.1, ADR-0203). With a stored walk, the construct phase
    /// starts once the destruct reaches `Destructed`, as in
    /// [`Self::reconstruct_with_children`].
    pub fn reconstruct(&self) -> VmxResult<()> {
        reconstruct_component(&self.core, &self.walks)
    }

    /// Stops publishing on the injected hub. A wrapper whose hub contract
    /// excludes lifecycle messages calls this before disposing.
    pub(crate) fn detach_hub(&self) {
        self.core.detach_hub();
    }

    /// Transitions the component to its terminal disposed state.
    ///
    /// Members registered with [`Self::own_member`] are disposed in
    /// registration order, at the same admitted-hook boundary as the
    /// component (spec/02 §2.4, §7.1, LIFE-015). With no construct or
    /// destruct hook of the component running on another thread, the
    /// members are disposed first, before the component publishes `Disposed`
    /// (LIFE-018). While they are disposed, a `construct`, `destruct`, or
    /// `reconstruct` of the component fails as from `Disposed`
    /// ([`VmxError::InvalidLifecycleTransition`]), and the component commits
    /// no status other than `Disposed` (spec/02 §7.2, LIFE-021). With a hook
    /// running on another thread, the component publishes `Disposed` first,
    /// and the members are disposed after that hook returns.
    ///
    /// Every member is attempted; the first failure is returned after the
    /// component's own teardown. While the members are being disposed, any
    /// other `dispose` of the component, re-entrant or from another thread,
    /// returns `Ok(())` at once without waiting; the first call finishes the
    /// work. A component with no members disposes as before.
    pub fn dispose(&self) -> VmxResult<()> {
        crate::reactive::lifecycle("dispose()", || self.dispose_now())
    }

    fn dispose_now(&self) -> VmxResult<()> {
        // R13.3 steps 1 and 2: the disposal starts, and the reactions are
        // torn down before anything is disposed. With native tracking off
        // there is no reaction, and `dispose_then` sets the flag.
        if crate::reactive::native_tracking_enabled() {
            self.core.start_reactive_disposal();
        }
        self.core.abandon_child_settle();
        let Some(members) = self.core.begin_member_disposal() else {
            return Ok(());
        };
        let commands = self.commands.clone();
        let dispose_commands = move || {
            if let Some(commands) = commands {
                commands.dispose();
            }
        };
        if members.is_empty() {
            return self.core.dispose_then(dispose_commands);
        }
        // The cascade can be stored on the core behind a running hook, so it
        // holds the core weakly (#750).
        let core = self.core.downgrade();
        self.core.dispose_with_cascade_then(
            Box::new(move || {
                let mut first_failure = None;
                for member in members {
                    retain_first_failure(&mut first_failure, member);
                }
                if let Some(core) = core.upgrade() {
                    core.finish_member_disposal();
                }
                first_failure
            }),
            dispose_commands,
        )
    }

    /// Returns the current lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.core.status()
    }

    /// Reports whether the component is constructed.
    pub fn is_constructed(&self) -> bool {
        self.core.is_constructed()
    }

    /// Reports whether this constructed component can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.core.can_select()
    }

    /// Selects this component through its owning selectable parent.
    pub fn select(&self) {
        self.core.select_via_parent();
    }

    /// Reports whether this component is the current child of its parent.
    pub fn can_deselect(&self) -> bool {
        self.core.can_deselect()
    }

    /// Deselects this component through its owning selectable parent.
    pub fn deselect(&self) {
        self.core.deselect_via_parent();
    }

    /// Reports whether the component is current in its owning container.
    pub fn is_current(&self) -> bool {
        self.core.is_selected()
    }

    /// Compatibility alias for [`Self::is_current`].
    pub fn is_selected(&self) -> bool {
        self.is_current()
    }

    /// Marks the component as expanded.
    pub fn expand(&self) {
        self.core.set_expanded(true);
    }

    /// Marks the component as collapsed.
    pub fn collapse(&self) {
        self.core.set_expanded(false);
    }

    /// Toggles between expanded and collapsed states.
    pub fn toggle_expansion(&self) {
        self.core.toggle_expanded();
    }

    /// Reports whether the component is expanded.
    pub fn is_expanded(&self) -> bool {
        self.core.is_expanded()
    }

    /// Returns the identity of the current parent, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.core.parent_id()
    }

    fn commands(&self) -> ComponentCommands {
        let lazy = self
            .commands
            .as_ref()
            .expect("a component built without commands has no command accessors");
        lazy.get_or_build(|| {
            let command_core = self.core.clone();
            let command_walks = Arc::clone(&self.walks);
            ComponentCommands::new(&self.core, move || {
                reconstruct_component(&command_core, &command_walks)
            })
        })
    }

    /// Returns the stable command that selects this component through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.commands().select()
    }

    /// Returns the stable command that deselects this component through its parent.
    pub fn deselect_command(&self) -> RelayCommand {
        self.commands().deselect()
    }

    /// Returns the inert baseline next-sibling command.
    pub fn select_next_command(&self) -> RelayCommand {
        self.commands().select_next()
    }

    /// Returns the inert baseline previous-sibling command.
    pub fn select_previous_command(&self) -> RelayCommand {
        self.commands().select_previous()
    }

    /// Returns the stable command that destructs and reconstructs this component.
    ///
    /// The command runs [`Self::reconstruct`], with the hooks and the stored
    /// walks (ADR-0203).
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.commands().reconstruct()
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ComponentVm<M, D> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        &self.core
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ComponentVm<M, D> {
    /// Registers `member` for depth-first disposal (spec/02 §7.1, ADR-0162).
    ///
    /// [`Self::dispose`] disposes the registered members in registration
    /// order, each before the component publishes `Disposed`. When a
    /// construct or destruct hook of the component runs on another thread,
    /// the component publishes `Disposed` first and the members are disposed
    /// after that hook returns (spec/02 §2.4, LIFE-015). A member is not
    /// a container child: registration sets no parent link, adds no selection
    /// state, and does not construct it; transition members through
    /// [`Self::on_construct_children`] and [`Self::on_destruct_children`] or
    /// the one-call walk methods. Clones of the component share the
    /// registrations, and the component keeps a clone of `member` until it is
    /// disposed, so a member must not hold the component (#750). A component
    /// dropped without `dispose()` frees its members: another owner can take
    /// them.
    ///
    /// A member registered once the component's disposal began is disposed
    /// now, and its disposal result is returned. Registering a member twice
    /// keeps one registration.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipCycle`] when `member` is this component (the same
    /// identity) or an owner above it, reached through container parents,
    /// hierarchy parents and member owners;
    /// [`VmxError::InconsistentParent`] when `member` has a container
    /// parent or another view model registered it (ADR-0403);
    /// [`VmxError::OwnershipTransactionInProgress`] when another ownership
    /// transaction holds `member`; the error of disposing a late member.
    pub fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
        self.core.own_member(member)
    }

    /// Returns the hot error stream for fire-and-forget background lifecycle hooks.
    pub fn background_errors(&self) -> crate::LifecycleErrorStream {
        self.core.background_errors()
    }
}

impl_component_family!(
    { M: Clone + PartialEq + Send + 'static, D: Dispatcher } ComponentVm<M, D>,
    hand_own_member,
    hand_background_errors
);

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> TreeNode for ComponentVm<M, D> {}

impl<M, D: Dispatcher> PartialEq for ComponentVm<M, D> {
    fn eq(&self, other: &Self) -> bool {
        self.core.id() == other.core.id()
    }
}

impl<M, D: Dispatcher> Eq for ComponentVm<M, D> {}

impl<M, D: Dispatcher> fmt::Debug for ComponentVm<M, D> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ComponentVm")
            .field("id", &self.core.id())
            .field("name", &self.core.name())
            .field("status", &self.core.status())
            .finish()
    }
}

/// A modeled leaf viewmodel whose model cannot be replaced after construction.
///
/// ```compile_fail
/// use vmx::{MessageHub, NullDispatcher, ReadonlyComponentVm};
///
/// let vm = ReadonlyComponentVm::new(
///     "readonly",
///     1,
///     MessageHub::new(),
///     NullDispatcher::new(),
/// );
/// vm.as_component().set_model(2);
/// ```
#[derive(Clone)]
pub struct ReadonlyComponentVm<M: Clone + Send + 'static, D: Dispatcher = NullDispatcher> {
    inner: ComponentVm<M, D>,
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ReadonlyComponentVm<M, D> {
    /// Creates a read-only modeled component with explicit services.
    pub fn new(name: impl Into<String>, model: M, hub: MessageHub, dispatcher: D) -> Self {
        Self::from_component(ComponentVm::with_model(name, model, hub, dispatcher))
    }

    /// The read-only view of `inner`, which it owns.
    fn from_component(inner: ComponentVm<M, D>) -> Self {
        crate::reactive::set_class(&inner.core, "ReadonlyComponentVm");
        Self { inner }
    }

    /// Returns this component with a model-derived presentation hint.
    ///
    /// Changes only the returned handle. A clone made before this call keeps its
    /// earlier hint, so call this before you clone or share the handle.
    pub fn with_model_hint<F>(mut self, hint: F) -> Self
    where
        F: Fn(&M) -> String + Send + Sync + 'static,
    {
        self.inner = self.inner.with_model_hint(hint);
        self
    }

    /// Returns the stable component identity.
    pub fn id(&self) -> usize {
        self.inner.id()
    }

    /// Returns the immutable component name.
    pub fn name(&self) -> String {
        self.inner.name()
    }

    /// Returns the read-only component role discriminator.
    pub fn view_model_type(&self) -> ViewModelType {
        ViewModelType::ReadOnlyComponent
    }

    /// Returns the immutable static presentation hint.
    pub fn hint(&self) -> String {
        self.inner.hint()
    }

    /// Computes the current model-derived presentation hint.
    pub fn modeled_hint(&self) -> String {
        self.inner.modeled_hint()
    }

    /// Returns a snapshot of the immutable model.
    pub fn model(&self) -> M {
        self.inner.model()
    }

    /// Publishes a model change without exposing model replacement.
    pub fn republish_model(&self) {
        self.inner.republish_model();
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
        self.inner.on_construct(hook);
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
        self.inner.on_destruct(hook);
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
        self.inner.on_dispose(hook);
    }

    /// Transitions the component to constructed state.
    pub fn construct(&self) -> VmxResult<()> {
        self.inner.construct()
    }

    /// Transitions the component to destructed state.
    pub fn destruct(&self) -> VmxResult<()> {
        self.inner.destruct()
    }

    /// Destructs and then constructs the component.
    pub fn reconstruct(&self) -> VmxResult<()> {
        self.inner.reconstruct()
    }

    /// Transitions the component to its terminal disposed state.
    pub fn dispose(&self) -> VmxResult<()> {
        self.inner.dispose()
    }

    /// Returns the current lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.inner.status()
    }

    /// Reports whether the component is constructed.
    pub fn is_constructed(&self) -> bool {
        self.inner.is_constructed()
    }

    /// Reports whether this component can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.inner.can_select()
    }

    /// Selects this component through its parent.
    pub fn select(&self) {
        self.inner.select();
    }

    /// Reports whether this component can deselect itself through its parent.
    pub fn can_deselect(&self) -> bool {
        self.inner.can_deselect()
    }

    /// Deselects this component through its parent.
    pub fn deselect(&self) {
        self.inner.deselect();
    }

    /// Reports whether the component is current in its parent.
    pub fn is_current(&self) -> bool {
        self.inner.is_current()
    }

    /// Compatibility alias for [`Self::is_current`].
    pub fn is_selected(&self) -> bool {
        self.is_current()
    }

    /// Marks the component as expanded.
    pub fn expand(&self) {
        self.inner.expand();
    }

    /// Marks the component as collapsed.
    pub fn collapse(&self) {
        self.inner.collapse();
    }

    /// Toggles between expanded and collapsed states.
    pub fn toggle_expansion(&self) {
        self.inner.toggle_expansion();
    }

    /// Reports whether the component is expanded.
    pub fn is_expanded(&self) -> bool {
        self.inner.is_expanded()
    }

    /// Returns the identity of the current parent, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.inner.parent_id()
    }

    /// Returns the stable select command.
    pub fn select_command(&self) -> RelayCommand {
        self.inner.select_command()
    }

    /// Returns the stable deselect command.
    pub fn deselect_command(&self) -> RelayCommand {
        self.inner.deselect_command()
    }

    /// Returns the inert baseline next-sibling command.
    pub fn select_next_command(&self) -> RelayCommand {
        self.inner.select_next_command()
    }

    /// Returns the inert baseline previous-sibling command.
    pub fn select_previous_command(&self) -> RelayCommand {
        self.inner.select_previous_command()
    }

    /// Returns the stable reconstruct command.
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.inner.reconstruct_command()
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ReadonlyComponentVm<M, D> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        self.inner.node_core()
    }
}

impl_component_family!({ M: Clone + PartialEq + Send + 'static, D: Dispatcher } ReadonlyComponentVm<M, D>);

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> TreeNode for ReadonlyComponentVm<M, D> {}

impl<M: Clone + Send + 'static, D: Dispatcher> PartialEq for ReadonlyComponentVm<M, D> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner
    }
}

impl<M: Clone + Send + 'static, D: Dispatcher> Eq for ReadonlyComponentVm<M, D> {}

impl<M: Clone + Send + 'static, D: Dispatcher> fmt::Debug for ReadonlyComponentVm<M, D> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReadonlyComponentVm")
            .field("id", &self.inner.core.id())
            .field("name", &self.inner.core.name())
            .field("status", &self.inner.core.status())
            .finish()
    }
}

pub(crate) type BuilderLifecycleHook = Arc<Mutex<dyn FnMut() -> VmxResult<()> + Send + 'static>>;

#[derive(Clone)]
/// A fluent builder for modeled [`ComponentVm`] instances.
pub struct ComponentVmBuilder<M: Clone + PartialEq + Send + 'static, D: Dispatcher = NullDispatcher>
{
    name: Option<String>,
    hint: Option<String>,
    model: Option<M>,
    hub: Option<MessageHub>,
    dispatcher: Option<D>,
    background: bool,
    on_construct: Option<BuilderLifecycleHook>,
    on_destruct: Option<BuilderLifecycleHook>,
    model_hint: Option<ModelHint<M>>,
    on_model_changed: Option<ModelChangedCallback<M>>,
    view_model_type: ViewModelType,
}

impl<M: Clone + PartialEq + Send + 'static> Default for ComponentVmBuilder<M, NullDispatcher> {
    fn default() -> Self {
        Self {
            name: None,
            hint: Some(String::new()),
            model: None,
            hub: None,
            dispatcher: None,
            background: false,
            on_construct: None,
            on_destruct: None,
            model_hint: None,
            on_model_changed: None,
            view_model_type: ViewModelType::Component,
        }
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ComponentVmBuilder<M, D> {
    /// Sets the required component name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the optional static presentation hint.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Sets the initial model. It is required unless `M` is `()`.
    pub fn model(mut self, model: M) -> Self {
        self.model = Some(model);
        self
    }

    /// Sets the immutable role discriminator returned by the built component.
    pub fn view_model_type(mut self, view_model_type: ViewModelType) -> Self {
        self.view_model_type = view_model_type;
        self
    }

    /// Supplies the required message hub and dispatcher.
    pub fn services<D2: Dispatcher>(
        self,
        hub: MessageHub,
        dispatcher: D2,
    ) -> ComponentVmBuilder<M, D2> {
        ComponentVmBuilder {
            name: self.name,
            hint: self.hint,
            model: self.model,
            hub: Some(hub),
            dispatcher: Some(dispatcher),
            background: self.background,
            on_construct: self.on_construct,
            on_destruct: self.on_destruct,
            model_hint: self.model_hint,
            on_model_changed: self.on_model_changed,
            view_model_type: self.view_model_type,
        }
    }

    /// Enables background construct/destruct work (disabled by default).
    pub fn background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }

    /// Sets the construction lifecycle callback.
    pub fn on_construct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_construct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the destruction lifecycle callback.
    pub fn on_destruct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_destruct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Supplies an optional model-derived presentation hint.
    pub fn model_hint<F>(mut self, hint: F) -> Self
    where
        F: Fn(&M) -> String + Send + Sync + 'static,
    {
        self.model_hint = Some(Arc::new(hint));
        self
    }

    /// Sets the optional callback that receives the new model after an
    /// accepted model change (spec/05 §3.2).
    ///
    /// The callback runs after the `model` notification and any
    /// `modeled_hint` notification. Equal assignments, assignments after
    /// disposal, and `republish_model()` do not run it.
    pub fn on_model_changed<F>(mut self, callback: F) -> Self
    where
        F: Fn(&M) + Send + Sync + 'static,
    {
        self.on_model_changed = Some(Arc::new(callback));
        self
    }

    /// Validates required fields and creates a component.
    pub fn build(self) -> VmxResult<ComponentVm<M, D>> {
        let name = self
            .name
            .ok_or_else(|| VmxError::BuilderValidation("name is required".to_string()))?;
        let model = self
            .model
            .or_else(unit_model::<M>)
            .ok_or_else(|| VmxError::BuilderValidation("model is required".to_string()))?;
        let hub = self
            .hub
            .ok_or_else(|| VmxError::BuilderValidation("hub is required".to_string()))?;
        let dispatcher = self
            .dispatcher
            .ok_or_else(|| VmxError::BuilderValidation("dispatcher is required".to_string()))?;
        let mut vm = ComponentVm::with_model(name, model, hub, dispatcher);
        vm.core.set_background(self.background);
        if let Some(hook) = self.on_construct {
            vm.core.set_hook(LifecycleOperation::Construct, hook);
        }
        if let Some(hook) = self.on_destruct {
            vm.core.set_hook(LifecycleOperation::Destruct, hook);
        }
        vm.view_model_type = self.view_model_type;
        vm.on_model_changed = self.on_model_changed;
        if let Some(hint) = self.hint {
            vm.core.set_hint(hint);
        }
        if let Some(model_hint) = self.model_hint {
            Ok(vm.with_model_hint(move |model| model_hint(model)))
        } else {
            Ok(vm)
        }
    }
}

impl<M: Clone + PartialEq + Send + 'static> ComponentVm<M, NullDispatcher> {
    /// Returns a modeled-component builder configured for null dispatch.
    pub fn builder() -> ComponentVmBuilder<M, NullDispatcher> {
        ComponentVmBuilder::default()
    }

    /// Creates a modeled component from an options value.
    pub fn create(options: ComponentVmOptions<M>) -> VmxResult<Self> {
        let mut builder = Self::builder();
        if let Some(name) = options.name {
            builder = builder.name(name);
        }
        if let Some(hint) = options.hint {
            builder = builder.hint(hint);
        }
        if let Some(model) = options.model {
            builder = builder.model(model);
        }
        if let Some(callback) = options.on_model_changed {
            builder.on_model_changed = Some(callback);
        }
        builder
            .view_model_type(options.view_model_type)
            .background(options.background)
            .services(options.hub, options.dispatcher)
            .build()
    }
}

#[derive(Clone)]
/// A fluent builder for modeled [`ReadonlyComponentVm`] instances.
pub struct ReadonlyComponentVmBuilder<
    M: Clone + PartialEq + Send + 'static,
    D: Dispatcher = NullDispatcher,
> {
    inner: ComponentVmBuilder<M, D>,
}

impl<M: Clone + PartialEq + Send + 'static> Default
    for ReadonlyComponentVmBuilder<M, NullDispatcher>
{
    fn default() -> Self {
        Self {
            inner: ComponentVmBuilder::default().view_model_type(ViewModelType::ReadOnlyComponent),
        }
    }
}

impl<M: Clone + PartialEq + Send + 'static, D: Dispatcher> ReadonlyComponentVmBuilder<M, D> {
    /// Sets the required component name.
    pub fn name(self, name: impl Into<String>) -> Self {
        Self {
            inner: self.inner.name(name),
        }
    }

    /// Sets the optional static presentation hint.
    pub fn hint(self, hint: impl Into<String>) -> Self {
        Self {
            inner: self.inner.hint(hint),
        }
    }

    /// Sets the immutable model. It is required unless `M` is `()`.
    pub fn model(self, model: M) -> Self {
        Self {
            inner: self.inner.model(model),
        }
    }

    /// Enables background construct/destruct work (disabled by default).
    pub fn background(self, background: bool) -> Self {
        Self {
            inner: self.inner.background(background),
        }
    }

    /// Sets the construction lifecycle callback.
    pub fn on_construct<F>(self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        Self {
            inner: self.inner.on_construct(hook),
        }
    }

    /// Sets the destruction lifecycle callback.
    pub fn on_destruct<F>(self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        Self {
            inner: self.inner.on_destruct(hook),
        }
    }

    /// Supplies an optional model-derived presentation hint.
    pub fn model_hint<F>(self, hint: F) -> Self
    where
        F: Fn(&M) -> String + Send + Sync + 'static,
    {
        Self {
            inner: self.inner.model_hint(hint),
        }
    }

    /// Supplies the required message hub and dispatcher.
    pub fn services<D2: Dispatcher>(
        self,
        hub: MessageHub,
        dispatcher: D2,
    ) -> ReadonlyComponentVmBuilder<M, D2> {
        ReadonlyComponentVmBuilder {
            inner: self.inner.services(hub, dispatcher),
        }
    }

    /// Validates required fields and creates a read-only component.
    pub fn build(self) -> VmxResult<ReadonlyComponentVm<M, D>> {
        Ok(ReadonlyComponentVm::from_component(self.inner.build()?))
    }
}

impl<M: Clone + PartialEq + Send + 'static> ReadonlyComponentVm<M, NullDispatcher> {
    /// Returns a read-only modeled-component builder configured for null dispatch.
    pub fn builder() -> ReadonlyComponentVmBuilder<M, NullDispatcher> {
        ReadonlyComponentVmBuilder::default()
    }
}

/// Options for creating a null-dispatcher modeled [`ComponentVm`].
pub struct ComponentVmOptions<M: Clone + PartialEq + Send + 'static> {
    /// Optional component name; validation fails when omitted.
    pub name: Option<String>,
    /// Optional static presentation hint.
    pub hint: Option<String>,
    /// Optional initial model; validation fails when omitted unless `M` is `()`.
    pub model: Option<M>,
    /// Immutable role discriminator returned by the created component.
    pub view_model_type: ViewModelType,
    /// Whether construct/destruct hooks run through the background dispatcher.
    pub background: bool,
    /// Message hub injected into the component.
    pub hub: MessageHub,
    /// Dispatcher used for foreground scheduling.
    pub dispatcher: NullDispatcher,
    /// Optional callback that receives the new model after an accepted model
    /// change; see [`ComponentVmBuilder::on_model_changed`].
    pub on_model_changed: Option<ModelChangedCallback<M>>,
}

impl<M: Clone + PartialEq + Send + 'static> ComponentVmOptions<M> {
    /// Returns options with the required name, model and hub. The other fields
    /// take the builder defaults: no hint, `ViewModelType::Component`, foreground
    /// hooks, `NullDispatcher` and no model callback. Change a field with struct
    /// update syntax: `ComponentVmOptions { hint: Some(h), ..ComponentVmOptions::new(n, m, hub) }`.
    pub fn new(name: impl Into<String>, model: M, hub: MessageHub) -> Self {
        Self {
            name: Some(name.into()),
            hint: None,
            model: Some(model),
            view_model_type: ViewModelType::Component,
            background: false,
            hub,
            dispatcher: NullDispatcher::new(),
            on_model_changed: None,
        }
    }
}

/// Returns `Some(())` as an `M` when `M` is `()`, so an unmodeled builder
/// needs no `model` call (spec/10 §3).
fn unit_model<M: 'static>() -> Option<M> {
    let unit: Box<dyn Any> = Box::new(());
    unit.downcast::<M>().ok().map(|model| *model)
}

#[cfg(all(test, feature = "test-seams"))]
mod lazy_command_tests {
    use super::*;
    use crate::MessageHub;

    #[test]
    fn a_component_builds_its_commands_on_first_read() {
        let hub = MessageHub::new();
        let vm = ComponentVm::with_model("note", (), hub.clone(), NullDispatcher::new());
        let slot = vm
            .commands
            .as_ref()
            .expect("a component has a command slot");
        assert_eq!(hub.subscriber_count_for_testing(), 0);
        assert!(!slot.is_built());

        let _ = vm.select_command();

        assert!(slot.is_built());
        assert_eq!(hub.subscriber_count_for_testing(), 0);
    }
}
