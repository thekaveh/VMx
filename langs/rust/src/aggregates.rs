//! Homogeneous and fixed-arity aggregate view-model families.
//!
//! Spec: `spec/08-aggregate-vm.md`; ADR-0013 and ADR-0094.

use super::{
    begin_membership_transaction, begin_ownership_claim, catch_unwind, finish_with_first_error,
    finish_with_first_failure, has_member_owner, lock, ownership_claim_active, resume_unwind,
    retain_first_error, retain_first_failure, Arc, AssertUnwindSafe, AtomicBool, ComponentCore,
    ConstructionStatus, Dispatcher, FirstFailure, HashSet, LifecycleOperation,
    MembershipDisposeDisposition, MembershipTransactionControl, MessageHub, Mutex, NullDispatcher,
    OnceLock, Ordering, OwnershipClaim, ParentHandle, ParentRegistration, PropertyChangedStream,
    RelayCommand, TreeNode, TreeNodeRef, ViewModelType, VmNode, VmxError, VmxResult,
};
use crate::components::ComponentCommands;

#[derive(Clone)]
/// A homogeneous collection of components with coordinated lifecycle operations.
pub struct AggregateVm<T: VmNode> {
    members: Vec<T>,
}

impl<T: VmNode> AggregateVm<T> {
    /// Creates a new aggregate from the supplied components.
    pub fn new(members: impl IntoIterator<Item = T>) -> Self {
        Self {
            members: members.into_iter().collect(),
        }
    }

    /// Returns a snapshot of the aggregate members.
    pub fn members(&self) -> Vec<T> {
        self.members.clone()
    }

    /// Constructs every aggregate component in order.
    pub fn construct(&self) -> VmxResult<()> {
        for member in &self.members {
            member.construct()?;
        }
        Ok(())
    }

    /// Destructs every aggregate component in order.
    pub fn destruct(&self) -> VmxResult<()> {
        for member in &self.members {
            member.destruct()?;
        }
        Ok(())
    }

    /// Disposes every aggregate component while preserving the first failure.
    pub fn dispose(&self) -> VmxResult<()> {
        let mut first_failure = None;
        for member in &self.members {
            retain_first_failure(&mut first_failure, || member.dispose());
        }
        finish_with_first_failure(first_failure)
    }
}

fn validate_fixed_aggregate_child<T: VmNode>(
    child: &T,
    seen: &mut HashSet<usize>,
    claims: &mut Vec<OwnershipClaim>,
) -> VmxResult<()> {
    if !seen.insert(child.id()) {
        return Err(VmxError::DuplicateChild);
    }
    let claim = begin_ownership_claim(child.id())?;
    if child.parent_handle().is_some()
        || child.parent_id().is_some()
        || has_member_owner(child.id())
    {
        return Err(VmxError::InconsistentParent);
    }
    claims.push(claim);
    Ok(())
}

fn validate_fixed_aggregate_candidate<T: VmNode>(
    child: &T,
    seen: &mut HashSet<usize>,
    owner: &ParentHandle,
    reject_current_owner: bool,
    claims: &mut Vec<OwnershipClaim>,
) -> VmxResult<()> {
    if !seen.insert(child.id()) {
        return Err(VmxError::DuplicateChild);
    }
    // Ancestor-cycle preflight (spec/08 §2, §4): a candidate may be neither
    // the aggregate itself nor any of its ancestors.
    let mut cursor = Some(owner.clone());
    let mut visited = HashSet::new();
    while let Some(parent) = cursor {
        let Some(parent_id) = parent.id() else {
            break;
        };
        if parent_id == child.id() || !visited.insert(parent_id) {
            return Err(VmxError::OwnershipCycle);
        }
        cursor = parent.parent();
    }
    let claim = begin_ownership_claim(child.id())?;
    if reject_current_owner && owner.contains(child.id()) {
        return Err(VmxError::InconsistentParent);
    }
    let result = match child.parent_handle() {
        Some(parent) if !reject_current_owner && parent.same_owner(owner) => Ok(()),
        Some(_) => Err(VmxError::InconsistentParent),
        None if child.parent_id().is_some() => Err(VmxError::InconsistentParent),
        None => Ok(()),
    };
    result?;
    if has_member_owner(child.id()) {
        return Err(VmxError::InconsistentParent);
    }
    claims.push(claim);
    Ok(())
}

/// A fresh candidate that a failed population may dispose.
pub(crate) struct PopulationCandidate {
    id: usize,
    has_owner: Box<dyn Fn() -> bool>,
    dispose: Box<dyn FnOnce()>,
}

impl PopulationCandidate {
    pub(crate) fn new<T: VmNode>(child: &T) -> Self {
        let probe = child.clone();
        let target = child.clone();
        Self {
            id: child.id(),
            has_owner: Box::new(move || has_owner(&probe)),
            // Best-effort: the population's own failure propagates.
            dispose: Box::new(move || {
                let _ = target.dispose();
            }),
        }
    }
}

/// The ownership preflight of one fixed-slot population (spec/08 §2, §4).
///
/// It checks every candidate in slot order and keeps the first refusal. A
/// refused population disposes the fresh lazy-slot candidates that nobody
/// owns (ADR-0224, #1324). An eager slot keeps its existing value, so its
/// value is never a fresh candidate.
struct FixedPopulationPreflight<'a> {
    owner: &'a ParentHandle,
    ids: HashSet<usize>,
    claims: Vec<OwnershipClaim>,
    fresh: Vec<PopulationCandidate>,
    refusal: Option<VmxError>,
}

impl<'a> FixedPopulationPreflight<'a> {
    fn new(owner: &'a ParentHandle) -> Self {
        Self {
            owner,
            ids: HashSet::new(),
            claims: Vec::new(),
            fresh: Vec::new(),
            refusal: None,
        }
    }

