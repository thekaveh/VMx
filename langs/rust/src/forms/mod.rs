//! Form view-model.
//!
//! Spec: `spec/20-form-vm.md`.

use super::{
    catch_unwind, clone_locked, lock, resume_unwind, thread, Arc, AssertUnwindSafe, AtomicBool,
    AtomicU64, BTreeMap, ComponentVm, FormRevertedMessage, Message, MessageHub, Mutex,
    NullDispatcher, NullMessageHub, OnceLock, Ordering, RelayCommand, RelayCommandBuilder,
    ThreadId, ValueStream, VmxError, VmxResult, Weak,
};
use crate::commands::{can_execute_changed_message, CommandErrorStream};
use crate::reactive::{
    flush, library_operation, mutation_or, refuse_in_frame, vmx_error, Natives, OperationKind,
    ReadSource,
};
use crate::{MessageStream, ReadOnlyValueStream};

/// The native nodes of [`FormVm`] (R15.1): `errors`, `error_map` and
/// `field_error` read `errors`. `model` is the native node of the form's
/// component. `is_approving` and `snapshot`, which the approval's
/// eligibility changes and approved notification announce, are native nodes
/// outside the R15.1 table (#2168).
const IS_DIRTY: &str = "is_dirty";
const ERRORS: &str = "errors";
const IS_VALID: &str = "is_valid";
const IS_APPROVING: &str = "is_approving";
const SNAPSHOT: &str = "snapshot";
const NATIVES: &[&str] = &[IS_DIRTY, ERRORS, IS_VALID, IS_APPROVING, SNAPSHOT];

type FormPersister<M> = Arc<dyn Fn(&M) -> VmxResult<()> + Send + Sync>;
type FormSnapshotter<M> = Arc<dyn Fn(&M) -> M + Send + Sync>;
type FormResetOnApproved<M> = Arc<dyn Fn(&M) -> VmxResult<M> + Send + Sync>;
type FieldValidator<M> = Arc<dyn Fn(&M) -> Option<String> + Send + Sync>;
type ModelValidator<M> = Arc<dyn Fn(&M) -> BTreeMap<String, Option<String>> + Send + Sync>;
type ApprovedCallback<M> = Arc<dyn Fn(M) + Send + Sync>;
type ApprovedCompletion = Arc<dyn Fn() + Send + Sync>;

/// One approval registration: its callback and, for
/// [`FormVm::subscribe_approved_with_completion`], its completion callback.
struct ApprovedEntry<M> {
    id: u64,
    callback: ApprovedCallback<M>,
    completion: Option<ApprovedCompletion>,
}

/// Approval callbacks keyed by registration, so one can detach without
/// disturbing the others. Disposal sets `closed` under the same lock, so a
/// registration racing disposal is rejected instead of retained.
struct ApprovedRegistry<M> {
    next_id: u64,
    entries: Vec<ApprovedEntry<M>>,
    closed: bool,
}

impl<M> ApprovedRegistry<M> {
    fn new() -> Self {
        Self {
            next_id: 0,
            entries: Vec::new(),
            closed: false,
        }
    }

    /// Registers a callback, or returns the rejected entry on a closed
    /// registry.
    fn register(
        &mut self,
        callback: ApprovedCallback<M>,
        completion: Option<ApprovedCompletion>,
    ) -> Result<u64, ApprovedEntry<M>> {
        let id = self.next_id;
        let entry = ApprovedEntry {
            id,
            callback,
            completion,
        };
        if self.closed {
            return Err(entry);
        }
        self.next_id += 1;
        self.entries.push(entry);
        Ok(id)
    }

    fn is_registered(&self, id: u64) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    fn remove(&mut self, id: u64) -> Option<ApprovedEntry<M>> {
        let index = self.entries.iter().position(|entry| entry.id == id)?;
        Some(self.entries.remove(index))
    }

    fn callback(&self, id: u64) -> Option<ApprovedCallback<M>> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| Arc::clone(&entry.callback))
    }
}

/// Releases the approval callbacks of `entries`, then runs their completion
/// callbacks in registration order, with no lock held. A panicking
/// completion is contained, as a hub completion is, so the rest still run.
fn complete_approved<M>(entries: Vec<ApprovedEntry<M>>) {
    let completions: Vec<ApprovedCompletion> = entries
        .into_iter()
        .filter_map(|entry| entry.completion)
        .collect();
    for completion in completions {
        let _ = catch_unwind(AssertUnwindSafe(|| completion()));
    }
}

/// A detachable registration made by [`FormVm::subscribe_approved`].
///
/// [`dispose`](Self::dispose) or dropping the handle removes only this
/// registration and releases the callback and its captures, unless an
/// approval is invoking it at that moment. Repeated disposal is inert. A
/// registration made after the form is disposed is inactive from the start.
pub struct ApprovalSubscription {
    active: AtomicBool,
    registered: Box<dyn Fn() -> bool + Send + Sync>,
    detach: Box<dyn Fn() + Send + Sync>,
}

impl ApprovalSubscription {
    fn new<M: Send + 'static>(id: u64, registry: Weak<Mutex<ApprovedRegistry<M>>>) -> Self {
        let observed = registry.clone();
        Self {
            active: AtomicBool::new(true),
            registered: Box::new(move || {
                observed
                    .upgrade()
                    .is_some_and(|registry| lock(&registry).is_registered(id))
            }),
            detach: Box::new(move || {
                if let Some(registry) = registry.upgrade() {
                    // Drop the callback after releasing the lock: its
                    // captures may run code that touches the form.
                    let removed = lock(&registry).remove(id);
                    drop(removed);
                }
            }),
        }
    }

    fn inactive() -> Self {
        Self {
            active: AtomicBool::new(false),
            registered: Box::new(|| false),
            detach: Box::new(|| {}),
        }
    }

    /// Reports whether this registration still receives approvals.
    ///
    /// Becomes `false` after [`dispose`](Self::dispose) or when the form is
    /// disposed.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst) && (self.registered)()
    }

    /// Detaches the callback; repeated calls are inert.
    pub fn dispose(&self) {
        if self.active.swap(false, Ordering::SeqCst) {
            (self.detach)();
        }
    }
}

impl Drop for ApprovalSubscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

fn error_updates(errors: BTreeMap<String, String>) -> BTreeMap<String, Option<String>> {
    errors
        .into_iter()
        .map(|(field, error)| (field, Some(error)))
        .collect()
}

mod engine;
use engine::*;

#[derive(Clone)]
/// Editable model state with validation, persistence, approval, and revert commands.
///
/// A validator registration made after [`dispose`](Self::dispose)
/// ([`with_validator`](Self::with_validator),
/// [`with_field_validator`](Self::with_field_validator),
/// [`with_model_validator`](Self::with_model_validator),
/// [`with_clearing_model_validator`](Self::with_clearing_model_validator))
/// has no effect.
///
/// # Re-entrant `Clone`
///
/// The form runs `M::clone` while it holds the lock of the value that it
/// clones, the live model or the snapshot. These locks are not re-entrant. A
/// model `Clone` must therefore not call a method of its own form that reads
/// the model or the snapshot on the same thread, for example
/// [`model`](Self::model), [`snapshot`](Self::snapshot),
/// [`is_dirty`](Self::is_dirty) and [`set_model`](Self::set_model).
/// [`approve`](Self::approve), [`revert`](Self::revert) and the
/// [`approve_command`](Self::approve_command) and
/// [`deny_command`](Self::deny_command) commands also read the model or the
/// snapshot. [`can_approve`](Self::can_approve) calls `is_dirty` in strict
/// mode, so the same limit applies to it there. Such a call never returns.
///
/// A model `Clone` can read the validation errors through
/// [`is_valid`](Self::is_valid), [`errors`](Self::errors),
/// [`error_map`](Self::error_map) and [`field_error`](Self::field_error).
/// These reads take only the error lock, never the model or snapshot lock.
pub struct FormVm<M: Clone + PartialEq + Send + 'static> {
    pub(crate) component: ComponentVm<M>,
    snapshot: Arc<Mutex<M>>,
    persister: FormPersister<M>,
    snapshotter: FormSnapshotter<M>,
    reset_on_approved: Option<FormResetOnApproved<M>>,
    strict: Arc<Mutex<bool>>,
    errors: Arc<Mutex<ErrorState>>,
    field_validators: Arc<Mutex<BTreeMap<String, FieldValidator<M>>>>,
    model_validators: Arc<Mutex<Vec<ModelValidator<M>>>>,
    errors_changed: MessageHub,
    approve_errors: MessageHub,
    /// The hot stream of the committed error maps, one value per change.
    error_map_changes: ValueStream<BTreeMap<String, String>>,
    /// The hot stream of approval persister failures, as the original error.
    approve_error_stream: CommandErrorStream,
    approve_can_execute_changed: MessageHub,
    approve_command: Arc<OnceLock<RelayCommand>>,
    deny_command: Arc<OnceLock<RelayCommand>>,
    approved_callbacks: Arc<Mutex<ApprovedRegistry<M>>>,
    /// Publication scopes, pre-publication windows and their queues
    /// (spec/20 §5.3 and §5.5).
    publication: Arc<PublicationControl<M>>,
    approval_in_flight: Arc<AtomicBool>,
    /// Serializes commits, approval admission, and disposal across threads
    /// (spec/20 §5.4, ADR-0144). No callback runs while it is held
    /// (ADR-0215).
    update_lock: Arc<UpdateLock>,
    /// The notifications that nested calls queue for the outermost update
    /// (spec/20 §5.4, ADR-0180).
    nested: Arc<Mutex<NestedUpdates<M>>>,
    /// Counts the commits of model, snapshot, and error state, each made
    /// under the update lock. A preparation that saw another thread advance
    /// it runs again (spec/20 §5.4, ADR-0215).
    commit_generation: Arc<AtomicU64>,
    /// Counts the revalidations that validator registrations start. An
    /// approval that saw it move while it validated its reset model
    /// validates again (#1046).
    revalidations: Arc<AtomicU64>,
    /// Counts the reset commits (spec/20 §5.6). An approval records the count
    /// at admission, and a reset that commits after it supersedes that
    /// approval's post-persist commit.
    reset_count: Arc<AtomicU64>,
    /// Odd while an approval commit replaces the snapshot, and for a reset
    /// also the model, under separate mutexes. `is_dirty` reads a pair that no
    /// such commit overlapped (#1073). No user code runs while it is odd.
    pair_version: Arc<AtomicU64>,
    disposed: Arc<Mutex<bool>>,
    hub: MessageHub,
    natives: Natives,
}

/// How the post-persist commit of an admitted approval ended (spec/20 §5.3,
/// §5.6). Only [`Applied`](Self::Applied) installs the commit, so only it
/// counts as saved for [`try_approve`](FormVm::try_approve).
enum CommitOutcome {
    /// The commit was applied. Carries the committed error map when the
    /// effective errors changed.
    Applied(Option<BTreeMap<String, String>>),
    /// A reset superseded the commit, so nothing was installed. The approval
    /// still settles, and its subscribers receive the saved model.
    Superseded,
    /// Disposal suppressed the commit and settlement.
    Suppressed,
}