    /// Calls one slot's factory, or reads its eager value. A lazy slot's
    /// value is a fresh candidate. When the factory panics, the fresh
    /// candidates of the earlier slots that nobody owns are disposed before
    /// the panic resumes (ADR-0288, #2317).
    fn next<T: VmNode>(&mut self, slot: &AggregateSlot<T>) -> VmxResult<T> {
        match catch_unwind(AssertUnwindSafe(|| slot.next())) {
            Ok(Ok(child)) => {
                if slot.is_lazy() {
                    self.fresh.push(PopulationCandidate::new(&child));
                }
                Ok(child)
            }
            Ok(Err(error)) => {
                dispose_unowned_candidates(self.owner, std::mem::take(&mut self.fresh));
                Err(error)
            }
            Err(payload) => {
                dispose_unowned_candidates(self.owner, std::mem::take(&mut self.fresh));
                resume_unwind(payload)
            }
        }
    }

    fn check<T: VmNode>(&mut self, child: &T, lazy: bool) {
        if self.refusal.is_none() {
            if let Err(error) = validate_fixed_aggregate_candidate(
                child,
                &mut self.ids,
                self.owner,
                lazy,
                &mut self.claims,
            ) {
                self.refusal = Some(error);
            }
        }
    }

    /// Returns the admitted identities and the held claims, or disposes the
    /// unowned fresh candidates and returns the refusal.
    fn finish(self) -> VmxResult<(HashSet<usize>, Vec<OwnershipClaim>)> {
        let Some(refusal) = self.refusal else {
            return Ok((self.ids, self.claims));
        };
        // Release this population's own claims first, so that the cleanup
        // reads only the claims of other transactions.
        drop(self.claims);
        dispose_unowned_candidates(self.owner, self.fresh);
        Err(refusal)
    }
}

/// Disposes the candidates of a refused population that nobody owns
/// (spec/08 §2, ADR-0224). A candidate that has a parent, that another
/// component registered as its member (ADR-0407), that another ownership
/// transaction holds, or that is an owner on the ancestor chain of `owner`
/// belongs to someone else and is skipped. Each canonical identity is disposed
/// once.
///
/// The cleanup is best-effort. Its checks take no lock across the disposal,
/// so another thread that starts to claim a candidate after the checks can
/// still lose it to this cleanup. A factory's fresh output is normally
/// reachable only by the refused population, so the window is narrow.
pub(crate) fn dispose_unowned_candidates(
    owner: &ParentHandle,
    candidates: Vec<PopulationCandidate>,
) {
    let mut seen = HashSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.id)
            || (candidate.has_owner)()
            || owns_on_chain(owner, candidate.id)
        {
            continue;
        }
        (candidate.dispose)();
    }
}

/// Whether `vm` has a parent or a member owner, or an ownership transaction
/// holds it.
pub(crate) fn has_owner<T: VmNode>(vm: &T) -> bool {
    vm.parent_handle().is_some()
        || vm.parent_id().is_some()
        || ownership_claim_active(vm.id())
        || has_member_owner(vm.id())
}

fn owns_on_chain(owner: &ParentHandle, candidate_id: usize) -> bool {
    let mut cursor = Some(owner.clone());
    let mut visited = HashSet::new();
    while let Some(parent) = cursor {
        let Some(parent_id) = parent.id() else {
            return false;
        };
        if parent_id == candidate_id {
            return true;
        }
        if !visited.insert(parent_id) {
            return false;
        }
        cursor = parent.parent();
    }
    false
}

type AggregateFactory<T> = Arc<dyn Fn() -> T + Send + Sync>;

#[derive(Clone)]
struct AggregateSlot<T: VmNode> {
    factory: Option<AggregateFactory<T>>,
    value: Arc<Mutex<Option<T>>>,
}

impl<T: VmNode> AggregateSlot<T> {
    fn eager(value: T) -> Self {
        Self {
            factory: None,
            value: Arc::new(Mutex::new(Some(value))),
        }
    }

    fn lazy(factory: AggregateFactory<T>) -> Self {
        Self {
            factory: Some(factory),
            value: Arc::new(Mutex::new(None)),
        }
    }

    fn value(&self) -> Option<T> {
        lock(&self.value).clone()
    }

    fn is_lazy(&self) -> bool {
        self.factory.is_some()
    }

    fn next(&self) -> VmxResult<T> {
        self.factory
            .as_ref()
            .map(|factory| factory())
            .or_else(|| self.value())
            .ok_or_else(|| VmxError::InvalidArgument("aggregate slot is empty".to_string()))
    }

    fn replace(&self, value: T) -> Option<T> {
        lock(&self.value).replace(value)
    }
}

#[derive(Clone)]
struct FixedAggregateOwnership {
    registration: ParentRegistration,
    child_ids: Arc<Mutex<HashSet<usize>>>,
    transaction_active: Arc<AtomicBool>,
    transaction_control: Arc<MembershipTransactionControl>,
    transaction_gate: Arc<Mutex<()>>,
    dispose_requested: Arc<AtomicBool>,
}

/// A [`FixedAggregateOwnership`] that holds the parent registration weakly,
/// so a stored command does not keep a dropped aggregate registered as its
/// children's parent (#1483).
struct WeakFixedAggregateOwnership {
    handle: ParentHandle,
    child_ids: Arc<Mutex<HashSet<usize>>>,
    transaction_active: Arc<AtomicBool>,
    transaction_control: Arc<MembershipTransactionControl>,
    transaction_gate: Arc<Mutex<()>>,
    dispose_requested: Arc<AtomicBool>,
}

impl WeakFixedAggregateOwnership {
    fn upgrade(&self) -> Option<FixedAggregateOwnership> {
        Some(FixedAggregateOwnership {
            registration: self.handle.registration()?,
            child_ids: Arc::clone(&self.child_ids),
            transaction_active: Arc::clone(&self.transaction_active),
            transaction_control: Arc::clone(&self.transaction_control),
            transaction_gate: Arc::clone(&self.transaction_gate),
            dispose_requested: Arc::clone(&self.dispose_requested),
        })
    }
}

impl FixedAggregateOwnership {
    fn handle(&self) -> ParentHandle {
        self.registration.handle()
    }

    fn downgrade(&self) -> WeakFixedAggregateOwnership {
        WeakFixedAggregateOwnership {
            handle: self.handle(),
            child_ids: Arc::clone(&self.child_ids),
            transaction_active: Arc::clone(&self.transaction_active),
            transaction_control: Arc::clone(&self.transaction_control),
            transaction_gate: Arc::clone(&self.transaction_gate),
            dispose_requested: Arc::clone(&self.dispose_requested),
        }
    }

    fn replace_ids(&self, ids: HashSet<usize>) {
        *lock(&self.child_ids) = ids;
    }

    fn begin_transaction(&self) -> VmxResult<super::MembershipTransactionGuard> {
        let _gate = lock(&self.transaction_gate);
        if self.dispose_requested.load(Ordering::Acquire) {
            return Err(VmxError::Disposed);
        }
        begin_membership_transaction(&self.transaction_active, &self.transaction_control)
    }

    fn with_transaction<T>(&self, action: impl FnOnce() -> VmxResult<T>) -> VmxResult<T> {
        let transaction = self.begin_transaction()?;
        let result = action();
        let finish_result = transaction.finish();
        match result {
            Err(error) => Err(error),
            Ok(value) => finish_result.map(|()| value),
        }
    }

    fn begin_dispose(&self, deferred: impl FnOnce() -> VmxResult<()> + Send + 'static) -> bool {
        let mut deferred = Some(deferred);
        loop {
            let gate = lock(&self.transaction_gate);
            match self.transaction_control.dispose_disposition() {
                MembershipDisposeDisposition::Owned
                | MembershipDisposeDisposition::PublishingThread => {
                    self.transaction_control
                        .defer_dispose(deferred.take().expect("deferred disposal is available"));
                    return false;
                }
                MembershipDisposeDisposition::Foreign => {
                    drop(gate);
                    let action = deferred.take().expect("deferred disposal is available");
                    match self
                        .transaction_control
                        .wait_until_inactive_or_defer(action)
                    {
                        Some(action) => deferred = Some(action),
                        None => return false,
                    }
                }
                MembershipDisposeDisposition::Inactive => {
                    return !self.dispose_requested.swap(true, Ordering::AcqRel);
                }
            }
        }
    }
}

fn fixed_aggregate_parent<D: Dispatcher>(
    core: &ComponentCore<D>,
    child_ids: HashSet<usize>,
) -> FixedAggregateOwnership {
    let child_ids = Arc::new(Mutex::new(child_ids));
    let registration = ParentRegistration::new(
        core.id(),
        {
            // Weak: a deferred reconstruct holds the ownership, and a strong
            // core here would keep the aggregate alive through it (#750).
            let core = core.downgrade();
            move || core.upgrade().and_then(|core| core.parent_handle())
        },
        {
            let child_ids = Arc::clone(&child_ids);
            move |child_id| lock(&child_ids).contains(&child_id)
        },
        move |_child_id, _owner_handle| Err(VmxError::InconsistentParent),
    );
    FixedAggregateOwnership {
        registration,
        child_ids,
        transaction_active: Arc::new(AtomicBool::new(false)),
        transaction_control: Arc::new(MembershipTransactionControl::new()),
        transaction_gate: Arc::new(Mutex::new(())),
        dispose_requested: Arc::new(AtomicBool::new(false)),
    }
}

fn attach_fixed_aggregate_child<T: VmNode>(child: &T, parent: &ParentHandle) {
    child.set_parent_handle(Some(parent.clone()));
}

fn dispose_fixed_aggregate_child<T: VmNode>(child: &T, first: &mut Option<FirstFailure>) {
    retain_first_failure(first, || child.dispose());
    child.set_parent_handle(None);
}

/// One component's disposal in a fixed aggregate's child cascade.
type FixedChildDisposal = Box<dyn FnOnce(&mut Option<FirstFailure>) + Send>;

fn fixed_child_disposal<T: VmNode>(child: Option<T>) -> Option<FixedChildDisposal> {
    child.map(|child| {
        Box::new(move |first: &mut Option<FirstFailure>| {
            dispose_fixed_aggregate_child(&child, first);
        }) as FixedChildDisposal
    })
}

/// Disposes the components in order and then the aggregate, with the
/// components at the aggregate's admitted-hook boundary (LIFE-015).
fn dispose_fixed_aggregate<D: Dispatcher>(
    core: &ComponentCore<D>,
    ownership: &FixedAggregateOwnership,
    commands: &Arc<OnceLock<ComponentCommands>>,
    children: impl IntoIterator<Item = Option<FixedChildDisposal>>,
) -> VmxResult<()> {
    core.abandon_child_settle();
    let children: Vec<_> = children.into_iter().flatten().collect();
    let child_ids = Arc::clone(&ownership.child_ids);
    let commands = Arc::clone(commands);
    core.dispose_container_then(
        Box::new(move || {
            let mut first_failure = None;
            for dispose in children {
                dispose(&mut first_failure);
            }
            *lock(&child_ids) = HashSet::new();
            first_failure
        }),
        move || {
            if let Some(commands) = commands.get() {
                commands.dispose();
            }
        },
    )
}

fn replace_fixed_aggregate_child<T: VmNode, D: Dispatcher>(
    slot: &AggregateSlot<T>,
    next: T,
    parent: &ParentHandle,
    ownership: &FixedAggregateOwnership,
    core: &ComponentCore<D>,
    first_error: &mut Option<VmxError>,
) -> bool {
    if let Some(previous) = slot.value() {
        retain_first_error(first_error, previous.dispose());
    }
    if ownership.transaction_control.has_deferred_dispose()
        || core.status() == ConstructionStatus::Disposed
    {
        retain_first_error(first_error, next.dispose());
        return false;
    }
    if let Some(previous) = slot.replace(next.clone()) {
        previous.set_parent_handle(None);
    }
    attach_fixed_aggregate_child(&next, parent);
    true
}