impl<M: Clone + PartialEq + Send + 'static> FormVm<M> {
    /// Returns the canonical component family discriminator.
    pub fn view_model_type(&self) -> crate::ViewModelType {
        self.component.view_model_type()
    }

    /// Creates a non-strict form with a no-op persister and a private hub.
    pub fn new(name: impl Into<String>, model: M) -> Self {
        Self::with_options(name, model, |_| Ok(()), false, MessageHub::new())
    }

    /// Creates a form with explicit persistence, strictness, and message hub.
    pub fn with_options<F>(
        name: impl Into<String>,
        model: M,
        persister: F,
        strict: bool,
        hub: MessageHub,
    ) -> Self
    where
        F: Fn(&M) -> VmxResult<()> + Send + Sync + 'static,
    {
        let component =
            ComponentVm::with_model(name, model.clone(), hub.clone(), NullDispatcher::new());
        let form = Self {
            component,
            snapshot: Arc::new(Mutex::new(model)),
            persister: Arc::new(persister),
            snapshotter: Arc::new(|model| model.clone()),
            reset_on_approved: None,
            strict: Arc::new(Mutex::new(strict)),
            errors: Arc::new(Mutex::new(ErrorState::new())),
            field_validators: Arc::new(Mutex::new(BTreeMap::new())),
            model_validators: Arc::new(Mutex::new(Vec::new())),
            errors_changed: MessageHub::new(),
            approve_errors: MessageHub::new(),
            error_map_changes: ValueStream::hot(BTreeMap::new()),
            approve_error_stream: CommandErrorStream::new(),
            approve_can_execute_changed: MessageHub::new(),
            approve_command: Arc::new(OnceLock::new()),
            deny_command: Arc::new(OnceLock::new()),
            approved_callbacks: Arc::new(Mutex::new(ApprovedRegistry::new())),
            publication: Arc::new(PublicationControl::new()),
            approval_in_flight: Arc::new(AtomicBool::new(false)),
            update_lock: Arc::new(UpdateLock::new()),
            nested: Arc::new(Mutex::new(NestedUpdates::new())),
            commit_generation: Arc::new(AtomicU64::new(0)),
            revalidations: Arc::new(AtomicU64::new(0)),
            reset_count: Arc::new(AtomicU64::new(0)),
            pair_version: Arc::new(AtomicU64::new(0)),
            disposed: Arc::new(Mutex::new(false)),
            hub,
            natives: Natives::default(),
        };
        form.with_initial_validation()
    }

    /// Creates an empty immutable builder for a form.
    pub fn builder() -> FormVmBuilder<M> {
        FormVmBuilder::new()
    }

    /// Adds a whole-model validator that returns an ordered error list.
    ///
    /// Each registration keys its errors `$model.<registration>.<index>`, so a
    /// second validator adds to the errors of the first instead of replacing
    /// them. A registration after dispose is inactive (see the type docs).
    pub fn with_validator<F>(self, validator: F) -> Self
    where
        F: Fn(&M) -> Vec<String> + Send + Sync + 'static,
    {
        // R5.7, R16.7: a registration changes the errors, so inside an
        // evaluation frame it is refused and registers nothing.
        if *lock(&self.disposed) || refuse_in_frame("FormVm::with_validator").is_err() {
            return self;
        }
        let mut validators = lock(&self.model_validators);
        let registration = validators.len();
        validators.push(Arc::new(move |model| {
            validator(model)
                .into_iter()
                .enumerate()
                .map(|(index, error)| (format!("$model.{registration:04}.{index:04}"), Some(error)))
                .collect()
        }));
        drop(validators);
        self.revalidate();
        self
    }

    /// Adds or replaces validation for one named field and revalidates immediately.
    ///
    /// The validator is registered at once. Its revalidation is an update: it
    /// waits while another thread holds a publication scope, and it sends
    /// `errors_changed` in its own scope (spec/20 §5.5, ADR-0176). When that
    /// wait would close a wait-for cycle, the revalidation joins the
    /// publishing thread's queue, and the call returns before the errors
    /// change. A registration from a preparation callback or an
    /// `errors_changed` subscriber of an update is nested (spec/20 §5.4,
    /// ADR-0216): its revalidation commits at once, and the call returns
    /// before its notifications, which the outermost update sends. The other
    /// registration methods behave the same way.
    pub fn with_field_validator<F>(&self, field: impl Into<String>, validator: F)
    where
        F: Fn(&M) -> Option<String> + Send + Sync + 'static,
    {
        // A registration after dispose is inactive (see the type docs), and
        // one inside an evaluation frame is refused (R5.7, R16.7).
        if *lock(&self.disposed) || refuse_in_frame("FormVm::with_field_validator").is_err() {
            return;
        }
        let replaced = lock(&self.field_validators).insert(field.into(), Arc::new(validator));
        // A replaced validator is dropped after the lock is released.
        drop(replaced);
        self.revalidate();
    }

    /// Adds a validator that returns a field-keyed error map.
    ///
    /// This string-map form can only add or replace errors. It is the
    /// compatibility path for [`FormVm::with_clearing_model_validator`]: every
    /// returned entry becomes `Some(error)`.
    pub fn with_model_validator<F>(&self, validator: F)
    where
        F: Fn(&M) -> BTreeMap<String, String> + Send + Sync + 'static,
    {
        self.with_clearing_model_validator(move |model| error_updates(validator(model)));
    }

    /// Adds a model validator that can add, replace, or clear field errors.
    ///
    /// Model validators run after every field validator, in registration order.
    /// `Some(error)` sets the field's error (an empty string is still an error),
    /// `None` removes an error set by a field validator or an earlier model
    /// validator, and an omitted field keeps its current entry.
    pub fn with_clearing_model_validator<F>(&self, validator: F)
    where
        F: Fn(&M) -> BTreeMap<String, Option<String>> + Send + Sync + 'static,
    {
        // A registration after dispose is inactive (see the type docs), and
        // one inside an evaluation frame is refused (R5.7, R16.7).
        if *lock(&self.disposed)
            || refuse_in_frame("FormVm::with_clearing_model_validator").is_err()
        {
            return;
        }
        lock(&self.model_validators).push(Arc::new(validator));
        self.revalidate();
    }

    /// Returns a clone of the current editable model.
    ///
    /// `M::clone` runs while this call holds the model lock, and that lock
    /// is not re-entrant. A model `Clone` that calls this method, or another
    /// method that reads the model, on its own thread never returns. See
    /// [Re-entrant `Clone`](Self#re-entrant-clone).
    pub fn model(&self) -> M {
        self.component.model()
    }

    /// Replaces the editable model and publishes resulting validation changes.
    ///
    /// A model equal to the live one, or any call after
    /// [`dispose`](Self::dispose), does nothing. Otherwise the update prepares
    /// before it commits (spec/20 §5.2 and §5.4, ADR-0144). Preparation
    /// compares the model with the live model and, in strict mode, with the
    /// snapshot, and runs the validators. It changes nothing, so a callback
    /// that reads the form sees the previous state. The commit then installs
    /// the model and its errors together, and the call publishes
    /// `errors_changed`, the approve command's eligibility change, and the
    /// `"model"` hub message, in that order.
    ///
    /// A reader on another thread never pairs one model with another model's
    /// errors. After it reads the new model, [`is_valid`](Self::is_valid),
    /// [`errors`](Self::errors), [`error_map`](Self::error_map), and
    /// [`field_error`](Self::field_error) report that model's errors, or a
    /// later model's.
    /// Before the new model is installed, they report the previous model's
    /// errors. An approval that resets the model gives the same guarantee.
    ///
    /// No lock is held while `PartialEq` or a validator runs (spec/20 §5.4,
    /// ADR-0215). Another thread's reads, updates, approval calls, and
    /// disposal do not wait for this preparation. Commits stay serialized.
    /// When the preparation completes, the call checks three cases in order:
    ///
    /// 1. The form was disposed: the call commits and publishes nothing.
    /// 2. A callback on this thread committed or queued another update: the
    ///    call commits and publishes nothing, and the newer state stands.
    /// 3. Another thread committed meanwhile: the call runs again as a new
    ///    call, so its validators can run more than once.
    ///
    /// A panic in a validator or in `PartialEq` unwinds with the form
    /// unchanged, nothing published, and no lock poisoned or held, so the form
    /// stays usable.
    ///
    /// A call made while an approval commits its post-persist state or
    /// publishes the notifications that precede its approval subscribers
    /// (from `reset_on_approved`, the snapshotter, a validator, or an
    /// `errors_changed` or eligibility-change observer) is queued (spec/20
    /// §5.3, ADR-0174). It prepares at once, so a panic still reaches this
    /// caller and queues nothing, but a model equal to the live one is still
    /// queued. It changes and publishes nothing until it replays, as a new
    /// call, after the approval subscribers have run.
    ///
    /// While another thread delivers this form's notifications in a
    /// publication scope, the call waits until no other thread holds one
    /// (spec/20 §5.5, ADR-0176). An update holds a scope over its
    /// `errors_changed` send, and a settlement from its first step until its
    /// approval subscribers have run. The wait is recorded in the process-wide
    /// wait-for graph. When it would close a wait-for cycle, the call prepares
    /// at once, joins the publishing thread's queue, and returns before it
    /// takes effect; that thread replays it when its publication ends. A
    /// call made in this thread's own pre-publication window does not wait:
    /// it joins this thread's queue at once.
    ///
    /// A call from a preparation callback of a `set_model`,
    /// [`revert`](Self::revert) or validator registration, or from an
    /// `errors_changed` subscriber of one, is nested (spec/20 §5.4,
    /// ADR-0180). It commits at once, but it returns before its
    /// notifications. The outermost update on the thread
    /// sends them before it returns, with no form lock held: every
    /// `errors_changed` first, in commit order, then the other notifications.
    /// Once the form is disposed, they are dropped. A nested call never waits
    /// for another thread's publication scope: while one is open, it joins
    /// that thread's queue at once.
    ///
    /// ```
    /// use std::panic::{catch_unwind, AssertUnwindSafe};
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::builder()
    ///     .initial(1)
    ///     .persister(|_| Ok(()))
    ///     .validator("value", |model: &i32| {
    ///         assert_ne!(*model, 13, "a validator bug");
    ///         (*model < 0).then(|| "negative".to_string())
    ///     })
    ///     .build()
    ///     .unwrap();
    ///
    /// assert!(catch_unwind(AssertUnwindSafe(|| form.set_model(13))).is_err());
    /// assert_eq!(form.model(), 1);
    ///
    /// form.set_model(-1);
    /// assert_eq!(form.field_error("value").as_deref(), Some("negative"));
    /// ```
    pub fn set_model(&self, model: M) {
        // R5.7, R16.7: a model assignment inside an evaluation frame is
        // refused and changes nothing.
        mutation_or("FormVm::set_model", (), || {
            if *lock(&self.disposed) {
                return;
            }
            let Some(refused_by) = self.begin_update(true) else {
                return;
            };
            self.run_update(|| self.assign(model, refused_by));
        });
    }

    /// Prepares a `set_model` with no lock held, then places or commits it
    /// under the update lock, and returns its notifications.
    fn assign(&self, model: M, refused_by: Option<ThreadId>) -> Step<M> {
        let base = self.preparation_base();
        let queueing = refused_by.is_some() || self.pre_publishing_here();
        let live = self.model();
        // A queued call compares too, but never skips the enqueue: earlier
        // queued updates can change the live model before it replays.
        let unchanged = live == model;
        if unchanged && !queueing {
            return Step::default();
        }
        let PreparedUpdate {
            model,
            errors,
            approve_gate_changed,
            ..
        } = self.prepare_update(Some(live), None, model);
        let guard = self.update_lock.acquire();
        let model = match self.place_prepared(base, QueuedUpdate::Assign(model), refused_by, true) {
            Placement::Commit(QueuedUpdate::Assign(model)) => model,
            Placement::Retry(update) => {
                return Step {
                    retry: Some(update),
                    ..Step::default()
                }
            }
            _ => return Step::default(),
        };
        // A queue that closed during the preparation leaves an equal
        // candidate with nothing to do.
        if unchanged {
            drop(guard);
            return Step::default();
        }
        let changed_errors = self.commit_update(model, None, errors);
        let step = self.committed(
            changed_errors,
            vec![Notice::Eligibility(approve_gate_changed), Notice::Model],
        );
        drop(guard);
        step
    }

    /// Replaces the model and the snapshot with `initial`, revalidates, and
    /// publishes the resulting changes. Nothing is persisted.
    ///
    /// A reset is a model update like [`set_model`](Self::set_model): it
    /// prepares before it commits, and it runs the same admission, queueing and
    /// notification rules. It always commits, also when `initial` equals the
    /// current model, because it sets the dirty baseline. After it, `model()`
    /// and `snapshot()` both return `initial`, and
    /// [`is_dirty`](Self::is_dirty) is `false`. The form publishes
    /// `errors_changed` when the effective errors change, then the approve
    /// command's eligibility change once when `is_valid` or, in strict mode,
    /// `is_dirty` changed, then the `"model"` hub message. It publishes no
    /// `FormReverted` message.
    ///
    /// A reset that commits while an approval is in flight supersedes that
    /// approval's post-persist commit: the approval does not run
    /// `reset_on_approved` and does not advance the snapshot. It still settles
    /// and publishes its approved model. A reset queued during an approval's
    /// publication replays after the approval subscribers have run, so it
    /// does not supersede that approval.
    ///
    /// A panic in a validator unwinds with the form unchanged and nothing
    /// published. A call after [`dispose`](Self::dispose) does nothing.
    ///
    /// ```
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::builder()
    ///     .initial(1)
    ///     .persister(|_| Ok(()))
    ///     .validator("value", |model: &i32| (*model < 0).then(|| "negative".to_string()))
    ///     .build()
    ///     .unwrap();
    /// form.set_model(2);
    ///
    /// form.reset(-3);
    /// assert_eq!(form.model(), -3);
    /// assert_eq!(form.snapshot(), -3);
    /// assert!(!form.is_dirty());
    /// assert_eq!(form.field_error("value").as_deref(), Some("negative"));
    /// ```
    pub fn reset(&self, initial: M) {
        mutation_or("FormVm::reset", (), || {
            if *lock(&self.disposed) {
                return;
            }
            let Some(refused_by) = self.begin_update(true) else {
                return;
            };
            self.run_update(|| self.reset_to(initial, refused_by));
        });
    }

    /// Prepares a `reset` with no lock held, then places or commits it under
    /// the update lock, and returns its notifications.
    fn reset_to(&self, initial: M, refused_by: Option<ThreadId>) -> Step<M> {
        let base = self.preparation_base();
        let prepared = self.prepare_reset(&initial);
        let guard = self.update_lock.acquire();
        let initial =
            match self.place_prepared(base, QueuedUpdate::Reset(initial), refused_by, true) {
                Placement::Commit(QueuedUpdate::Reset(initial)) => initial,
                Placement::Retry(retry) => {
                    return Step {
                        retry: Some(retry),
                        discarded: Some(prepared),
                        ..Step::default()
                    }
                }
                _ => {
                    return Step {
                        discarded: Some(prepared),
                        ..Step::default()
                    }
                }
            };
        let PreparedUpdate {
            model,
            snapshot,
            errors,
            approve_gate_changed,
        } = prepared;
        let changed_errors = self.commit_update(model, snapshot, errors);
        let step = self.committed(
            changed_errors,
            vec![Notice::Eligibility(approve_gate_changed), Notice::Model],
        );
        // The placed `initial` is dropped after the update lock is released.
        drop(guard);
        drop(initial);
        step
    }

    /// Computes the state that a reset to `initial` installs, without changing
    /// the form (spec/20 §5.6): the live model and the new snapshot, which are
    /// two snapshotter copies of `initial`, the validation result of the live
    /// model, and in strict mode the previous and the next dirty state. No
    /// lock is held while the callbacks run.
    fn prepare_reset(&self, initial: &M) -> PreparedUpdate<M> {
        let model = (self.snapshotter)(initial);
        let snapshot = (self.snapshotter)(initial);
        let strict = *lock(&self.strict);
        let was_valid = self.is_valid();
        let was_dirty = strict.then(|| self.model() != self.snapshot());
        let errors = self.validation_errors_for(&model);
        let is_dirty = strict.then(|| model != snapshot);
        let approve_gate_changed = was_valid != errors.is_empty() || was_dirty != is_dirty;
        PreparedUpdate {
            model,
            snapshot: Some(snapshot),
            errors,
            approve_gate_changed,
        }
    }

    /// The notifications of a committed update: `errors_changed` in a scope
    /// opened now, when the errors changed (carrying the committed map), then
    /// `after`. The caller holds the update lock.
    fn committed(
        &self,
        changed_errors: Option<BTreeMap<String, String>>,
        after: Vec<Notice>,
    ) -> Step<M> {
        Step {
            notices: Notices {
                errors: self.open_update_scope(changed_errors).into_iter().collect(),
                after,
                starts: Vec::new(),
            },
            ..Step::default()
        }
    }

    /// Runs one `set_model`, `revert` or revalidation frame (spec/20 §5.4,
    /// ADR-0180, ADR-0215). `update` prepares with no lock held, and takes
    /// the update lock only to place or commit.
    ///
    /// A frame nested in another frame's preparation, or in an outermost
    /// update's `errors_changed` delivery, queues its notifications for the
    /// outermost update and returns. The outermost frame then sends the whole
    /// queue. A panic in `update` still lets the notifications of the nested
    /// calls it made go out, and then resumes.
    ///
    /// The frame counts as a delivery from its start, so a `dispose()` on
    /// another thread during the preparation defers its teardown until the
    /// frame returns (spec/20 §5.4 and §10).
    ///
    /// The frame is one library mutation, whose native commits settle once
    /// when it returns (R15.2).
    fn run_update(&self, update: impl FnOnce() -> Step<M>) {
        library_operation(OperationKind::Mutation, || self.run_update_now(update));
    }

    fn run_update_now(&self, update: impl FnOnce() -> Step<M>) {
        lock(&self.nested).enter(thread::current().id());
        let mut delivery = Delivery::begin_preparation(&self.publication, &self.disposed);
        let prepared = if delivery.is_some() {
            catch_unwind(AssertUnwindSafe(update))
        } else {
            Ok(Step::default())
        };
        let (step, failure) = match prepared {
            Ok(step) => (step, None),
            Err(payload) => (Step::default(), Some(payload)),
        };
        let Step {
            notices,
            retry,
            discarded,
        } = step;
        let notices = self.take_notices(notices);
        if let Some(delivery) = delivery.as_mut() {
            delivery.prepared();
        }
        drop(discarded);
        let notified = self.deliver(notices, delivery);
        if let Some(payload) = failure {
            drop(notified);
            resume_unwind(payload);
        }
        match retry {
            Some(QueuedUpdate::Assign(model)) => self.set_model(model),
            Some(QueuedUpdate::Revert) => self.revert(),
            Some(QueuedUpdate::Revalidate) => self.revalidate(),
            Some(QueuedUpdate::Reset(model)) => self.reset(model),
            None => {}
        }
        if let Some(payload) = notified {
            resume_unwind(payload);
        }
    }

    /// Ends a frame's preparation and returns what it must send: nothing for
    /// a nested frame, which queues `own` for the outermost update, and the
    /// whole queue for the outermost frame.
    fn take_notices(&self, own: Notices<M>) -> Notices<M> {
        let current = thread::current().id();
        let mut state = lock(&self.nested);
        let Some(index) = state
            .frames
            .iter()
            .position(|entry| entry.thread == current)
        else {
            return own;
        };
        let frames = &mut state.frames[index];
        frames.depth -= 1;
        if frames.depth > 0 {
            frames.pending.append(own.nested());
            return Notices::default();
        }
        let mut notices = state.frames.swap_remove(index).pending;
        if let Some(scoped) = state.error_delivery(current) {
            scoped.append(notices);
            scoped.append(own.nested());
            return Notices::default();
        }
        notices.append(own);
        notices
    }

    /// Queues the admission notification and the persister start of an
    /// approval admitted from a nested call, and returns `None`. Returns the
    /// approval when the call is not nested. The caller holds the update
    /// lock.
    fn queue_nested_approval(
        &self,
        flight: ApprovalFlight,
        model: M,
    ) -> Option<(ApprovalFlight, M)> {
        let mut state = lock(&self.nested);
        let Some(queue) = state.nested_queue(thread::current().id()) else {
            return Some((flight, model));
        };
        queue.after.push(Notice::Admission);
        queue.starts.push((flight, model));
        None
    }

    /// Reports whether a call on this thread is nested (spec/20 §5.4): it
    /// comes from a preparation callback of a frame on this thread, or from
    /// this thread's `errors_changed` delivery.
    fn nested_here(&self) -> bool {
        lock(&self.nested)
            .nested_queue(thread::current().id())
            .is_some()
    }

    /// Sends the notifications an outermost update took, with no form lock
    /// held (spec/20 §5.4 and §5.5, ADR-0180), and ends `delivery`.
    ///
    /// Each `errors_changed` goes out in commit order, inside the update
    /// scope its commit opened. An update made from one of those
    /// subscribers queues its notifications here, and its error map follows
    /// in a scope that is still open. The scopes then close, and the other
    /// notifications follow in queue order. Nested approvals then start their
    /// persisters, unless the form is disposed, and route a failure to
    /// `approve_errors`. The thread's queue replays last. Returns the first
    /// panic of the notifications, an approval, a replay, or the teardown.
    ///
    /// A panic in a send stops the later sends (spec/20 §5.4 rule 7,
    /// ADR-0216). Each nested approval is then released: its in-flight mark
    /// clears, its persister is never called, and the eligibility change is
    /// raised once more when its admission change was sent.
    ///
    /// The notifications are one library publication: the drain is held
    /// until they are sent (R15.2).
    fn deliver(&self, notices: Notices<M>, delivery: Option<Delivery<M>>) -> Option<PanicPayload> {
        library_operation(OperationKind::Publication, || {
            self.deliver_now(notices, delivery)
        })
    }

    fn deliver_now(
        &self,
        notices: Notices<M>,
        delivery: Option<Delivery<M>>,
    ) -> Option<PanicPayload> {
        let current = thread::current().id();
        let Notices {
            errors: mut publications,
            mut after,
            mut starts,
        } = notices;
        // Read after the unwind guard, which a panic can leave with it set.
        let delivering_errors = std::cell::Cell::new(false);
        // Admissions and starts join the queue in the same order, so the
        // first `announced` starts had their admission change sent or tried.
        let announced = std::cell::Cell::new(0_usize);
        let notified = catch_unwind(AssertUnwindSafe(|| {
            if !publications.is_empty() {
                lock(&self.nested)
                    .error_deliveries
                    .push((current, Notices::default()));
                delivering_errors.set(true);
                let mut sent = 0;
                while sent < publications.len() {
                    let errors = publications[sent].errors.clone().unwrap_or_default();
                    self.publish_validation_changed(errors);
                    sent += 1;
                    if sent == publications.len() {
                        let scoped = lock(&self.nested)
                            .error_delivery(current)
                            .map(std::mem::take)
                            .unwrap_or_default();
                        publications.extend(scoped.errors);
                        after.extend(scoped.after);
                        starts.extend(scoped.starts);
                    }
                }
                delivering_errors.set(false);
                self.end_error_delivery(current, &mut publications, &mut starts);
                for publication in &mut publications {
                    publication.close_scope();
                }
            }
            for notice in after.drain(..) {
                match notice {
                    Notice::Eligibility(changed) => self.publish_eligibility_change(changed),
                    Notice::Model => self.publish_model_changed(),
                    Notice::Reverted { nested } => {
                        if !(nested && *lock(&self.disposed)) {
                            // R9.8: the component's queued announcements go
                            // first.
                            flush(&self.component.core);
                            self.hub.send(Message::FormReverted(FormRevertedMessage {
                                sender_id: self.component.id(),
                                sender_name: self.component.name().into(),
                            }));
                        }
                    }
                    Notice::Admission => {
                        // A failed admission send counts as sent, so the
                        // release raises the change again, as in every
                        // flavor. The approve command's forwarding
                        // subscription isolates subscriber panics, so this
                        // send fails only on an internal panic.
                        announced.set(announced.get() + 1);
                        self.raise_approve_can_execute_changed();
                    }
                }
            }
        }));
        // An unexpected unwind can leave the error delivery open.
        if delivering_errors.get() {
            self.end_error_delivery(current, &mut publications, &mut starts);
        }
        let mut first_panic = notified.err();
        let failed = first_panic.is_some();
        for (index, (flight, model)) in starts.into_iter().enumerate() {
            if failed {
                drop(flight);
                drop(model);
                if index < announced.get() {
                    // A failure of this send is discarded.
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        self.raise_approve_can_execute_changed();
                    }));
                }
                continue;
            }
            // A disposal before the persister starts prevents the call, and
            // the approval settles silently (spec/20 §10, ADR-0180).
            if *lock(&self.disposed) {
                drop(flight);
                continue;
            }
            let approved = catch_unwind(AssertUnwindSafe(|| {
                if let Err(error) = self.run_approval(flight, model) {
                    self.publish_approve_error(&error);
                }
            }));
            if let Err(payload) = approved {
                first_panic.get_or_insert(payload);
            }
        }
        for publication in publications {
            if let Some(payload) = self.finish_publication(publication) {
                first_panic.get_or_insert(payload);
            }
        }
        let teardown_panic = delivery
            .and_then(Delivery::end)
            .and_then(|teardown| catch_unwind(AssertUnwindSafe(teardown)).err());
        first_panic.or(teardown_panic)
    }

    /// Ends this thread's `errors_changed` delivery, when it is open, and
    /// keeps the scopes and approvals that its subscribers' calls queued
    /// after the last error map, so they still close and settle.
    fn end_error_delivery(
        &self,
        current: ThreadId,
        publications: &mut Vec<Publication<M>>,
        starts: &mut Vec<(ApprovalFlight, M)>,
    ) {
        let rest = {
            let mut state = lock(&self.nested);
            let index = state
                .error_deliveries
                .iter()
                .rposition(|(entry, _)| *entry == current);
            index.map(|index| state.error_deliveries.remove(index).1)
        };
        if let Some(rest) = rest {
            publications.extend(rest.errors);
            starts.extend(rest.starts);
        }
    }

    /// Returns a clone of the last approved or initial snapshot.
    ///
    /// `M::clone` runs while this call holds the snapshot lock, and that lock
    /// is not re-entrant. A model `Clone` that calls this method, or another
    /// method that reads the snapshot, on its own thread never returns. See
    /// [Re-entrant `Clone`](Self#re-entrant-clone).
    pub fn snapshot(&self) -> M {
        self.natives.track(SNAPSHOT);
        clone_locked(&self.snapshot)
    }

    /// Reports whether the current model differs from the snapshot.
    pub fn is_dirty(&self) -> bool {
        self.natives.track(IS_DIRTY);
        // Compare copies, so no lock is held while `PartialEq` runs. The model
        // is read first, so only a snapshot write between the two reads can
        // pair values that never coexisted. Read the pair again when an
        // approval commit, the only snapshot writer, overlapped them (#1073).
        loop {
            let version = self.pair_version.load(Ordering::SeqCst);
            if version % 2 == 1 {
                thread::yield_now();
                continue;
            }
            // The pair is read untracked: `is_dirty` is a node of its own.
            let model = self.component.peek_model();
            let snapshot = clone_locked(&self.snapshot);
            if self.pair_version.load(Ordering::SeqCst) == version {
                return model != snapshot;
            }
        }
    }

    /// Returns the current validation messages in field-key order.
    pub fn errors(&self) -> Vec<String> {
        self.natives.track(ERRORS);
        self.read_errors(|errors| errors.values().cloned().collect())
    }

    /// Returns the current validation errors keyed by field.
    pub fn error_map(&self) -> BTreeMap<String, String> {
        self.natives.track(ERRORS);
        self.read_errors(BTreeMap::clone)
    }

    /// Returns the current error for `field`, when present.
    pub fn field_error(&self, field: &str) -> Option<String> {
        self.natives.track(ERRORS);
        self.read_errors(|errors| errors.get(field).cloned())
    }

    /// Reports whether no validation errors are present.
    pub fn is_valid(&self) -> bool {
        self.natives.track(IS_VALID);
        self.read_errors(BTreeMap::is_empty)
    }

    /// Reports whether approval is currently admitted.
    ///
    /// This is the approve command's predicate: the form is not disposed, no
    /// approval is in flight, the model is valid, and, in strict mode, it is
    /// dirty.
    pub fn can_approve(&self) -> bool {
        if *lock(&self.disposed)
            || self.approval_in_flight.load(Ordering::SeqCst)
            || !self.is_valid()
        {
            return false;
        }
        // Read the flag first, so no lock is held while `is_dirty` runs
        // `PartialEq`.
        let strict = *lock(&self.strict);
        !strict || self.is_dirty()
    }

    /// Reports whether an admitted approval has not settled yet (spec/20
    /// §5.3).
    ///
    /// It is true from admission until settlement, and false after the form
    /// is disposed. It reads the in-flight mark that [`can_approve`](Self::can_approve)
    /// reads. Admission and settlement each raise the approve command's
    /// eligibility change, so a binding re-reads it there.
    pub fn is_approving(&self) -> bool {
        self.natives.track(IS_APPROVING);
        !*lock(&self.disposed) && self.approval_in_flight.load(Ordering::SeqCst)
    }

    /// Persists the captured model and advances or resets the pristine snapshot.
    ///
    /// One approval runs at a time (spec/20 §5.3, ADR-0143). The call returns
    /// `Ok(())` without invoking the persister, changing state, or emitting
    /// anything when the form is disposed, invalid, or already has an approval
    /// in flight, whether that call comes from the persister, an observer, or
    /// another thread. [`set_model`](Self::set_model) and
    /// [`revert`](Self::revert) are not blocked by an approval in flight.
    ///
    /// While another thread holds a publication scope on the form, admission
    /// waits until no other thread holds one, and so does the settlement
    /// before its first step (spec/20 §5.5, ADR-0176). Each wait is recorded
    /// in the process-wide wait-for graph. When an admission wait would close
    /// a wait-for cycle, the call is admitted without it. When a settlement
    /// wait would, the settlement commits at once and holds its own scope.
    ///
    /// An admitted approval raises the approve command's eligibility change
    /// once, then persists. Its settlement clears the in-flight mark first, so
    /// every observer it notifies sees an idle form and may approve again.
    /// Settlement then publishes `errors_changed` when the commit changed the
    /// errors, raises the eligibility change exactly once, and finally
    /// notifies the approval subscribers, or returns the failure to this
    /// caller. A panic in the persister, reset, or snapshotter settles the
    /// same way before it resumes. Disposal during the approval suppresses
    /// settlement.
    ///
    /// A [`set_model`](Self::set_model) or [`revert`](Self::revert) made on
    /// this thread from the post-persist commit (`reset_on_approved`, the
    /// snapshotter, or a validator) or from a settlement `errors_changed` or
    /// eligibility-change observer is queued, so the approval subscribers see
    /// the committed state (spec/20 §5.3, ADR-0174). The queue replays in call
    /// order after the subscribers return, or, when the commit fails, after
    /// the failed settlement's eligibility change and before the failure is
    /// returned. A panicking replay does not stop the later ones and does not
    /// unsettle the approval. After the last replay, the first replay panic
    /// resumes, unless the approval already carries a failure: a failed
    /// commit or a panicking subscriber wins.
    ///
    /// A call from a preparation callback of [`set_model`](Self::set_model)
    /// or [`revert`](Self::revert), or from an `errors_changed` subscriber of
    /// one, is nested (spec/20 §5.4, ADR-0180). It is admitted at once and
    /// returns `Ok(())`. Its eligibility change and its persister follow
    /// after the outermost update on the thread has sent its notifications,
    /// before that update returns. A failure then goes to
    /// [`approve_errors`](Self::approve_errors), and a panic resumes from the
    /// outermost update after its queued updates replay. A disposal before
    /// the persister starts prevents the persister call (spec/20 §10).
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use vmx::FormVm;
    ///
    /// let slot = Arc::new(Mutex::new(None::<FormVm<i32>>));
    /// let persisted = Arc::new(Mutex::new(Vec::new()));
    /// let form = FormVm::builder()
    ///     .initial(1)
    ///     .persister({
    ///         let slot = slot.clone();
    ///         let persisted = persisted.clone();
    ///         move |model: &i32| {
    ///             persisted.lock().unwrap().push(*model);
    ///             // A second approval while this one is in flight does nothing.
    ///             let form = slot.lock().unwrap().take();
    ///             if let Some(form) = form {
    ///                 assert!(!form.can_approve());
    ///                 assert_eq!(form.approve(), Ok(()));
    ///             }
    ///             Ok(())
    ///         }
    ///     })
    ///     .build()
    ///     .unwrap();
    /// *slot.lock().unwrap() = Some(form.clone());
    ///
    /// form.set_model(2);
    /// form.approve().unwrap();
    ///
    /// assert_eq!(*persisted.lock().unwrap(), vec![2]);
    /// assert_eq!(form.snapshot(), 2);
    /// assert!(form.can_approve());
    /// ```
    pub fn approve(&self) -> VmxResult<()> {
        self.approval("FormVm::approve", (), |flight, model| {
            self.run_approval(flight, model).map(|_| ())
        })
    }

    /// One approval call, refused inside an evaluation frame with the write
    /// error (R5.7, R16.7). Its admission and its settlement are each one
    /// write, as the transitions of a lifecycle call are (R15.2), so a
    /// computed over `is_approving` follows both; `idle` is the result of a
    /// call that admits nothing.
    fn approval<R>(
        &self,
        operation: &str,
        idle: R,
        run: impl FnOnce(ApprovalFlight, M) -> VmxResult<R>,
    ) -> VmxResult<R> {
        refuse_in_frame(operation).map_err(vmx_error)?;
        let admitted = library_operation(OperationKind::Mutation, || self.admit_approval());
        let Some((flight, model)) = admitted else {
            return Ok(idle);
        };
        library_operation(OperationKind::Mutation, || run(flight, model))
    }

    /// Persists the captured model like [`approve`](Self::approve), and
    /// reports whether this call saved.
    ///
    /// It returns `Ok(true)` when this call's persister completed and its
    /// post-persist commit was applied. It returns `Ok(false)` when the call
    /// was refused (the form is disposed or invalid, or another approval is in
    /// flight), when disposal before the persister started or during it
    /// suppressed the commit, when a reset superseded the commit (spec/20
    /// §5.6; the saved model still reaches `subscribe_approved`), and for a
    /// nested call, which is queued for the outermost update as `approve`
    /// queues it (ADR-0009). A persister or commit failure is returned as
    /// `approve` returns it.
    ///
    /// ```
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::builder()
    ///     .initial(1)
    ///     .persister(|_: &i32| Ok(()))
    ///     .build()
    ///     .unwrap();
    /// form.set_model(2);
    /// assert_eq!(form.try_approve(), Ok(true));
    /// assert_eq!(form.snapshot(), 2);
    /// ```
    pub fn try_approve(&self) -> VmxResult<bool> {
        self.approval("FormVm::try_approve", false, |flight, model| {
            self.run_approval(flight, model)
        })
    }

    /// Persists an admitted approval and settles it. Returns whether the
    /// commit was applied: `false` when disposal suppressed it or a reset
    /// superseded it.
    fn run_approval(&self, flight: ApprovalFlight, model: M) -> VmxResult<bool> {
        // No lock is held while the persister runs. A panic is caught only to
        // settle the approval before it resumes. The pre-publication window
        // opens when the post-persist commit starts (spec/20 §5.3).
        let admitted_resets = flight.admitted_resets();
        let mut window = None;
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            self.persist_and_commit(&model, &mut window, admitted_resets)
        }));
        match outcome {
            Ok(Ok(CommitOutcome::Applied(changed_errors))) => {
                let window = window.expect("a committed approval opened its window");
                // Settlement step 1: every settlement observer sees an idle
                // form. The commit already opened the settlement scope.
                drop(flight);
                self.settle_approved(model, changed_errors, window);
                Ok(true)
            }
            // A reset superseded the commit (spec/20 §5.6). Nothing was
            // installed, but the approval settles and OnApproved still
            // delivers the saved model, so this call reports false.
            Ok(Ok(CommitOutcome::Superseded)) => {
                let window = window.expect("a superseded approval opened its window");
                drop(flight);
                self.settle_approved(model, None, window);
                Ok(false)
            }
            // Disposal during the approval suppressed the commit and
            // settlement. Updates queued before it replay as no-ops.
            Ok(Ok(CommitOutcome::Suppressed)) => {
                drop(flight);
                if let Some(window) = window {
                    drop(self.finish_publication(window));
                }
                Ok(false)
            }
            // A failed post-persist commit wins over any replay panic.
            Ok(Err(error)) => {
                self.settle_failed(flight, window);
                Err(error)
            }
            Err(panic) => {
                self.settle_failed(flight, window);
                resume_unwind(panic)
            }
        }
    }

    /// Admits an approval when the form is not disposed, is valid, and has
    /// none in flight. Admission sets the in-flight mark before it captures
    /// the model, then raises the approve command's eligibility change once.
    ///
    /// Admission first waits until no other thread holds a publication scope
    /// (spec/20 §5.5). When that wait would close a wait-for cycle, the call
    /// is admitted without it, and its settlement waits instead.
    ///
    /// A nested call (spec/20 §5.4, ADR-0180) queues the admission
    /// notification and the persister start for the outermost update, and
    /// returns `None`.
    fn admit_approval(&self) -> Option<(ApprovalFlight, M)> {
        // Check validity, mark the flight and capture the model under the
        // update lock, so a `set_model` on another thread cannot commit an
        // invalid model between the check and the capture (#719). No callback
        // runs under it, and it is released before the admission observers
        // run.
        let (flight, model, delivery) = {
            let Serialized {
                guard: _serialized, ..
            } = self.serialize();
            if *lock(&self.disposed) || !self.is_valid() {
                return None;
            }
            let resets = self.reset_count.load(Ordering::SeqCst);
            let flight = ApprovalFlight::admit(&self.approval_in_flight, resets, &self.natives)?;
            let (flight, model) = self.queue_nested_approval(flight, self.model())?;
            let delivery = Delivery::begin(&self.publication, &self.disposed)?;
            (flight, model, delivery)
        };
        // The admission notification opens no publication scope, so another
        // thread's `dispose()` defers its teardown until it returns.
        library_operation(OperationKind::Publication, || {
            self.raise_approve_can_execute_changed();
        });
        if let Some(teardown) = delivery.end() {
            teardown();
        }
        // An admission observer that disposes the form prevents the persister
        // call (spec/20 §5.3). Dropping the flight clears the in-flight mark.
        if *lock(&self.disposed) {
            return None;
        }
        Some((flight, model))
    }

    /// Persists `model` and commits the post-persist state: the advanced
    /// snapshot, or the prepared reset transaction. Returns how the commit
    /// ended.
    ///
    /// Once the persister succeeds, it opens the approval's pre-publication
    /// window in `window`, so an update made by the reset callback, the
    /// snapshotter, or a validator is queued (spec/20 §5.3, ADR-0174). A
    /// commit opens the settlement scope in `window`.
    ///
    /// A reset that committed after the admission (`admitted_resets` is the
    /// count then) supersedes the commit (spec/20 §5.6). This checks the count
    /// before it runs `reset_on_approved` or the snapshotter, and
    /// [`commit_approval`](Self::commit_approval) checks it again under the
    /// update lock.
    fn persist_and_commit(
        &self,
        model: &M,
        window: &mut Option<Publication<M>>,
        admitted_resets: u64,
    ) -> VmxResult<CommitOutcome> {
        (self.persister)(model)?;
        if *lock(&self.disposed) {
            return Ok(CommitOutcome::Suppressed);
        }
        let window = window.insert(Publication::enter(&self.publication, Some(true)));
        let superseded = self.reset_count.load(Ordering::SeqCst) != admitted_resets;
        let committed = if superseded {
            self.commit_approval(None, None, admitted_resets, window)
        } else if let Some(reset_on_approved) = &self.reset_on_approved {
            // Prepare the complete transition before mutating local state. The
            // callback or either snapshot operation may fail/panic without a
            // partial assignment. The commit validates the reset model.
            let reset = reset_on_approved(model)?;
            let next_model = (self.snapshotter)(&reset);
            let next_snapshot = (self.snapshotter)(&reset);
            self.commit_approval(
                Some(next_snapshot),
                Some(next_model),
                admitted_resets,
                window,
            )
        } else {
            self.commit_approval(
                Some((self.snapshotter)(model)),
                None,
                admitted_resets,
                window,
            )
        };
        Ok(committed)
    }

    /// Commits the post-persist state: the advanced snapshot, or a prepared
    /// reset model, which it validates first.
    ///
    /// The commit is authoritative over edits made during the approval
    /// (spec/20 §5.1) and yields only to disposal and to a superseding reset.
    /// The reset model's validators run with no lock held, so another thread's
    /// `set_model` or `revert` meanwhile commits at once, and the reset then
    /// overwrites it
    /// (§5.3, ADR-0215). Before settlement step 1, this step waits until no
    /// other thread holds a publication scope (§5.5). When that wait would
    /// close a wait-for cycle, it commits at once, and two threads then hold
    /// scopes. It installs every field in one step before the approval
    /// outcome is published, so synchronous observers cannot see a reset
    /// model paired with the previous snapshot or errors. A commit opens the
    /// settlement scope in `window` before it releases the update lock.
    ///
    /// A `None` snapshot, or a `reset` count that moved since `admitted_resets`,
    /// means a reset superseded the commit (spec/20 §5.6). Then nothing is
    /// installed, the settlement scope still opens, and the call returns
    /// [`CommitOutcome::Superseded`], so the approval still settles.
    /// Returns [`CommitOutcome::Applied`] with the committed error map when the
    /// effective errors changed, and [`CommitOutcome::Suppressed`] when
    /// disposal suppressed the commit.
    fn commit_approval(
        &self,
        snapshot: Option<M>,
        reset: Option<M>,
        admitted_resets: u64,
        window: &mut Publication<M>,
    ) -> CommitOutcome {
        // The reset model is validated before any field changes (#1046). A
        // validator registration on any thread during that run makes the
        // validation run again. An update needs no rerun: the reset is
        // authoritative.
        let mut validated: Option<(u64, BTreeMap<String, String>)> = None;
        let serialized = loop {
            if let (Some(model), None) = (&reset, &validated) {
                let revalidations = self.revalidations.load(Ordering::SeqCst);
                validated = Some((revalidations, self.validation_errors_for(model)));
            }
            let Serialized {
                guard: serialized, ..
            } = self.serialize();
            if *lock(&self.disposed) {
                drop(serialized);
                return CommitOutcome::Suppressed;
            }
            let registered = validated.as_ref().is_some_and(|(revalidations, _)| {
                self.revalidations.load(Ordering::SeqCst) != *revalidations
            });
            if !registered {
                break serialized;
            }
            drop(serialized);
            validated = None;
        };
        // Settlement step 1 checks the supersession again under the lock, so a
        // reset that committed while the validators ran wins (spec/20 §5.6).
        // The superseded values are dropped after the lock is released.
        let snapshot = match snapshot {
            Some(snapshot) if self.reset_count.load(Ordering::SeqCst) == admitted_resets => {
                snapshot
            }
            stale => {
                window.open_scope();
                drop(serialized);
                drop((stale, reset));
                return CommitOutcome::Superseded;
            }
        };
        let reset = reset.zip(validated.map(|(_, errors)| errors));
        self.note_commit();
        // The odd pair version marks the snapshot write, and a reset's model
        // install, for `is_dirty` (#1073); no user code runs inside it.
        self.pair_version.fetch_add(1, Ordering::SeqCst);
        let replaced_snapshot = std::mem::replace(&mut *lock(&self.snapshot), snapshot);
        // R15.2: the new snapshot changes `is_dirty`.
        self.natives.commit(&[SNAPSHOT, IS_DIRTY]);
        let (changed_errors, replaced_model) = match reset {
            Some((model, errors)) => {
                let (changed_errors, replaced) = self.install(model, errors);
                (changed_errors, Some(replaced))
            }
            None => (None, None),
        };
        self.pair_version.fetch_add(1, Ordering::SeqCst);
        // The generation moves after the install, so a preparation that reads
        // the new generation also reads the new state (spec/20 §5.4).
        self.commit_generation.fetch_add(1, Ordering::SeqCst);
        window.open_scope();
        drop(serialized);
        // Replaced values are dropped after the update lock is released.
        drop((replaced_snapshot, replaced_model));
        CommitOutcome::Applied(changed_errors)
    }

    /// Settlement steps 2 to 4 of a committed approval. The in-flight mark is
    /// already clear, and `window` holds the settlement scope and is still in
    /// its pre-publication window.
    ///
    /// The updates queued in the window replay after the approval subscribers
    /// have run and the scope has closed (spec/20 §5.3, ADR-0174). A
    /// subscriber panic wins over a replay panic; otherwise the first replay
    /// panic resumes after the last replay (#740, #1050).
    fn settle_approved(
        &self,
        model: M,
        changed_errors: Option<BTreeMap<String, String>>,
        window: Publication<M>,
    ) {
        // The notifications and the approval subscribers are one library
        // publication, which holds the drain (R15.2).
        let published = library_operation(OperationKind::Publication, || {
            // Updates made by these observers are queued until the approval
            // subscribers have seen the committed state. Hub delivery
            // isolates observer panics; the guard covers any other unwind.
            let notified = catch_unwind(AssertUnwindSafe(|| {
                if let Some(errors) = changed_errors {
                    self.publish_validation_changed(errors);
                }
                // The one settlement notification also covers any strict or
                // validity change made by the commit.
                self.raise_approve_can_execute_changed();
            }));
            // The subscribers run outside this approval's window, so their
            // edits commit at once, also when the approval is nested (spec/20
            // §5.5).
            window.end_pre_publication();
            // Snapshot only the identities: each callback is looked up when
            // its turn comes, so a callback detached (or a form disposed)
            // earlier in this emission neither runs nor stays alive until it
            // ends (ADR-0139). A disposal whose teardown waits for this
            // publication stops the emission in the same way. A panicking
            // subscriber still lets the queued updates replay, as the other
            // flavors replay them in `finally`; the panic then continues to
            // the approve caller (#740).
            notified.and_then(|()| {
                catch_unwind(AssertUnwindSafe(|| {
                    let ids: Vec<u64> = lock(&self.approved_callbacks)
                        .entries
                        .iter()
                        .map(|entry| entry.id)
                        .collect();
                    for id in ids {
                        if *lock(&self.disposed) {
                            break;
                        }
                        let callback = lock(&self.approved_callbacks).callback(id);
                        if let Some(callback) = callback {
                            callback(model.clone());
                        }
                    }
                }))
            })
        });
        // An enclosing publication on this thread keeps the queue until its
        // own scope has ended.
        let replay_panic = self.finish_publication(window);
        if let Err(payload) = published {
            drop(replay_panic);
            resume_unwind(payload);
        }
        if let Some(payload) = replay_panic {
            resume_unwind(payload);
        }
    }

    /// Settlement of a failed post-persist commit, or of a failed persister
    /// when `window` is `None`.
    ///
    /// Before step 1 it waits until no other thread holds a publication
    /// scope, then holds its own scope over its eligibility change (spec/20
    /// §5.5). The window ends with the failure, so the settlement's
    /// eligibility-change observers update at once. The updates queued on
    /// this thread then replay before the caller routes the failure, which
    /// wins over any replay panic (spec/20 §5.3, ADR-0174).
    fn settle_failed(&self, flight: ApprovalFlight, window: Option<Publication<M>>) {
        let ended_window = window.is_some();
        let mut publication = window.unwrap_or_else(|| Publication::enter(&self.publication, None));
        {
            let Serialized {
                guard: _serialized, ..
            } = self.serialize();
            publication.open_scope();
        }
        // Settlement step 1.
        drop(flight);
        if ended_window {
            publication.end_pre_publication();
        }
        let notified = library_operation(OperationKind::Publication, || {
            catch_unwind(AssertUnwindSafe(|| {
                self.raise_approve_can_execute_changed();
            }))
        });
        drop(self.finish_publication(publication));
        if let Err(payload) = notified {
            resume_unwind(payload);
        }
    }

    /// Ends one publication. When it was this thread's outermost, it closes
    /// the scope first, then replays the thread's queue in the order the
    /// updates joined, and then runs a teardown that a `dispose()` left for
    /// it. Each update replays as a new call, under its own unwind
    /// guard, so a panicking replay does not stop the later ones (spec/20
    /// §5.3 and §5.5, ADR-0174, ADR-0176). The teardown runs under the same
    /// guard, after the last replay. Returns the first panic of a replay or
    /// the teardown; later ones are dropped.
    fn finish_publication(&self, publication: Publication<M>) -> Option<PanicPayload> {
        let Finished { queued, teardown } = publication.finish();
        let mut first_panic = None;
        for update in queued {
            let replayed = catch_unwind(AssertUnwindSafe(|| match update {
                QueuedUpdate::Assign(model) => self.set_model(model),
                QueuedUpdate::Revert => self.revert(),
                QueuedUpdate::Revalidate => self.revalidate(),
                QueuedUpdate::Reset(model) => self.reset(model),
            }));
            if let Err(payload) = replayed {
                if first_panic.is_none() {
                    first_panic = Some(payload);
                }
            }
        }
        if let Some(teardown) = teardown {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(teardown)) {
                if first_panic.is_none() {
                    first_panic = Some(payload);
                }
            }
        }
        first_panic
    }

    /// Restores the last snapshot and publishes the revert outcome.
    ///
    /// Like [`set_model`](Self::set_model), a revert prepares before it
    /// commits (spec/20 §5.4, ADR-0144): the snapshotter copies the snapshot
    /// and the validators run on that copy before the form changes. A panic in
    /// either unwinds with the form unchanged and nothing published, including
    /// no [`FormRevertedMessage`]. No lock is held while those callbacks run,
    /// and the revert checks the same three cases as
    /// [`set_model`](Self::set_model) when its preparation completes
    /// (spec/20 §5.4, ADR-0215).
    ///
    /// A revert made while an approval commits or publishes the notifications
    /// that precede its approval subscribers is queued like
    /// [`set_model`](Self::set_model), after the same preparation, and
    /// replays after those subscribers have run (spec/20 §5.3, ADR-0174).
    /// It waits for another thread's publication scope, or is queued for that
    /// thread, as [`set_model`](Self::set_model) is (spec/20 §5.5).
    pub fn revert(&self) {
        mutation_or("FormVm::revert", (), || {
            if *lock(&self.disposed) {
                return;
            }
            let Some(refused_by) = self.begin_update(true) else {
                return;
            };
            self.run_update(|| self.restore(refused_by));
        });
    }

    /// Prepares a revert with no lock held, then places or commits it under
    /// the update lock, and returns its notifications.
    fn restore(&self, refused_by: Option<ThreadId>) -> Step<M> {
        let base = self.preparation_base();
        let snapshot = self.snapshot();
        let restored = (self.snapshotter)(&snapshot);
        let update = self.prepare_update(None, Some(snapshot), restored);
        let guard = self.update_lock.acquire();
        match self.place_prepared(base, QueuedUpdate::Revert, refused_by, true) {
            Placement::Commit(_) => {}
            Placement::Retry(retry) => {
                return Step {
                    retry: Some(retry),
                    discarded: Some(update),
                    ..Step::default()
                };
            }
            Placement::Done => {
                return Step {
                    discarded: Some(update),
                    ..Step::default()
                };
            }
        }
        let approve_gate_changed = update.approve_gate_changed;
        let changed_errors = self.commit_update(update.model, None, update.errors);
        let step = self.committed(
            changed_errors,
            vec![
                Notice::Reverted { nested: false },
                Notice::Model,
                Notice::Eligibility(approve_gate_changed),
            ],
        );
        drop(guard);
        step
    }

    /// Returns the lazily created approval command.
    ///
    /// Executing it runs [`approve`](Self::approve) and routes a failure to
    /// [`approve_errors`](Self::approve_errors). Its eligibility is
    /// [`can_approve`](Self::can_approve), so it is disabled while an approval
    /// is in flight, and its eligibility change fires when an approval is
    /// admitted and once when it settles. An update also fires it once when
    /// it changes [`is_valid`](Self::is_valid), or
    /// [`is_dirty`](Self::is_dirty) in strict mode, also while an approval is
    /// in flight (spec/20 §5.2, ADR-0196). A settlement observer, such as an
    /// approval or `approve_errors` subscriber, may execute it again: that
    /// approval is admitted and runs before the observer's `execute` returns.
    /// Executed from a preparation callback or an update's `errors_changed`
    /// subscriber, it is nested, and the approval persists after the
    /// outermost update's notifications, as [`approve`](Self::approve)
    /// states.
    pub fn approve_command(&self) -> RelayCommand {
        self.approve_command
            .get_or_init(|| {
                let form = self.command_target();
                RelayCommandBuilder::default()
                    .shared_action(move || {
                        if let Err(error) = form.approve() {
                            form.publish_approve_error(&error);
                        }
                    })
                    .can_execute({
                        let form = self.command_target();
                        move || form.can_approve()
                    })
                    .trigger(self.approve_can_execute_changed.clone())
                    // A library command: its predicate runs untracked (R10.10).
                    .untracked_predicate()
                    .build()
            })
            .clone()
    }

    /// Returns the lazily created revert command.
    pub fn deny_command(&self) -> RelayCommand {
        self.deny_command
            .get_or_init(|| {
                let form = self.command_target();
                RelayCommand::new_shared(move || form.revert())
                    .with_can_execute({
                        let form = self.command_target();
                        move || !*lock(&form.disposed)
                    })
                    .untracked_predicate()
            })
            .clone()
    }

    /// Returns the form's external message hub.
    pub fn hub(&self) -> MessageHub {
        self.hub.clone()
    }

    /// Returns the stream-like hub that publishes validation-map changes.
    #[deprecated(since = "0.37.0", note = "carries no map; use `error_map_changes()`")]
    pub fn errors_changed(&self) -> MessageStream {
        self.errors_changed.clone().into()
    }

    /// Returns the hub that receives failures from fire-and-forget approval.
    #[deprecated(
        since = "0.37.0",
        note = "carries only the error text; use `approve_error_stream()`, which delivers the original `VmxError`"
    )]
    pub fn approve_errors(&self) -> MessageStream {
        self.approve_errors.clone().into()
    }

    /// Returns the typed stream of validation-map changes.
    ///
    /// Each commit that changes the effective errors sends the committed map
    /// once, in the same publication scope as the `errors_changed` hub
    /// message. It is hot: a subscriber receives the changes made after it
    /// subscribes, and no earlier map. An unchanged map sends nothing.
    ///
    /// This is the spec's `ErrorsChanged` stream. The spec's `Errors` map is
    /// [`error_map`](Self::error_map).
    pub fn error_map_changes(&self) -> ReadOnlyValueStream<BTreeMap<String, String>> {
        self.error_map_changes.clone().into()
    }

    /// Returns the typed stream of approval persister failures.
    ///
    /// A fire-and-forget approval that fails publishes its original
    /// [`VmxError`] here once, to the subscribers present at that time. It
    /// is the typed form of the `approve_errors` hub, which carries only the
    /// error text. The stream completes when the form is disposed.
    pub fn approve_error_stream(&self) -> CommandErrorStream {
        self.approve_error_stream.clone()
    }

    /// Registers a callback invoked with each successfully persisted model.
    ///
    /// The registration lasts until the form is disposed and cannot be
    /// detached; a registration made after disposal is dropped at once.
    /// Prefer [`subscribe_approved`](Self::subscribe_approved), which returns
    /// a handle that detaches the callback.
    ///
    /// Existing call sites keep compiling and keep their registration:
    ///
    /// ```
    /// # #![allow(deprecated)]
    /// use std::sync::atomic::{AtomicUsize, Ordering};
    /// use std::sync::Arc;
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::new("profile", 1);
    /// let approvals = Arc::new(AtomicUsize::new(0));
    /// let counted = approvals.clone();
    /// form.on_approved(move |_| {
    ///     counted.fetch_add(1, Ordering::SeqCst);
    /// });
    ///
    /// form.set_model(2);
    /// form.approve().unwrap();
    ///
    /// assert_eq!(approvals.load(Ordering::SeqCst), 1);
    /// ```
    #[deprecated(
        since = "0.31.0",
        note = "cannot be detached before the form is disposed; use `subscribe_approved()`"
    )]
    pub fn on_approved<F>(&self, callback: F)
    where
        F: Fn(M) + Send + Sync + 'static,
    {
        let rejected = lock(&self.approved_callbacks).register(Arc::new(callback), None);
        drop(rejected);
    }

    /// Subscribes to each successfully persisted model and returns a handle
    /// that detaches the callback.
    ///
    /// Callbacks run in registration order, after the approval state is
    /// published. A callback registered during an approval starts with the
    /// next one, and a callback detached during an approval before its turn
    /// does not receive it. Later subscribers do not receive earlier
    /// approvals. After [`dispose`](Self::dispose) the form keeps no
    /// callback, and a subscription made then is inactive and releases its
    /// captures at once.
    ///
    /// Keep the returned handle for as long as the callback should run:
    /// dropping it detaches the callback.
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::new("profile", 1);
    /// let saved = Arc::new(Mutex::new(Vec::new()));
    /// let subscription = {
    ///     let saved = saved.clone();
    ///     form.subscribe_approved(move |model| saved.lock().unwrap().push(model))
    /// };
    ///
    /// form.set_model(2);
    /// form.approve().unwrap();
    /// subscription.dispose(); // or drop it when the view closes
    /// form.set_model(3);
    /// form.approve().unwrap();
    ///
    /// assert_eq!(*saved.lock().unwrap(), vec![2]);
    ///
    /// // A handle that is not kept detaches at once.
    /// drop(form.subscribe_approved(|_| unreachable!("detached")));
    /// form.set_model(4);
    /// form.approve().unwrap();
    /// ```
    pub fn subscribe_approved<F>(&self, callback: F) -> ApprovalSubscription
    where
        F: Fn(M) + Send + Sync + 'static,
    {
        self.register_approved(Arc::new(callback), None)
    }

    /// Subscribes like [`subscribe_approved`](Self::subscribe_approved), and
    /// also calls `on_completed` once when the form is disposed (spec/20
    /// §10, ADR-0210).
    ///
    /// `on_completed` runs once, after the form's `errors_changed()` and
    /// `approve_errors()` hubs and its `error_map_changes()` and
    /// `approve_error_stream()` streams are disposed, with no form lock
    /// held. A repeated [`dispose`](Self::dispose) does not run it again. On a form
    /// that is already disposed it runs at once, `on_approved` never runs,
    /// and the returned handle is inactive. Detaching the handle before the
    /// form is disposed releases both callbacks, and `on_completed` never
    /// runs.
    ///
    /// A panic in `on_completed` is contained, as a hub completion callback
    /// is, so disposal still completes the other subscribers. A panic in
    /// `on_approved` propagates out of [`approve`](Self::approve), as it does
    /// for [`subscribe_approved`](Self::subscribe_approved) (ADR-0139).
    ///
    /// ```
    /// use std::sync::atomic::{AtomicUsize, Ordering};
    /// use std::sync::Arc;
    /// use vmx::FormVm;
    ///
    /// let form = FormVm::new("profile", 1);
    /// let completed = Arc::new(AtomicUsize::new(0));
    /// let subscription = {
    ///     let completed = completed.clone();
    ///     form.subscribe_approved_with_completion(
    ///         |_model| {},
    ///         move || {
    ///             completed.fetch_add(1, Ordering::SeqCst);
    ///         },
    ///     )
    /// };
    ///
    /// form.dispose();
    /// form.dispose();
    ///
    /// assert_eq!(completed.load(Ordering::SeqCst), 1);
    /// assert!(!subscription.is_active());
    /// ```
    pub fn subscribe_approved_with_completion<F, C>(
        &self,
        on_approved: F,
        on_completed: C,
    ) -> ApprovalSubscription
    where
        F: Fn(M) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        self.register_approved(Arc::new(on_approved), Some(Arc::new(on_completed)))
    }

    fn register_approved(
        &self,
        callback: ApprovedCallback<M>,
        completion: Option<ApprovedCompletion>,
    ) -> ApprovalSubscription {
        let registered = lock(&self.approved_callbacks).register(callback, completion);
        match registered {
            Ok(id) => ApprovalSubscription::new(id, Arc::downgrade(&self.approved_callbacks)),
            Err(rejected) => {
                // The form is disposed: complete at once, with no lock held.
                complete_approved(vec![rejected]);
                ApprovalSubscription::inactive()
            }
        }
    }

    /// Disposes commands and notification hubs and makes later mutations inert.
    ///
    /// After the hubs complete, disposal releases the approval callbacks and
    /// calls the completion callback of each
    /// [`subscribe_approved_with_completion`](Self::subscribe_approved_with_completion)
    /// subscription once, with no form lock held (spec/20 §10, ADR-0210).
    ///
    /// Disposal waits until no other thread holds a publication scope on the
    /// form (spec/20 §5.5). When that wait would close a wait-for cycle, the
    /// call marks the form disposed and returns at once, and later calls are
    /// inert. Either way, calls on other threads that wait for a publication
    /// scope stop waiting and find the form disposed.
    ///
    /// Work outside a publication scope does not make disposal wait: an
    /// approval's admission notification, an update or a validator
    /// registration from its preparation until it returns, or an
    /// `approve_errors` send. When such work is in progress on any thread,
    /// disposal marks the form disposed and returns at once. An update that
    /// is preparing then commits nothing (spec/20 §5.4, ADR-0215). This also
    /// applies to a disposal from an observer of that work. A disposal from
    /// a preparation callback on the preparing thread, with no other such
    /// work in progress, tears down at once.
    ///
    /// After a refused wait, or while a delivery outside a scope is in
    /// progress, the teardown is deferred: no hub completes and no command is
    /// disposed yet. The teardown runs when no publication and no delivery
    /// remains on any thread, on the thread that ends the last one (spec/20
    /// §5.5). That thread can be another thread than the publishing or
    /// delivering thread that the disposal found. For example, when threads A
    /// and C each deliver outside a scope and A returns first, the teardown
    /// runs on C when C returns.
    pub fn dispose(&self) {
        mutation_or("FormVm::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        loop {
            let Serialized { guard, refused_by } = self.serialize();
            if let Some(owner) = refused_by {
                if self.defer_teardown(owner) {
                    return;
                }
                // The publisher ended its scope meanwhile: wait again.
                drop(guard);
                continue;
            }
            let tear_down_now = {
                let mut state = lock(&self.publication.state);
                let mut disposed = lock(&self.disposed);
                if std::mem::replace(&mut *disposed, true) {
                    return;
                }
                drop(disposed);
                // Only this thread's own preparations are in progress: a
                // disposal from a preparation callback tears down at once.
                let current = thread::current().id();
                let own = state
                    .preparing
                    .iter()
                    .filter(|entry| **entry == current)
                    .count();
                if state.deliveries == own {
                    true
                } else {
                    let form = self.clone();
                    state.teardown = Some(Box::new(move || form.tear_down()));
                    false
                }
            };
            drop(guard);
            self.wake_scope_waiters();
            if tear_down_now {
                self.tear_down();
            }
            return;
        }
    }

    /// Marks the form disposed and leaves its teardown to the publishers, when
    /// `owner` still holds a scope. Returns `false` when it no longer does.
    fn defer_teardown(&self, owner: ThreadId) -> bool {
        let mut state = lock(&self.publication.state);
        if !state.holds_scope(owner) {
            return false;
        }
        let mut disposed = lock(&self.disposed);
        if !std::mem::replace(&mut *disposed, true) {
            drop(disposed);
            let form = self.clone();
            state.teardown = Some(Box::new(move || form.tear_down()));
            drop(state);
            self.publication.closed.notify_all();
        }
        true
    }

    /// Wakes the calls that wait for a publication scope after this thread
    /// marked the form disposed, so they stop waiting (spec/20 §5.5). Taking
    /// the state lock first orders the mark before any waiter's next check.
    fn wake_scope_waiters(&self) {
        drop(lock(&self.publication.state));
        self.publication.closed.notify_all();
    }

    /// The §10 teardown of a disposed form.
    fn tear_down(&self) {
        self.natives.release();
        if let Some(command) = self.approve_command.get() {
            command.dispose();
        }
        if let Some(command) = self.deny_command.get() {
            command.dispose();
        }
        self.approve_can_execute_changed.dispose();
        self.errors_changed.dispose();
        self.approve_errors.dispose();
        self.error_map_changes.dispose();
        self.approve_error_stream.dispose();
        let released = {
            let mut registry = lock(&self.approved_callbacks);
            registry.closed = true;
            std::mem::take(&mut registry.entries)
        };
        // Complete the approval subscribers after the hubs, with no lock
        // held (spec/20 §10, ADR-0210).
        complete_approved(released);
        let field_validators = std::mem::take(&mut *lock(&self.field_validators));
        let model_validators = std::mem::take(&mut *lock(&self.model_validators));
        drop(field_validators);
        drop(model_validators);
        // The form's hub carries only the spec/20 §8 messages (model and
        // FormReverted). The wrapped component's ConstructionStatusChanged
        // (Disposed) is not one, and no other flavor publishes it.
        self.component.detach_hub();
        let _ = self.component.dispose();
    }

    fn command_target(&self) -> Self {
        let mut target = self.clone();
        target.approve_command = Arc::new(OnceLock::new());
        target.deny_command = Arc::new(OnceLock::new());
        target
    }

    /// Installs the initial model's errors. Construction runs the same
    /// preparation as an update, so a panicking validator fails construction
    /// and produces no form (spec/20 §5.4).
    fn with_initial_validation(self) -> Self {
        let errors = self.validation_errors_for(&self.model());
        lock(&self.errors).committed = errors;
        self
    }

    /// Revalidates the live model after a validator registration, then
    /// publishes an effective error change and, when the run changed
    /// `is_valid`, the approve command's eligibility change (spec/20 §5.2,
    /// ADR-0196).
    ///
    /// The run is an update frame (spec/20 §5.4 and §5.5, #1231, ADR-0216).
    /// It waits like [`set_model`](Self::set_model) while another thread holds
    /// a publication scope, runs the validators with no lock held, and sends
    /// `errors_changed` in its own update scope. When its wait would close a
    /// wait-for cycle, it joins the publisher's queue and replays there as a
    /// new revalidation. In this thread's own pre-publication window it
    /// commits at once. A registration from a preparation callback or an
    /// `errors_changed` subscriber is nested: it commits at once, makes the
    /// interrupted update stale, and returns before its notifications. An
    /// update or registration that one of its validators commits supersedes
    /// it, and a commit of another thread makes it run again.
    fn revalidate(&self) {
        if *lock(&self.disposed) {
            return;
        }
        self.revalidations.fetch_add(1, Ordering::SeqCst);
        let Some(refused_by) = self.begin_update(false) else {
            return;
        };
        self.run_update(|| self.recheck(refused_by));
    }

    /// Prepares a revalidation with no lock held, then places or commits it
    /// under the update lock, and returns its notifications. A refused one
    /// joins the publisher's queue without preparing.
    fn recheck(&self, refused_by: Option<ThreadId>) -> Step<M> {
        let base = self.preparation_base();
        let prepared = refused_by
            .is_none()
            .then(|| (self.is_valid(), self.validation_errors_for(&self.model())));
        let guard = self.update_lock.acquire();
        match self.place_prepared(base, QueuedUpdate::Revalidate, refused_by, false) {
            Placement::Commit(_) => {}
            Placement::Retry(retry) => {
                return Step {
                    retry: Some(retry),
                    ..Step::default()
                };
            }
            Placement::Done => return Step::default(),
        }
        let Some((was_valid, errors)) = prepared else {
            return Step::default();
        };
        self.note_commit();
        let validity_changed = was_valid != errors.is_empty();
        let changed_errors = self.replace_validation_errors(errors);
        self.commit_errors(changed_errors.is_some(), validity_changed);
        // The generation moves after the install (see `commit_update`).
        self.commit_generation.fetch_add(1, Ordering::SeqCst);
        let step = self.committed(changed_errors, vec![Notice::Eligibility(validity_changed)]);
        drop(guard);
        step
    }

    /// Routes a command-path approval failure to `approve_errors`. The send
    /// opens no publication scope, so a `dispose()` meanwhile defers its
    /// teardown until the send returns (spec/20 §5.5).
    fn publish_approve_error(&self, error: &VmxError) {
        let Some(delivery) = Delivery::begin(&self.publication, &self.disposed) else {
            return;
        };
        library_operation(OperationKind::Publication, || {
            // R9.8: the component's queued announcements go first.
            flush(&self.component.core);
            self.approve_errors.send(Message::Custom {
                sender_id: self.component.id(),
                sender_name: self.component.name().into(),
                name: error.to_string(),
            });
            self.approve_error_stream.publish(error.clone());
        });
        if let Some(teardown) = delivery.end() {
            teardown();
        }
    }

    /// Takes the update lock for a form call, after the call's wait for other
    /// threads' publication scopes (spec/20 §5.5, ADR-0176).
    ///
    /// While another thread holds a scope, the call waits until no other
    /// thread holds one, and each wait records an edge to one publisher in the
    /// wait-for graph. When that wait would close a live wait-for cycle, the
    /// call takes the lock without waiting and reports the publisher in
    /// [`Serialized::refused_by`]. Disposal ends the wait.
    ///
    /// No callback runs under the update lock, so a call made while this
    /// thread holds it comes from code such as a model `Clone`. It does not
    /// wait.
    ///
    /// A nested call (spec/20 §5.4, ADR-0180) never waits for another
    /// thread's scope. It takes the refused-wait result at once and reports a
    /// publisher in [`Serialized::refused_by`].
    fn serialize(&self) -> Serialized<'_> {
        let current = thread::current().id();
        if self.update_lock.is_held_by_current() {
            let guard = self.update_lock.acquire();
            let refused_by = if self.nested_here() && !*lock(&self.disposed) {
                lock(&self.publication.state).foreign_publisher(current)
            } else {
                None
            };
            return Serialized { guard, refused_by };
        }
        loop {
            let guard = self.update_lock.acquire();
            let publisher = if *lock(&self.disposed) {
                None
            } else {
                lock(&self.publication.state).foreign_publisher(current)
            };
            let Some(owner) = publisher else {
                return Serialized {
                    guard,
                    refused_by: None,
                };
            };
            if self.nested_here() {
                return Serialized {
                    guard,
                    refused_by: Some(owner),
                };
            }
            // Never wait for a scope while holding the update lock: the
            // publisher may need it.
            drop(guard);
            if self.publication.wait_for_scope(owner, &self.disposed) {
                continue;
            }
            let guard = self.update_lock.acquire();
            if lock(&self.publication.state).holds_scope(owner) {
                return Serialized {
                    guard,
                    refused_by: Some(owner),
                };
            }
        }
    }

    /// Admits an update: its wait for other threads' publication scopes,
    /// which leaves no lock held. Returns the publisher that refused the
    /// wait, or `None` (outer) when the form is disposed.
    ///
    /// A `set_model` or `revert` passes `queues_in_own_window`. Made in this
    /// thread's own pre-publication window, it does not wait: it joins this
    /// thread's queue (spec/20 §5.5, ADR-0215). A revalidation there waits
    /// and commits at once.
    fn begin_update(&self, queues_in_own_window: bool) -> Option<Option<ThreadId>> {
        let refused_by = if queues_in_own_window && self.pre_publishing_here() {
            None
        } else {
            self.serialize().refused_by
        };
        let disposed = *lock(&self.disposed);
        (!disposed).then_some(refused_by)
    }

    /// Reports whether this thread's innermost settlement is in its
    /// pre-publication window.
    fn pre_publishing_here(&self) -> bool {
        lock(&self.publication.state).pre_publishing(thread::current().id())
    }

    /// Reads the commit generation and this thread's own commit and queue
    /// counts before a preparation's first callback. The caller runs a
    /// frame.
    fn preparation_base(&self) -> Base {
        let generation = self.commit_generation.load(Ordering::SeqCst);
        let (commits, queued) = lock(&self.nested)
            .frames(thread::current().id())
            .map_or((0, 0), |entry| (entry.commits, entry.queued));
        Base {
            generation,
            commits,
            queued,
        }
    }

    /// Counts a commit of this thread, so its preparations in progress are
    /// stale. The caller holds the update lock.
    fn note_commit(&self) {
        if let Some(entry) = lock(&self.nested).frames(thread::current().id()) {
            entry.commits += 1;
        }
    }

    /// Places a prepared call (spec/20 §5.3, §5.4 and §5.5, ADR-0174,
    /// ADR-0176, ADR-0215). The caller holds the update lock.
    ///
    /// It checks, in order:
    ///
    /// 1. The form was disposed: the call is dropped.
    /// 2. A callback on this thread committed or queued another update: the
    ///    preparation is stale and is dropped, so that newer state stands.
    /// 3. A call made in this thread's pre-publication window joins this
    ///    thread's queue, when `own_window_queues` is set. A call whose wait
    ///    was refused joins the queue of the publisher that refused it, or
    ///    runs again when that publisher has ended its publications
    ///    meanwhile. Another thread's commit does not affect a queued call.
    /// 4. Another thread committed since the preparation started, or now
    ///    holds a publication scope: the call runs again as a new call.
    /// 5. Otherwise the call is returned for the caller to commit.
    fn place_prepared(
        &self,
        base: Base,
        update: QueuedUpdate<M>,
        refused_by: Option<ThreadId>,
        own_window_queues: bool,
    ) -> Placement<M> {
        let current = thread::current().id();
        let stale = *lock(&self.disposed)
            || lock(&self.nested)
                .frames(current)
                .is_some_and(|entry| entry.commits != base.commits || entry.queued != base.queued);
        if stale {
            drop(update);
            return Placement::Done;
        }
        let mut state = lock(&self.publication.state);
        let target = if own_window_queues && state.pre_publishing(current) {
            Some(current)
        } else {
            refused_by
        };
        let Some(target) = target else {
            let overtaken = self.commit_generation.load(Ordering::SeqCst) != base.generation
                || state.foreign_publisher(current).is_some();
            return if overtaken {
                Placement::Retry(update)
            } else {
                Placement::Commit(update)
            };
        };
        let Some(entry) = state.entry(target) else {
            return Placement::Retry(update);
        };
        entry.queued.push(update);
        drop(state);
        if let Some(entry) = lock(&self.nested).frames(current) {
            entry.queued += 1;
        }
        Placement::Done
    }

    /// Opens a committed update's scope when its errors changed, so its
    /// `errors_changed` delivery reaches observers in commit order (spec/20
    /// §5.5). The scope keeps the committed map for `error_map_changes`. The
    /// caller holds the update lock.
    fn open_update_scope(
        &self,
        changed_errors: Option<BTreeMap<String, String>>,
    ) -> Option<Publication<M>> {
        changed_errors.map(|errors| {
            let mut publication = Publication::enter(&self.publication, None);
            publication.open_scope();
            publication.errors = Some(errors);
            publication
        })
    }

    /// Computes the rest of an update to `model` without changing the form:
    /// whether it changes an approval gate, and the model's validation
    /// result. Every callback runs on copies, with no lock held (spec/20 §5.4,
    /// ADR-0215).
    ///
    /// Only strict mode reads dirty state, so only a strict form runs the
    /// dirty comparisons, also while the form is invalid (spec/20 §5.2,
    /// ADR-0216). A missing `live` or `snapshot` is copied from the form when
    /// needed.
    fn prepare_update(&self, live: Option<M>, snapshot: Option<M>, model: M) -> PreparedUpdate<M> {
        let strict = *lock(&self.strict);
        let dirty_inputs = strict.then(|| {
            (
                live.unwrap_or_else(|| self.model()),
                snapshot.unwrap_or_else(|| self.snapshot()),
            )
        });
        let was_valid = self.is_valid();
        let was_dirty = dirty_inputs
            .as_ref()
            .map(|(live, snapshot)| live != snapshot);
        let errors = self.validation_errors_for(&model);
        let is_dirty = dirty_inputs
            .as_ref()
            .map(|(_, snapshot)| model != *snapshot);
        // An update that changes both gates raises one change (spec/20 §5.2).
        let approve_gate_changed = was_valid != errors.is_empty() || was_dirty != is_dirty;
        PreparedUpdate {
            model,
            snapshot: None,
            errors,
            approve_gate_changed,
        }
    }

    /// Commits a placed preparation in one step: the model and its errors,
    /// and for a reset also its snapshot (spec/20 §5.6). The caller holds the
    /// update lock and placed the update.
    ///
    /// Returns the committed error map when the effective errors changed.
    fn commit_update(
        &self,
        model: M,
        snapshot: Option<M>,
        errors: BTreeMap<String, String>,
    ) -> Option<BTreeMap<String, String>> {
        self.note_commit();
        let resetting = snapshot.is_some();
        // The odd pair version covers both writes of a reset, for `is_dirty`
        // (#1073).
        if resetting {
            self.pair_version.fetch_add(1, Ordering::SeqCst);
        }
        let replaced_snapshot =
            snapshot.map(|snapshot| std::mem::replace(&mut *lock(&self.snapshot), snapshot));
        if replaced_snapshot.is_some() {
            self.natives.commit(&[SNAPSHOT]);
        }
        // The replaced model is dropped after the model mutex is released.
        let (changed_errors, replaced) = self.install(model, errors);
        if resetting {
            self.pair_version.fetch_add(1, Ordering::SeqCst);
            self.reset_count.fetch_add(1, Ordering::SeqCst);
        }
        drop((replaced_snapshot, replaced));
        // The generation moves after the install, so a preparation that reads
        // the new generation also reads the new model and errors. A
        // preparation that reads the old generation runs again (spec/20 §5.4).
        self.commit_generation.fetch_add(1, Ordering::SeqCst);
        changed_errors
    }

    /// Installs `model` and its `errors` (see [`ErrorState`]). The caller
    /// holds the update lock, so no other commit stages errors or installs a
    /// model meanwhile. No user code runs between the three steps, and the
    /// replaced model is returned for the caller to drop.
    ///
    /// Returns the committed error map when the effective errors changed, and
    /// the replaced model.
    fn install(
        &self,
        model: M,
        errors: BTreeMap<String, String>,
    ) -> (Option<BTreeMap<String, String>>, M) {
        let generation = self.component.model_generation();
        lock(&self.errors).staged = Some((generation, errors));
        let replaced = self.component.store_model(model);
        let (changed_errors, validity_changed) = {
            let mut state = lock(&self.errors);
            match state.staged.take() {
                Some((_, next)) if next != state.committed => {
                    let validity_changed = next.is_empty() != state.committed.is_empty();
                    state.committed = next;
                    (Some(state.committed.clone()), validity_changed)
                }
                _ => (None, false),
            }
        };
        // R15.2: the model, its dirty state and its errors commit as one
        // write, before the form sends anything. A commit only marks nodes.
        crate::reactive::commit_native(&self.component.core, &["model"]);
        self.natives.commit(&[IS_DIRTY]);
        self.commit_errors(changed_errors.is_some(), validity_changed);
        (changed_errors, replaced)
    }

    /// Commits `errors` when the error map changed, and `is_valid` when the
    /// validity changed (R15.2).
    fn commit_errors(&self, errors_changed: bool, validity_changed: bool) {
        match (errors_changed, validity_changed) {
            (true, true) => self.natives.commit(&[ERRORS, IS_VALID]),
            (true, false) => self.natives.commit(&[ERRORS]),
            _ => {}
        }
    }

    /// Runs `read` on the errors of the model a reader can see now: the
    /// staged errors once their model is installed, else the committed ones.
    /// Only the error mutex is held, and `read` runs no user code.
    fn read_errors<R>(&self, read: impl FnOnce(&BTreeMap<String, String>) -> R) -> R {
        let state = lock(&self.errors);
        match &state.staged {
            Some((generation, staged)) if self.component.model_generation() != *generation => {
                read(staged)
            }
            _ => read(&state.committed),
        }
    }

    fn validation_errors_for(&self, model: &M) -> BTreeMap<String, String> {
        let mut next = BTreeMap::new();
        let field_validators = lock(&self.field_validators)
            .iter()
            .map(|(field, validator)| (field.clone(), Arc::clone(validator)))
            .collect::<Vec<_>>();
        for (field, validator) in field_validators {
            if let Some(error) = validator(model) {
                next.insert(field, error);
            }
        }
        let model_validators = lock(&self.model_validators).clone();
        for validator in model_validators {
            for (field, update) in validator(model) {
                match update {
                    Some(error) => {
                        next.insert(field, error);
                    }
                    None => {
                        next.remove(&field);
                    }
                }
            }
        }
        next
    }

    /// Replaces the errors of the live model. The caller holds the update
    /// lock, so no errors are staged. Returns the new error map when it
    /// changed.
    fn replace_validation_errors(
        &self,
        next: BTreeMap<String, String>,
    ) -> Option<BTreeMap<String, String>> {
        let mut state = lock(&self.errors);
        if state.committed == next {
            None
        } else {
            let changed = next.clone();
            state.committed = next;
            Some(changed)
        }
    }

    /// Sends one `errors_changed` with the committed `errors`, and the same
    /// map on `error_map_changes`, at the same point.
    fn publish_validation_changed(&self, errors: BTreeMap<String, String>) {
        // A disposal whose teardown waits for this thread's publication makes
        // the rest of it inert, as an observer's own disposal does.
        if *lock(&self.disposed) {
            return;
        }
        // R9.8: the component's queued announcements go first.
        flush(&self.component.core);
        // Validation surfaces only on the dedicated errors-changed channel, never
        // on the main message hub. spec/20-form-vm.md §8 enumerates a closed set
        // of hub messages (model + FormReverted); C#/Python/TS/Swift never put
        // validation on the hub. An extra PropertyChanged("is_valid") here would
        // break the FORM-008 reverted-then-model pair.
        self.errors_changed.send(Message::Custom {
            sender_id: self.component.id(),
            sender_name: self.component.name().into(),
            name: "errors_changed".to_string(),
        });
        self.error_map_changes.send(errors);
    }

    /// Publishes the `"model"` hub message of a committed update, unless the
    /// form was disposed meanwhile.
    fn publish_model_changed(&self) {
        if !*lock(&self.disposed) {
            self.component.notify_property_changed("model");
        }
    }

    /// Raises the approve command's eligibility change when an update
    /// `changed` its validity or strict-mode dirty gate (spec/20 §5.2,
    /// ADR-0196). The rule compares the gates, not `can_approve`, so an
    /// approval in flight does not suppress it. A disposed form sends nothing.
    fn publish_eligibility_change(&self, changed: bool) {
        if changed {
            self.raise_approve_can_execute_changed();
        }
    }

    fn raise_approve_can_execute_changed(&self) {
        if *lock(&self.disposed) {
            return;
        }
        // R9.8: the component's queued announcements go first.
        flush(&self.component.core);
        self.approve_can_execute_changed
            .send(can_execute_changed_message(
                self.component.id(),
                &self.component.name(),
            ));
    }
}