/// Generates the null-dispatcher constructors and the inherent impl of one
/// fixed-arity aggregate (ADR-0295). Each slot tuple is: the type parameter,
/// the field (also the deprecated alias), the accessor, the property-change
/// name and the slot number for the docs. The structs, builders, `VmNode`,
/// `TreeNode` and baseline impls come from their own code and macros.
macro_rules! define_fixed_aggregate {
    (
        $name:ident,
        $builder:ident,
        $expect:literal,
        $(($T:ident, $field:ident, $accessor:ident, $property:literal, $n:literal)),+
    ) => {
        impl<$($T: VmNode,)+> $name<$($T,)+ NullDispatcher> {
            /// Creates an immutable builder for this aggregate arity.
            pub fn builder() -> $builder<$($T,)+ NullDispatcher> {
                $builder::default()
            }

            /// Creates a new aggregate from the supplied components.
            #[allow(clippy::too_many_arguments)]
            pub fn new(name: impl Into<String>, $($field: $T),+) -> Self {
                Self::try_new(name, $($field),+).expect($expect)
            }

            /// Tries to create an aggregate and returns ownership-validation failures.
            #[allow(clippy::too_many_arguments)]
            pub fn try_new(name: impl Into<String>, $($field: $T),+) -> VmxResult<Self> {
                Self::try_with_services(
                    name,
                    MessageHub::new(),
                    NullDispatcher::new(),
                    $($field),+
                )
            }
        }

        impl<$($T: VmNode,)+ D: Dispatcher> $name<$($T,)+ D> {
            /// Creates an aggregate with explicit hub and dispatcher services.
            #[allow(clippy::too_many_arguments)]
            pub fn with_services(
                name: impl Into<String>,
                hub: MessageHub,
                dispatcher: D,
                $($field: $T),+
            ) -> Self {
                Self::try_with_services(name, hub, dispatcher, $($field),+).expect($expect)
            }

            /// Tries to create an aggregate with explicit services and ownership validation.
            #[allow(clippy::too_many_arguments)]
            pub fn try_with_services(
                name: impl Into<String>,
                hub: MessageHub,
                dispatcher: D,
                $($field: $T),+
            ) -> VmxResult<Self> {
                let mut ids = HashSet::new();
                let mut claims = Vec::new();
                $(validate_fixed_aggregate_child(&$field, &mut ids, &mut claims)?;)+
                let core = ComponentCore::new(stringify!($name), name, hub, dispatcher);
                let ownership = fixed_aggregate_parent(&core, ids);
                let parent = ownership.handle();
                $(attach_fixed_aggregate_child(&$field, &parent);)+
                let aggregate = Self {
                    core,
                    commands: Arc::new(OnceLock::new()),
                    ownership,
                    $($field: AggregateSlot::eager($field),)+
                };
                aggregate.set_cascade();
                Ok(aggregate)
            }

            #[allow(clippy::too_many_arguments)]
            fn from_factories(
                name: impl Into<String>,
                hint: Option<String>,
                hub: MessageHub,
                dispatcher: D,
                $($field: AggregateFactory<$T>),+
            ) -> Self {
                let core = ComponentCore::new(stringify!($name), name, hub, dispatcher);
                if let Some(hint) = hint {
                    core.set_hint(hint);
                }
                let aggregate = Self {
                    ownership: fixed_aggregate_parent(&core, HashSet::new()),
                    core,
                    commands: Arc::new(OnceLock::new()),
                    $($field: AggregateSlot::lazy($field),)+
                };
                aggregate.set_cascade();
                aggregate
            }

            /// Makes the filled slots, held weakly, the container part of the
            /// activation cascade (R4.1 step 2).
            fn set_cascade(&self) {
                $(let $field = Arc::downgrade(&self.$field.value);)+
                crate::reactive::set_container_part(&self.core, move || {
                    $(
                        let child = $field.upgrade().and_then(|slot| lock(&slot).clone());
                        if let Some(child) = child {
                            crate::reactive::activate_child(&child);
                        }
                    )+
                });
            }

            $(
                #[doc = concat!("Returns aggregate component ", $n, ".")]
                pub fn $accessor(&self) -> Option<$T> {
                    crate::reactive::track_native(&self.core, $property);
                    self.$field.value()
                }
            )+

            // Deprecated aliases; #1607 removes this block.
            $(
                #[doc = concat!("Returns aggregate component ", $n, ".")]
                pub fn $field(&self) -> Option<$T> {
                    self.$accessor()
                }
            )+

            /// Returns the aggregate's stable identity.
            pub fn id(&self) -> usize {
                self.core.id()
            }

            /// Returns the aggregate's local property-change stream.
            pub fn property_changed(&self) -> PropertyChangedStream {
                self.core.property_changed_stream()
            }

            /// Returns the aggregate message hub.
            pub fn hub(&self) -> MessageHub {
                self.core.hub()
            }

            /// Publishes one named aggregate property change.
            pub fn notify_property_changed(
                &self,
                property_name: impl Into<::std::borrow::Cow<'static, str>>,
            ) {
                self.core.notify_property_changed(property_name);
            }

            /// Constructs every aggregate component in order.
            /// A slot factory that panics fails the population (ADR-0288).
            pub fn construct(&self) -> VmxResult<()> {
                self.core.transition_with(LifecycleOperation::Construct, || {
                    self.ownership.with_transaction(|| {
                        let parent = self.ownership.handle();
                        let mut preflight = FixedPopulationPreflight::new(&parent);
                        $(let $field = preflight.next(&self.$field)?;)+
                        $(preflight.check(&$field, self.$field.is_lazy());)+
                        let (ids, claims) = preflight.finish()?;
                        let mut first_error = None;
                        let mut replacement_committed = true;
                        $(
                            if self.$field.is_lazy() {
                                replacement_committed &= replace_fixed_aggregate_child(
                                    &self.$field,
                                    $field.clone(),
                                    &parent,
                                    &self.ownership,
                                    &self.core,
                                    &mut first_error,
                                );
                            }
                        )+
                        drop(claims);
                        if !replacement_committed {
                            if first_error == Some(VmxError::Disposed) {
                                return Ok(());
                            }
                            return finish_with_first_error(first_error);
                        }
                        self.ownership.replace_ids(ids);
                        // R4.2 (c): the slots populated in an activated aggregate.
                        $(
                            if self.$field.is_lazy() {
                                crate::reactive::activate_added(&self.core, &$field);
                            }
                        )+
                        // R15.2: the replaced slots commit as one write
                        // before their first announcement. The names are
                        // collected only with native tracking on.
                        let replaced: Vec<&'static str> = if crate::reactive::native_tracking_enabled() {
                            [$((self.$field.is_lazy(), $property)),+]
                                .into_iter()
                                .filter_map(|(lazy, name)| lazy.then_some(name))
                                .collect()
                        } else {
                            Vec::new()
                        };
                        crate::reactive::publication(&self.core, &replaced, || {
                            $(self.core.notify_property_changed($property);)+
                        });
                        finish_with_first_error(first_error)?;
                        $(
                            self.core
                                .transition_or_join_child(&$field, LifecycleOperation::Construct)?;
                        )+
                        Ok(())
                    })
                })
            }

            /// Destructs every aggregate component in order.
            pub fn destruct(&self) -> VmxResult<()> {
                self.core.transition_with(LifecycleOperation::Destruct, || {
                    $(
                        if let Some($field) = self.$accessor() {
                            self.core
                                .transition_child(&$field, LifecycleOperation::Destruct)?;
                        }
                    )+
                    Ok(())
                })
            }

            /// Disposes every aggregate component while preserving the first failure.
            pub fn dispose(&self) -> VmxResult<()> {
                crate::reactive::lifecycle("dispose()", || self.dispose_now())
            }

            fn dispose_now(&self) -> VmxResult<()> {
                self.core.start_reactive_disposal();
                let deferred = self.clone();
                if !self.ownership.begin_dispose(move || deferred.dispose()) {
                    return Ok(());
                }
                dispose_fixed_aggregate(
                    &self.core,
                    &self.ownership,
                    &self.commands,
                    [$(fixed_child_disposal(self.$accessor())),+],
                )
            }

            /// Returns the aggregate lifecycle status.
            pub fn status(&self) -> ConstructionStatus {
                self.core.status()
            }
        }
    };
}

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm1<T1: VmNode, D: Dispatcher = NullDispatcher> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
}

define_fixed_aggregate!(
    AggregateVm1,
    AggregateVm1Builder,
    "aggregate component must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1")
);

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm1Builder<T1: VmNode, D: Dispatcher = NullDispatcher> {
    name: Option<String>,
    hint: Option<String>,
    hub: Option<MessageHub>,
    dispatcher: Option<D>,
    factory1: Option<AggregateFactory<T1>>,
}

impl<T1: VmNode> Default for AggregateVm1Builder<T1, NullDispatcher> {
    fn default() -> Self {
        Self {
            name: None,
            hint: Some(String::new()),
            hub: None,
            dispatcher: None,
            factory1: None,
        }
    }
}

impl<T1: VmNode, D: Dispatcher> AggregateVm1Builder<T1, D> {
    /// Sets the aggregate name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the aggregate hint.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Sets the message hub and dispatcher services. Any [`Dispatcher`] is
    /// accepted, and the built aggregate keeps its type.
    pub fn services<D2: Dispatcher>(
        self,
        hub: MessageHub,
        dispatcher: D2,
    ) -> AggregateVm1Builder<T1, D2> {
        AggregateVm1Builder {
            name: self.name,
            hint: self.hint,
            hub: Some(hub),
            dispatcher: Some(dispatcher),
            factory1: self.factory1,
        }
    }

    /// Sets the construction factory for aggregate component 1.
    pub fn component_1<F>(mut self, factory: F) -> Self
    where
        F: Fn() -> T1 + Send + Sync + 'static,
    {
        self.factory1 = Some(Arc::new(factory));
        self
    }

    /// Validates required fields and builds the aggregate.
    pub fn build(self) -> VmxResult<AggregateVm1<T1, D>> {
        let name = self
            .name
            .ok_or_else(|| VmxError::BuilderValidation("name is required".to_string()))?;
        let hub = self
            .hub
            .ok_or_else(|| VmxError::BuilderValidation("hub is required".to_string()))?;
        let dispatcher = self
            .dispatcher
            .ok_or_else(|| VmxError::BuilderValidation("dispatcher is required".to_string()))?;
        let factory1 = self
            .factory1
            .ok_or_else(|| VmxError::BuilderValidation("component_1 is required".to_string()))?;
        Ok(AggregateVm1::from_factories(
            name, self.hint, hub, dispatcher, factory1,
        ))
    }
}

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm2<T1: VmNode, T2: VmNode, D: Dispatcher = NullDispatcher> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
    component2: AggregateSlot<T2>,
}

define_fixed_aggregate!(
    AggregateVm2,
    AggregateVm2Builder,
    "aggregate components must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1"),
    (T2, component2, component_2, "component_2", "2")
);

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm3<T1: VmNode, T2: VmNode, T3: VmNode, D: Dispatcher = NullDispatcher> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
    component2: AggregateSlot<T2>,
    component3: AggregateSlot<T3>,
}

define_fixed_aggregate!(
    AggregateVm3,
    AggregateVm3Builder,
    "aggregate components must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1"),
    (T2, component2, component_2, "component_2", "2"),
    (T3, component3, component_3, "component_3", "3")
);

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm4<
    T1: VmNode,
    T2: VmNode,
    T3: VmNode,
    T4: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
    component2: AggregateSlot<T2>,
    component3: AggregateSlot<T3>,
    component4: AggregateSlot<T4>,
}

define_fixed_aggregate!(
    AggregateVm4,
    AggregateVm4Builder,
    "aggregate components must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1"),
    (T2, component2, component_2, "component_2", "2"),
    (T3, component3, component_3, "component_3", "3"),
    (T4, component4, component_4, "component_4", "4")
);

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm5<
    T1: VmNode,
    T2: VmNode,
    T3: VmNode,
    T4: VmNode,
    T5: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
    component2: AggregateSlot<T2>,
    component3: AggregateSlot<T3>,
    component4: AggregateSlot<T4>,
    component5: AggregateSlot<T5>,
}

define_fixed_aggregate!(
    AggregateVm5,
    AggregateVm5Builder,
    "aggregate components must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1"),
    (T2, component2, component_2, "component_2", "2"),
    (T3, component3, component_3, "component_3", "3"),
    (T4, component4, component_4, "component_4", "4"),
    (T5, component5, component_5, "component_5", "5")
);

#[derive(Clone)]
/// A fixed-arity aggregate with typed component slots and coordinated lifecycle.
pub struct AggregateVm6<
    T1: VmNode,
    T2: VmNode,
    T3: VmNode,
    T4: VmNode,
    T5: VmNode,
    T6: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    core: ComponentCore<D>,
    commands: Arc<OnceLock<ComponentCommands>>,
    ownership: FixedAggregateOwnership,
    component1: AggregateSlot<T1>,
    component2: AggregateSlot<T2>,
    component3: AggregateSlot<T3>,
    component4: AggregateSlot<T4>,
    component5: AggregateSlot<T5>,
    component6: AggregateSlot<T6>,
}