impl<M: Clone + PartialEq + Send + 'static> ReadSource for FormVm<M> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        if name == "model" {
            // `model` is the native node of the form's component.
            return self.component.track_read(name);
        }
        self.natives.track_read("FormVm", NATIVES, name)
    }
}

#[derive(Clone)]
/// Immutable builder for [`FormVm`].
pub struct FormVmBuilder<M: Clone + PartialEq + Send + 'static> {
    initial: Option<M>,
    persister: Option<FormPersister<M>>,
    strict: bool,
    hub: MessageHub,
    snapshotter: FormSnapshotter<M>,
    reset_on_approved: Option<FormResetOnApproved<M>>,
    field_validators: BTreeMap<String, FieldValidator<M>>,
    model_validators: Vec<ModelValidator<M>>,
}

impl<M: Clone + PartialEq + Send + 'static> Default for FormVmBuilder<M> {
    fn default() -> Self {
        Self {
            initial: None,
            persister: None,
            strict: false,
            hub: NullMessageHub::hub(),
            snapshotter: Arc::new(|model| model.clone()),
            reset_on_approved: None,
            field_validators: BTreeMap::new(),
            model_validators: Vec::new(),
        }
    }
}

impl<M: Clone + PartialEq + Send + 'static> FormVmBuilder<M> {
    /// Creates an empty builder with clone-based snapshots.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the required initial model.
    pub fn initial(mut self, model: M) -> Self {
        self.initial = Some(model);
        self
    }

    /// Sets the required persistence callback.
    pub fn persister<F>(mut self, persister: F) -> Self
    where
        F: Fn(&M) -> VmxResult<()> + Send + Sync + 'static,
    {
        self.persister = Some(Arc::new(persister));
        self
    }

    /// Requires a dirty model in addition to validity before approval.
    pub fn strict(mut self, strict: bool) -> Self {
        self.strict = strict;
        self
    }

    /// Sets the message hub used by the built form.
    pub fn hub(mut self, hub: MessageHub) -> Self {
        self.hub = hub;
        self
    }

    /// Sets the function used to create independent model snapshots.
    pub fn snapshotter<F>(mut self, snapshotter: F) -> Self
    where
        F: Fn(&M) -> M + Send + Sync + 'static,
    {
        self.snapshotter = Arc::new(snapshotter);
        self
    }

    /// Derives the next pristine model from the captured value after a
    /// successful persist.
    pub fn reset_on_approved<F>(mut self, reset_on_approved: F) -> Self
    where
        F: Fn(&M) -> VmxResult<M> + Send + Sync + 'static,
    {
        self.reset_on_approved = Some(Arc::new(reset_on_approved));
        self
    }

    /// Adds or replaces a named field validator.
    pub fn validator<F>(mut self, field: impl Into<String>, validator: F) -> Self
    where
        F: Fn(&M) -> Option<String> + Send + Sync + 'static,
    {
        self.field_validators
            .insert(field.into(), Arc::new(validator));
        self
    }

    /// Adds a whole-model validator returning field-keyed errors.
    ///
    /// This string-map form can only add or replace errors. It is the
    /// compatibility path for [`FormVmBuilder::clearing_model_validator`]:
    /// every returned entry becomes `Some(error)`.
    pub fn model_validator<F>(self, validator: F) -> Self
    where
        F: Fn(&M) -> BTreeMap<String, String> + Send + Sync + 'static,
    {
        self.clearing_model_validator(move |model| error_updates(validator(model)))
    }

    /// Adds a whole-model validator that can add, replace, or clear field
    /// errors, with the same semantics as
    /// [`FormVm::with_clearing_model_validator`].
    pub fn clearing_model_validator<F>(mut self, validator: F) -> Self
    where
        F: Fn(&M) -> BTreeMap<String, Option<String>> + Send + Sync + 'static,
    {
        self.model_validators.push(Arc::new(validator));
        self
    }

    /// Validates required inputs and builds the form.
    pub fn build(self) -> VmxResult<FormVm<M>> {
        let initial = self
            .initial
            .ok_or_else(|| VmxError::BuilderValidation("initial is required".to_string()))?;
        let persister = self
            .persister
            .ok_or_else(|| VmxError::BuilderValidation("persister is required".to_string()))?;
        let snapshot = (self.snapshotter)(&initial);
        let form = FormVm {
            component: ComponentVm::with_model(
                "FormVm",
                initial,
                self.hub.clone(),
                NullDispatcher::new(),
            ),
            snapshot: Arc::new(Mutex::new(snapshot)),
            persister,
            snapshotter: self.snapshotter,
            reset_on_approved: self.reset_on_approved,
            strict: Arc::new(Mutex::new(self.strict)),
            errors: Arc::new(Mutex::new(ErrorState::new())),
            field_validators: Arc::new(Mutex::new(self.field_validators)),
            model_validators: Arc::new(Mutex::new(self.model_validators)),
            errors_changed: MessageHub::new(),
            approve_errors: MessageHub::new(),
            error_map_changes: ValueStream::hot(BTreeMap::new()),
            approve_error_stream: CommandErrorStream::new(),
            approve_can_execute_changed: MessageHub::new(),
            approve_command: Arc::new(OnceLock::new()),
            deny_command: Arc::new(OnceLock::new()),
            approved_callbacks: Arc::new(Mutex::new(ApprovedRegistry::new())),
            publication: Arc::new(PublicationControl::new()),
            approval_in_flight: Arc::new(AtomicBool::new(false)),
            update_lock: Arc::new(UpdateLock::new()),
            nested: Arc::new(Mutex::new(NestedUpdates::new())),
            commit_generation: Arc::new(AtomicU64::new(0)),
            revalidations: Arc::new(AtomicU64::new(0)),
            reset_count: Arc::new(AtomicU64::new(0)),
            pair_version: Arc::new(AtomicU64::new(0)),
            disposed: Arc::new(Mutex::new(false)),
            hub: self.hub,
            natives: Natives::default(),
        };
        Ok(form.with_initial_validation())
    }
}