define_fixed_aggregate!(
    AggregateVm6,
    AggregateVm6Builder,
    "aggregate components must be unowned and identity-unique",
    (T1, component1, component_1, "component_1", "1"),
    (T2, component2, component_2, "component_2", "2"),
    (T3, component3, component_3, "component_3", "3"),
    (T4, component4, component_4, "component_4", "4"),
    (T5, component5, component_5, "component_5", "5"),
    (T6, component6, component_6, "component_6", "6")
);

macro_rules! impl_fixed_aggregate_vm_node {
    ($name:ident, $($component:ident),+) => {
        impl<$($component: VmNode,)+ D: Dispatcher> VmNode
            for $name<$($component,)+ D>
        {
            fn id(&self) -> usize { self.core.id() }
            fn construct(&self) -> VmxResult<()> { $name::construct(self) }
            fn destruct(&self) -> VmxResult<()> { $name::destruct(self) }
            fn dispose(&self) -> VmxResult<()> { $name::dispose(self) }
            fn status(&self) -> ConstructionStatus { $name::status(self) }
            fn set_parent_id(&self, parent_id: Option<usize>) {
                self.core.set_parent_id(parent_id);
            }
            fn parent_id(&self) -> Option<usize> { self.core.parent_id() }
            fn set_parent_handle(&self, parent: Option<ParentHandle>) {
                self.core.set_parent_handle(parent);
            }
            fn parent_handle(&self) -> Option<ParentHandle> { self.core.parent_handle() }
            fn set_current_flag(&self, is_current: bool) {
                self.core.set_current_flag(is_current);
            }

            fn commit_current_flag(&self, is_current: bool) -> bool {
                self.core.commit_current_flag(is_current)
            }

            fn publish_current_flag(&self, _is_current: bool) {
                self.core.publish_current_flag();
            }
            fn when_lifecycle_settled(&self, callback: crate::LifecycleSettleCallback) -> bool {
                self.core.when_settled(callback)
            }

            fn background_failure_stream(&self) -> Option<crate::LifecycleErrorStream> {
                Some(self.core.background_errors())
            }

            fn is_current(&self) -> bool { self.core.is_selected() }

            fn disposal_started(&self) -> bool { self.core.disposal_started() }

            fn activate_registered_state(&self) {
                crate::reactive::activate_core(&self.core);
            }
        }

        impl<$($component: VmNode,)+ D: Dispatcher> PartialEq
            for $name<$($component,)+ D>
        {
            fn eq(&self, other: &Self) -> bool { self.core.id() == other.core.id() }
        }

        impl<$($component: VmNode,)+ D: Dispatcher> Eq for $name<$($component,)+ D> {}
    };
}

impl_fixed_aggregate_vm_node!(AggregateVm3, T1, T2, T3);
impl_fixed_aggregate_vm_node!(AggregateVm4, T1, T2, T3, T4);
impl_fixed_aggregate_vm_node!(AggregateVm5, T1, T2, T3, T4, T5);
impl_fixed_aggregate_vm_node!(AggregateVm1, T1);
impl_fixed_aggregate_vm_node!(AggregateVm2, T1, T2);
impl_fixed_aggregate_vm_node!(AggregateVm6, T1, T2, T3, T4, T5, T6);

/// Lists an aggregate's present components in `component_1`,
/// `component_2`, … order for the tree walks (spec/13 §2).
macro_rules! impl_fixed_aggregate_tree_node {
    ($name:ident, $(($component:ident, $accessor:ident)),+) => {
        impl<$($component: TreeNode,)+ D: Dispatcher> TreeNode for $name<$($component,)+ D> {
            fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
                let mut children = Vec::new();
                $(children.extend(self.$accessor().map(TreeNodeRef::new));)+
                Ok(children)
            }
        }
    };
}

impl_fixed_aggregate_tree_node!(AggregateVm1, (T1, component_1));
impl_fixed_aggregate_tree_node!(AggregateVm2, (T1, component_1), (T2, component_2));
impl_fixed_aggregate_tree_node!(
    AggregateVm3,
    (T1, component_1),
    (T2, component_2),
    (T3, component_3)
);
impl_fixed_aggregate_tree_node!(
    AggregateVm4,
    (T1, component_1),
    (T2, component_2),
    (T3, component_3),
    (T4, component_4)
);
impl_fixed_aggregate_tree_node!(
    AggregateVm5,
    (T1, component_1),
    (T2, component_2),
    (T3, component_3),
    (T4, component_4),
    (T5, component_5)
);
impl_fixed_aggregate_tree_node!(
    AggregateVm6,
    (T1, component_1),
    (T2, component_2),
    (T3, component_3),
    (T4, component_4),
    (T5, component_5),
    (T6, component_6)
);

macro_rules! define_aggregate_builder {
    ($builder:ident, $aggregate:ident, $(($component:ident, $factory:ident, $setter:ident)),+) => {
        #[derive(Clone)]
        /// An immutable builder for a fixed-arity aggregate.
        pub struct $builder<$($component: VmNode,)+ D: Dispatcher = NullDispatcher> {
            name: Option<String>,
            hint: Option<String>,
            hub: Option<MessageHub>,
            dispatcher: Option<D>,
            $($factory: Option<AggregateFactory<$component>>,)+
        }

        impl<$($component: VmNode,)+> Default
            for $builder<$($component,)+ NullDispatcher>
        {
            fn default() -> Self {
                Self {
                    name: None,
                    hint: Some(String::new()),
                    hub: None,
                    dispatcher: None,
                    $($factory: None,)+
                }
            }
        }

        impl<$($component: VmNode,)+ D: Dispatcher> $builder<$($component,)+ D> {
            /// Sets the aggregate name.
            pub fn name(mut self, name: impl Into<String>) -> Self {
                self.name = Some(name.into());
                self
            }

            /// Sets the aggregate hint.
            pub fn hint(mut self, hint: impl Into<String>) -> Self {
                self.hint = Some(hint.into());
                self
            }

            /// Sets the message hub and dispatcher services. Any [`Dispatcher`]
            /// is accepted, and the built aggregate keeps its type.
            pub fn services<D2: Dispatcher>(
                self,
                hub: MessageHub,
                dispatcher: D2,
            ) -> $builder<$($component,)+ D2> {
                $builder {
                    name: self.name,
                    hint: self.hint,
                    hub: Some(hub),
                    dispatcher: Some(dispatcher),
                    $($factory: self.$factory,)+
                }
            }

            $(
                /// Sets one required aggregate component factory.
                pub fn $setter<F>(mut self, factory: F) -> Self
                where
                    F: Fn() -> $component + Send + Sync + 'static,
                {
                    self.$factory = Some(Arc::new(factory));
                    self
                }
            )+

            /// Validates required fields and builds the aggregate.
            pub fn build(self) -> VmxResult<$aggregate<$($component,)+ D>> {
                let name = self.name.ok_or_else(|| {
                    VmxError::BuilderValidation("name is required".to_string())
                })?;
                let hub = self.hub.ok_or_else(|| {
                    VmxError::BuilderValidation("hub is required".to_string())
                })?;
                let dispatcher = self.dispatcher.ok_or_else(|| {
                    VmxError::BuilderValidation("dispatcher is required".to_string())
                })?;
                $(
                    let $factory = self.$factory.ok_or_else(|| {
                        VmxError::BuilderValidation(
                            concat!(stringify!($setter), " is required").to_string(),
                        )
                    })?;
                )+
                Ok($aggregate::from_factories(
                    name,
                    self.hint,
                    hub,
                    dispatcher,
                    $($factory,)+
                ))
            }
        }
    };
}

define_aggregate_builder!(
    AggregateVm2Builder,
    AggregateVm2,
    (T1, factory1, component_1),
    (T2, factory2, component_2)
);
define_aggregate_builder!(
    AggregateVm3Builder,
    AggregateVm3,
    (T1, factory1, component_1),
    (T2, factory2, component_2),
    (T3, factory3, component_3)
);
define_aggregate_builder!(
    AggregateVm4Builder,
    AggregateVm4,
    (T1, factory1, component_1),
    (T2, factory2, component_2),
    (T3, factory3, component_3),
    (T4, factory4, component_4)
);
define_aggregate_builder!(
    AggregateVm5Builder,
    AggregateVm5,
    (T1, factory1, component_1),
    (T2, factory2, component_2),
    (T3, factory3, component_3),
    (T4, factory4, component_4),
    (T5, factory5, component_5)
);
define_aggregate_builder!(
    AggregateVm6Builder,
    AggregateVm6,
    (T1, factory1, component_1),
    (T2, factory2, component_2),
    (T3, factory3, component_3),
    (T4, factory4, component_4),
    (T5, factory5, component_5),
    (T6, factory6, component_6)
);

macro_rules! impl_fixed_aggregate_baseline {
    ($name:ident, $(($component:ident, $slot:ident)),+) => {
        impl<$($component: VmNode,)+ D: Dispatcher> $name<$($component,)+ D> {
            fn baseline_commands(&self) -> ComponentCommands {
                self.commands
                    .get_or_init(|| {
                        // The command runs the full `reconstruct()` (spec/05
                        // §5, spec/08 §4): factories re-run and replaced
                        // children are disposed. The command table and the
                        // ownership registration are held weakly, so the
                        // stored command can keep neither its aggregate alive
                        // nor that aggregate registered as its children's
                        // parent. Its predicate checks the same handles, so a
                        // command that outlives its aggregate is disabled
                        // (#1483).
                        let core = self.core.clone();
                        let commands = Arc::downgrade(&self.commands);
                        let ownership = self.ownership.downgrade();
                        let alive = {
                            let commands = commands.clone();
                            let parent = ownership.handle.clone();
                            move || commands.strong_count() > 0 && parent.is_alive()
                        };
                        $(let $slot = self.$slot.clone();)+
                        ComponentCommands::with_liveness(&self.core, alive, move || {
                            let (Some(commands), Some(ownership)) =
                                (commands.upgrade(), ownership.upgrade())
                            else {
                                return Ok(());
                            };
                            let aggregate = $name {
                                core: core.clone(),
                                commands,
                                ownership,
                                $($slot: $slot.clone(),)+
                            };
                            aggregate.reconstruct()
                        })
                    })
                    .clone()
            }

            /// Registers `member` for depth-first disposal (spec/02 §7.1, ADR-0162).
            ///
            /// `dispose()` disposes this aggregate's children first and then the
            /// registered members in registration order, all before the aggregate
            /// publishes `Disposed` (ADR-0179). When a construct or destruct hook of
            /// the aggregate runs on another thread, the aggregate publishes `Disposed`
            /// first and disposes its children and then its members after that hook
            /// returns (spec/02 §2.4, LIFE-015). A member is not a child: registration
            /// sets no parent link, adds no selection state, and does not construct
            /// it. Clones of the aggregate share the registrations, and the aggregate
            /// keeps a clone of `member` until it is disposed, so a member must not
            /// hold the aggregate (#750). An aggregate dropped without `dispose()`
            /// frees its members: another owner can take them.
            ///
            /// A member registered once the aggregate's disposal began is disposed now,
            /// and its disposal result is returned. Registering a member twice keeps
            /// one registration.
            ///
            /// # Errors
            ///
            /// [`VmxError::OwnershipCycle`] when `member` is this aggregate (the same
            /// identity) or an owner above it, reached through container parents,
            /// hierarchy parents and member owners;
            /// [`VmxError::InconsistentParent`] when `member` has a container
            /// parent or another view model registered it (ADR-0403);
            /// [`VmxError::OwnershipTransactionInProgress`] when another ownership
            /// transaction holds `member`; the error of disposing a late member.
            pub fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
                self.core.own_member(member)
            }

            /// Registers an owned cleanup action with the aggregate.
            pub fn own<F: FnOnce() + Send + 'static>(&self, cleanup: F) {
                self.core.own(cleanup);
            }

            /// The handle of this aggregate's registered reactive state (#2126).
            pub(crate) fn reactive(&self) -> crate::reactive::Reactive<D> {
                crate::reactive::Reactive::new::<Self>(&self.core)
            }

            /// Returns the aggregate name.
            pub fn name(&self) -> String {
                self.core.name()
            }

            /// Returns the hot error stream for this container's deferred lifecycle
            /// failures. It carries every child failure that rolls the container back
            /// once its walk waits on a child still in flight (a background child, or
            /// one another thread is transitioning), whether the failure settles
            /// before or after `construct`/`destruct` returns. It also carries the
            /// container's own construct failure in a deferred reconstruct. A walk
            /// that never waits returns its failure to the caller as an `Err`.
            pub fn background_errors(&self) -> crate::LifecycleErrorStream {
                self.core.background_errors()
            }

            /// Returns the canonical aggregate family discriminator.
            pub fn view_model_type(&self) -> ViewModelType {
                ViewModelType::Aggregate
            }

            /// Returns the aggregate hint.
            pub fn hint(&self) -> String {
                self.core.hint()
            }

            /// Destructs and then constructs the aggregate.
            pub fn reconstruct(&self) -> VmxResult<()> {
                self.core.admit_reconstruct()?;
                self.destruct()?;
                // The deferred construct holds the core and the command
                // table weakly, so it cannot keep the aggregate alive (#750).
                // `construct` never reads the command table, so a table
                // already dropped while a command handle still keeps the
                // core alive is replaced by an empty one: the reconstruct
                // completes as long as the core is alive.
                let commands = Arc::downgrade(&self.commands);
                let ownership = self.ownership.clone();
                $(let $slot = self.$slot.clone();)+
                self.core.construct_after_destruct(move |core| {
                    let commands = commands.upgrade().unwrap_or_default();
                    $name {
                        core: core.clone(),
                        commands,
                        ownership,
                        $($slot,)+
                    }
                    .construct()
                })
            }

            /// Reports whether the aggregate is constructed.
            pub fn is_constructed(&self) -> bool {
                self.core.is_constructed()
            }

            /// Returns the aggregate parent identity, when attached.
            pub fn parent_id(&self) -> Option<usize> {
                self.core.parent_id()
            }

            /// Replaces the hook invoked during aggregate construction.
            ///
            /// The closure is released when disposal completes, and a closure set after that is
            /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
            /// alive until `dispose()`.
            pub fn on_construct<F>(&self, hook: F)
            where
                F: FnMut() -> VmxResult<()> + Send + 'static,
            {
                self.core.set_hook(
                    LifecycleOperation::Construct,
                    Arc::new(Mutex::new(hook)),
                );
            }

            /// Replaces the hook invoked during aggregate destruction.
            ///
            /// The closure is released when disposal completes, and a closure set after that is
            /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
            /// alive until `dispose()`.
            pub fn on_destruct<F>(&self, hook: F)
            where
                F: FnMut() -> VmxResult<()> + Send + 'static,
            {
                self.core.set_hook(
                    LifecycleOperation::Destruct,
                    Arc::new(Mutex::new(hook)),
                );
            }

            /// Replaces the hook invoked during aggregate disposal.
            ///
            /// The closure is released when disposal completes, and a closure set after that is
            /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
            /// alive until `dispose()`.
            pub fn on_dispose<F>(&self, hook: F)
            where
                F: FnMut() -> VmxResult<()> + Send + 'static,
            {
                self.core.set_hook(
                    LifecycleOperation::Dispose,
                    Arc::new(Mutex::new(hook)),
                );
            }

            /// Reports whether this aggregate can select itself through its parent.
            pub fn can_select(&self) -> bool {
                self.core.can_select()
            }

            /// Selects the aggregate through its owning selectable parent.
            pub fn select(&self) {
                self.core.select_via_parent();
            }

            /// Reports whether this aggregate can deselect itself through its parent.
            pub fn can_deselect(&self) -> bool {
                self.core.can_deselect()
            }

            /// Deselects the aggregate through its owning selectable parent.
            pub fn deselect(&self) {
                self.core.deselect_via_parent();
            }

            /// Reports whether the aggregate is current in its parent.
            pub fn is_current(&self) -> bool {
                self.core.is_selected()
            }

            /// Compatibility alias for [`Self::is_current`].
            pub fn is_selected(&self) -> bool {
                self.is_current()
            }

            /// Marks the aggregate as expanded.
            pub fn expand(&self) {
                self.core.set_expanded(true);
            }

            /// Marks the aggregate as collapsed.
            pub fn collapse(&self) {
                self.core.set_expanded(false);
            }

            /// Toggles the aggregate's expanded state.
            pub fn toggle_expansion(&self) {
                self.core.toggle_expanded();
            }

            /// Reports whether the aggregate is expanded.
            pub fn is_expanded(&self) -> bool {
                self.core.is_expanded()
            }

            /// Returns the stable command that selects this aggregate through its parent.
            pub fn select_command(&self) -> RelayCommand {
                self.baseline_commands().select()
            }

            /// Returns the stable command that deselects this aggregate through its parent.
            pub fn deselect_command(&self) -> RelayCommand {
                self.baseline_commands().deselect()
            }

            /// Returns the inert baseline next-sibling command.
            pub fn select_next_command(&self) -> RelayCommand {
                self.baseline_commands().select_next()
            }

            /// Returns the inert baseline previous-sibling command.
            pub fn select_previous_command(&self) -> RelayCommand {
                self.baseline_commands().select_previous()
            }

            /// Returns the stable command that reconstructs the aggregate and its members.
            pub fn reconstruct_command(&self) -> RelayCommand {
                self.baseline_commands().reconstruct()
            }
        }
    };
}

impl_fixed_aggregate_baseline!(AggregateVm1, (T1, component1));
impl_fixed_aggregate_baseline!(AggregateVm2, (T1, component1), (T2, component2));
impl_fixed_aggregate_baseline!(
    AggregateVm3,
    (T1, component1),
    (T2, component2),
    (T3, component3)
);
impl_fixed_aggregate_baseline!(
    AggregateVm4,
    (T1, component1),
    (T2, component2),
    (T3, component3),
    (T4, component4)
);
impl_fixed_aggregate_baseline!(
    AggregateVm5,
    (T1, component1),
    (T2, component2),
    (T3, component3),
    (T4, component4),
    (T5, component5)
);
impl_fixed_aggregate_baseline!(
    AggregateVm6,
    (T1, component1),
    (T2, component2),
    (T3, component3),
    (T4, component4),
    (T5, component5),
    (T6, component6)
);
