//! Selectable composite view models, filtered projections, and builders.
//!
//! Spec: `spec/06-composite-vm.md`.

use super::{
    attach_child, attach_children, begin_membership_transaction, catch_unwind, lock,
    publish_in_membership_transaction, replace_locked, resume_unwind, retain_first_failure, Arc,
    AssertUnwindSafe, AtomicBool, AttachSite, ChildOrder, ComponentCore, ConstructionStatus,
    Dispatcher, HashSet, LateStarts, LifecycleOperation, MemberStaging,
    MembershipDisposeDisposition, MembershipTransactionControl, MembershipTransactionGuard,
    MessageHub, Mutex, NullDispatcher, ObservableList, Ordering, ParentRegistration,
    ParentTransfer, PublicationLease, RelayCommand, Slot, TreeNode, TreeNodeRef, ViewModelType,
    VmNode, VmxError, VmxResult,
};
use crate::aggregates::{dispose_unowned_candidates, PopulationCandidate};
use crate::collections::{into_item, MemberList};
use crate::components::{BuilderLifecycleHook, ComponentCommands, LazyCommands};
use crate::reactive::{
    library_operation, lifecycle, mutation, mutation_or, Natives, OperationKind, ReadSource,
    MEMBERSHIP,
};
use crate::reconcile::{reconcile_collection, Callbacks};
use crate::selection_inputs::membership_section;
use crate::{Message, Subscription, ValueStream};
use crate::{MessageStream, ReadOnlyValueStream};
use std::any::Any;
use std::hash::Hash;
use std::thread::{self, ThreadId};

mod keyed;
pub use keyed::{KeyedCompositeVm, KeyedRetention};

type CurrentChangedCallback<T> = Arc<dyn Fn(Option<T>) + Send + Sync>;
type CurrentSelector<T> = Arc<dyn Fn(Vec<T>) -> Option<T> + Send + Sync>;

fn same_node<T: VmNode>(left: &T, right: &T) -> bool {
    left.id() == right.id()
}

fn same_optional_node<T: VmNode>(left: Option<&T>, right: Option<&T>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => same_node(left, right),
        (None, None) => true,
        _ => false,
    }
}

/// The membership changes a transaction can still roll back (spec/06 §4.3
/// rules 2 and 4): children that an add, insert, replacement or population
/// attached but has not admitted, and a transfer detach whose commit has not
/// run. `owner` is the thread whose transaction staged them.
#[derive(Default)]
struct UncommittedMembership {
    owner: Option<ThreadId>,
    staged: HashSet<usize>,
    detaching: bool,
}

impl UncommittedMembership {
    fn stage(&mut self, id: usize) {
        self.owner = Some(thread::current().id());
        self.staged.insert(id);
    }

    fn admit(&mut self, id: usize) {
        self.staged.remove(&id);
        self.release_if_committed();
    }

    fn begin_detach(&mut self) {
        self.owner = Some(thread::current().id());
        self.detaching = true;
    }

    fn end_detach(&mut self) {
        self.detaching = false;
        self.release_if_committed();
    }

    fn release_if_committed(&mut self) {
        if self.staged.is_empty() && !self.detaching {
            self.owner = None;
        }
    }

    /// Reports whether this thread owns a transaction that is still
    /// uncommitted (spec/06 §4.3 rule 4).
    fn owned_by_current_thread(&self) -> bool {
        (!self.staged.is_empty() || self.detaching) && self.owner == Some(thread::current().id())
    }
}

/// Children one admission staged. They stay unselectable until
/// [`MemberStaging::admit`] runs. Dropping the record, as on a panic, admits
/// what is left so no child stays unselectable.
struct StagedMembers {
    uncommitted: Arc<Mutex<UncommittedMembership>>,
    ids: Vec<usize>,
}

impl MemberStaging for StagedMembers {
    /// Marks `id` attached but not admitted. Call under the membership gate
    /// that attaches it.
    fn stage(&mut self, id: usize) {
        lock(&self.uncommitted).stage(id);
        self.ids.push(id);
    }

    /// Clears the marks, on admission or on rollback. Call under the
    /// membership gate, before `CollectionChanged` publishes.
    fn admit(&mut self) {
        self.release();
    }
}

impl StagedMembers {
    fn release(&mut self) {
        if self.ids.is_empty() {
            return;
        }
        let mut uncommitted = lock(&self.uncommitted);
        for id in self.ids.drain(..) {
            uncommitted.admit(id);
        }
    }
}

impl Drop for StagedMembers {
    fn drop(&mut self) {
        self.release();
    }
}

/// A committed `current` change that still has to publish. It holds the
/// current-publication lease until [`CompositeSelection::publish`] ends it.
struct CurrentCommit<T: VmNode> {
    value: Option<T>,
    previous: Option<T>,
    publish_previous: bool,
    publish_value: bool,
    lease: PublicationLease,
}

/// The key of a child that left, if it had one. Its last handle may run a user
/// `Drop`, so the caller holds it until the membership gate is released.
type LeftKey = Option<Arc<dyn Any + Send + Sync>>;

/// What a wrapper of a composite learns about its members and `current`, by
/// child id. Each call runs under the membership gate, in the section that
/// commits the change and before anything publishes it. It must not call back.
trait MemberObserver: Send + Sync {
    /// An add admitted the child.
    fn admitted(&self, id: usize);
    /// The child left for good. The rollback of a failed change is no leave.
    fn left(&self, id: usize) -> LeftKey;
    /// `current` changed to this child, or was cleared. The clear of a destruct
    /// and of a leave is not reported.
    fn selected(&self, id: Option<usize>);
}

/// The state every selection path of a composite shares (spec/06 §4.3,
/// ADR-0173). No selection path opens, joins or waits for a membership
/// transaction. Each one validates and commits `current` and both current
/// flags under the membership gate, then publishes after releasing it while
/// it holds the current-publication lease. It holds no core, so a construct
/// walk that keeps it cannot keep the composite alive (#750).
struct CompositeSelection<T: VmNode> {
    items: MemberList<T>,
    current: Arc<Mutex<Option<T>>>,
    on_current_changed: Arc<Mutex<Option<CurrentChangedCallback<T>>>>,
    async_selection: Arc<Mutex<bool>>,
    gate: Arc<Mutex<()>>,
    dispose_requested: Arc<AtomicBool>,
    control: Arc<MembershipTransactionControl>,
    uncommitted: Arc<Mutex<UncommittedMembership>>,
    observer: Option<Arc<dyn MemberObserver>>,
}

impl<T: VmNode> Clone for CompositeSelection<T> {
    fn clone(&self) -> Self {
        Self {
            items: self.items.clone(),
            current: Arc::clone(&self.current),
            on_current_changed: Arc::clone(&self.on_current_changed),
            async_selection: Arc::clone(&self.async_selection),
            gate: Arc::clone(&self.gate),
            dispose_requested: Arc::clone(&self.dispose_requested),
            control: Arc::clone(&self.control),
            uncommitted: Arc::clone(&self.uncommitted),
            observer: self.observer.clone(),
        }
    }
}

impl<T: VmNode> CompositeSelection<T> {
    /// Reports that an add admitted `child`. Call under the gate.
    fn admitted_locked(&self, child: &T) {
        if let Some(observer) = &self.observer {
            observer.admitted(child.id());
        }
    }

    /// Reports that `child` left. Call under the gate, where the change commits.
    #[must_use = "the key must drop after the gate is released"]
    fn left_locked(&self, child: &T) -> LeftKey {
        self.observer.as_ref()?.left(child.id())
    }

    /// Commits a selection path's `next` as [`Self::commit_locked`] does, and
    /// reports it. Call under the gate.
    fn select_locked<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        next: Option<T>,
    ) -> Option<CurrentCommit<T>> {
        let commit = self.commit_locked(next)?;
        // A clear while `Destructing` precedes the destruct clear, or is it.
        if commit.value.is_some() || core.status() != ConstructionStatus::Destructing {
            if let Some(observer) = &self.observer {
                observer.selected(commit.value.as_ref().map(VmNode::id));
            }
        }
        Some(commit)
    }

    /// Requested or deferred disposal (spec/06 §4.3 rule 3).
    fn disposal_pending(&self) -> bool {
        self.dispose_requested.load(Ordering::Acquire) || self.control.disposal_deferred()
    }

    /// Starts recording the children one admission attaches.
    fn staging(&self) -> StagedMembers {
        StagedMembers {
            uncommitted: Arc::clone(&self.uncommitted),
            ids: Vec::new(),
        }
    }

    /// Reports whether this thread owns an uncommitted membership transaction
    /// of the composite (spec/06 §4.3 rule 4).
    fn in_own_uncommitted_transaction(&self) -> bool {
        lock(&self.uncommitted).owned_by_current_thread()
    }

    /// Committed membership (spec/06 §4.3 rule 2). A `Disposed` child is
    /// not a member for selection (ADR-0189). Call under the gate.
    fn is_selectable_member_locked(&self, item: &T) -> bool {
        self.items.contains_id(item.id())
            && !lock(&self.uncommitted).staged.contains(&item.id())
            && item.status() != ConstructionStatus::Disposed
    }

    /// Reports whether a selection that rules 2, 3 and 4 admit changes
    /// nothing because the composite is `Destructing` (spec/06 §4.3 rule 8,
    /// ADR-0188). The composite publishes `Destructing` before its destruct
    /// clear takes the gate, so a read under the gate is sound. A null
    /// clear is never refused. Call under the gate.
    fn destructing_refuses_locked<D: Dispatcher>(
        core: &ComponentCore<D>,
        next: Option<&T>,
    ) -> bool {
        next.is_some() && core.status() == ConstructionStatus::Destructing
    }

    /// Reports whether `select_component(item)` would succeed now.
    fn can_select(&self, item: &T) -> bool {
        let _gate = lock(&self.gate);
        !self.in_own_uncommitted_transaction()
            && !self.disposal_pending()
            && self.is_selectable_member_locked(item)
            && item.status() == ConstructionStatus::Constructed
    }

    /// Validates a selection call (spec/06 §4.3 rules 2, 3 and 4). Call
    /// under the gate.
    fn validate_locked(
        &self,
        next: Option<&T>,
        require_constructed: bool,
        expected_current_id: Option<usize>,
    ) -> VmxResult<()> {
        if self.in_own_uncommitted_transaction() {
            return Err(VmxError::OwnershipTransactionInProgress);
        }
        if let Some(next) = next {
            if self.disposal_pending() {
                return Err(VmxError::Disposed);
            }
            if !self.is_selectable_member_locked(next)
                || (require_constructed && next.status() != ConstructionStatus::Constructed)
            {
                return Err(VmxError::NonChild);
            }
        }
        if let Some(expected) = expected_current_id {
            if lock(&self.current)
                .as_ref()
                .is_none_or(|current| current.id() != expected)
            {
                return Err(VmxError::NotCurrent);
            }
        }
        Ok(())
    }

    /// Commits `next` and both current flags and begins the publication
    /// lease. Returns `None` when `next` is already current. Call under the
    /// gate.
    fn commit_locked(&self, next: Option<T>) -> Option<CurrentCommit<T>> {
        let previous = {
            let mut current = lock(&self.current);
            if same_optional_node(current.as_ref(), next.as_ref()) {
                return None;
            }
            std::mem::replace(&mut *current, next.clone())
        };
        let publish_previous = previous
            .as_ref()
            .is_some_and(|previous| previous.commit_current_flag(false));
        let publish_value = next
            .as_ref()
            .is_some_and(|next| next.commit_current_flag(true));
        Some(CurrentCommit {
            value: next,
            previous,
            publish_previous,
            publish_value,
            lease: self.control.begin_publication(),
        })
    }

    /// The detach clear (spec/06 §4.3 rule 6): clears `current` only while
    /// `removed` is still current. Call under the gate.
    fn clear_if_current_locked(&self, removed: &T) -> Option<CurrentCommit<T>> {
        if self.is_current_id(removed.id()) {
            self.commit_locked(None)
        } else {
            None
        }
    }

    fn is_current_id(&self, id: usize) -> bool {
        let current = lock(&self.current);
        current.as_ref().is_some_and(|current| current.id() == id)
    }

    /// The dispose clear (spec/06 §4.3 rule 9, ADR-0189): after the child
    /// `child_id` published `Disposed` from its own `dispose()`, clears
    /// `current` while that child is still current. It is not a selection
    /// call, so rules 3, 4 and 8 never refuse it. It does not run while
    /// disposal of the composite is pending or after it is `Disposed`, so
    /// the composite's own dispose cascade does not clear `current`.
    fn clear_for_disposed_child<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        child_id: usize,
    ) -> VmxResult<()> {
        library_operation(OperationKind::Mutation, || {
            self.clear_for_disposed_child_now(core, child_id)
        })
    }

    fn clear_for_disposed_child_now<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        child_id: usize,
    ) -> VmxResult<()> {
        let commit = {
            let _gate = lock(&self.gate);
            if self.disposal_pending()
                || core.status() == ConstructionStatus::Disposed
                || !self.is_current_id(child_id)
            {
                None
            } else {
                self.select_locked(core, None)
            }
        };
        commit.map_or(Ok(()), |commit| self.publish(core, commit))
    }

    /// Publishes a committed change under its lease: the current flags, then
    /// `current`, then the callback. Ending the lease can run a disposal that
    /// a callback deferred; its result is returned. `current` commits first,
    /// with the flags that the commit committed (R15.2): a selection move is
    /// one write of the three nodes, settled by the selection operation.
    fn publish<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        commit: CurrentCommit<T>,
    ) -> VmxResult<()> {
        let CurrentCommit {
            value,
            previous,
            publish_previous,
            publish_value,
            lease,
        } = commit;
        crate::reactive::commit_native(core, &["current"]);
        if publish_previous {
            if let Some(previous) = &previous {
                previous.publish_current_flag(false);
            }
        }
        if publish_value {
            if let Some(value) = &value {
                value.publish_current_flag(true);
            }
        }
        core.notify_property_changed("current");
        // Clone in a `let` so the guard drops before the call: the callback may
        // replace itself or change the selection (#716).
        let callback = lock(&self.on_current_changed).clone();
        if let Some(callback) = callback {
            callback(value);
        }
        drop(previous);
        lease.finish()
    }

    /// The construct walk's `Current(selector)` assignment (spec/06 §3.2,
    /// ADR-0165). It is a silent no-op while disposal is pending, inside this
    /// thread's own uncommitted transaction, and for a value that is not a
    /// committed member.
    fn assign_selector_result<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        selected: &T,
    ) -> VmxResult<()> {
        library_operation(OperationKind::Mutation, || {
            self.assign_selector_result_now(core, selected)
        })
    }

    fn assign_selector_result_now<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        selected: &T,
    ) -> VmxResult<()> {
        let commit = {
            let _gate = lock(&self.gate);
            if self.disposal_pending()
                || self.in_own_uncommitted_transaction()
                || !self.is_selectable_member_locked(selected)
            {
                None
            } else {
                self.select_locked(core, Some(selected.clone()))
            }
        };
        commit.map_or(Ok(()), |commit| self.publish(core, commit))
    }

    /// The destruct clear (spec/06 §5): no refusal, no wait, no skip.
    fn clear_for_destruct<D: Dispatcher>(&self, core: &ComponentCore<D>) -> VmxResult<()> {
        library_operation(OperationKind::Mutation, || {
            let commit = {
                let _gate = lock(&self.gate);
                self.commit_locked(None)
            };
            commit.map_or(Ok(()), |commit| self.publish(core, commit))
        })
    }

    /// An async selection, when the dispatcher delivers it: it validates
    /// again and drops silently when no longer valid.
    fn deliver<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        next: Option<T>,
        require_constructed: bool,
        expected_current_id: Option<usize>,
    ) {
        // A container disposed before the queued selection ran stays
        // inert (disposal contract).
        if core.status() == ConstructionStatus::Disposed {
            return;
        }
        let commit = {
            let _gate = lock(&self.gate);
            self.validate_locked(next.as_ref(), require_constructed, expected_current_id)
                .ok()
                .filter(|()| !Self::destructing_refuses_locked(core, next.as_ref()))
                .and_then(|()| self.select_locked(core, next.clone()))
        };
        if let Some(commit) = commit {
            // No caller awaits a delivered selection, so a failure of
            // its publication (such as a deferred dispose, ADR-0200
            // §2.1) reaches `background_errors`, once.
            let errors = core.background_errors();
            let emission = errors.begin_emission();
            if let Err(error) = self.publish(core, commit) {
                errors.send(error);
            }
            drop(emission);
        }
    }

    /// A selection call: the setter, `select_component`,
    /// `deselect_component`, and the child `select` and `deselect` paths
    /// (spec/06 §4.3). With async selection it validates now, and the
    /// delivery validates again and drops silently when no longer valid.
    /// While the composite is `Destructing`, a non-null selection that
    /// passes validation returns `Ok(())` and changes nothing; an async call
    /// schedules nothing (rule 8, ADR-0188). Every caller runs it inside a
    /// library mutation, which settles its commits once (R15.2).
    fn request<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        next: Option<T>,
        require_constructed: bool,
        expected_current_id: Option<usize>,
    ) -> VmxResult<()> {
        if core.status() == ConstructionStatus::Disposed {
            return Err(VmxError::Disposed);
        }
        if *lock(&self.async_selection) {
            {
                let _gate = lock(&self.gate);
                self.validate_locked(next.as_ref(), require_constructed, expected_current_id)?;
                if Self::destructing_refuses_locked(core, next.as_ref()) {
                    return Ok(());
                }
            }
            let selection = self.clone();
            let delivery_core = core.clone();
            core.dispatch(Box::new(move || {
                // R15.2: the delivered selection is one write of its own.
                library_operation(OperationKind::Mutation, || {
                    selection.deliver(
                        &delivery_core,
                        next,
                        require_constructed,
                        expected_current_id,
                    );
                });
            }));
            return Ok(());
        }
        self.request_now(core, next, require_constructed, expected_current_id, || {
            true
        })
    }

    /// The synchronous form of [`Self::request`], also with async selection.
    /// `still` runs under the gate, and `false` leaves `current` as it is.
    fn request_now<D: Dispatcher>(
        &self,
        core: &ComponentCore<D>,
        next: Option<T>,
        require_constructed: bool,
        expected_current_id: Option<usize>,
        still: impl FnOnce() -> bool,
    ) -> VmxResult<()> {
        if core.status() == ConstructionStatus::Disposed {
            return Err(VmxError::Disposed);
        }
        let commit = {
            let _gate = lock(&self.gate);
            if !still() {
                return Ok(());
            }
            self.validate_locked(next.as_ref(), require_constructed, expected_current_id)?;
            if Self::destructing_refuses_locked(core, next.as_ref()) {
                return Ok(());
            }
            self.select_locked(core, next)
        };
        commit.map_or(Ok(()), |commit| self.publish(core, commit))
    }
}

/// What a composite construct needs besides its core. None of it holds the
/// core, so a construct deferred behind a destruct, or a selector step queued
/// behind a background child, cannot keep the composite alive (#750).
struct CompositeConstruct<T: VmNode> {
    late: LateStarts,
    selector: Arc<Mutex<Option<CurrentSelector<T>>>>,
    selection: CompositeSelection<T>,
}

impl<T: VmNode> CompositeConstruct<T> {
    /// Constructs the composite on `core`: runs `populate` inside the
    /// admitted transition, after the construct hook, then constructs each
    /// child, then runs the selector once every child settled (spec/02 §6,
    /// spec/06 §1).
    fn run<D: Dispatcher>(
        self,
        core: &ComponentCore<D>,
        populate: impl FnOnce() -> VmxResult<()>,
    ) -> VmxResult<()> {
        core.transition_with(LifecycleOperation::Construct, || {
            populate()?;
            let members = self.selection.items.clone();
            let member_index = members.clone();
            let late = self.late.clone();
            core.construct_children(
                Arc::new(move || members.to_vec()),
                Arc::new(move |child_id: usize| member_index.contains_id(child_id)),
                late,
                Box::new(move |core| {
                    // Clone in a `let` so the guard drops before the
                    // selector and the selection callbacks run (#716).
                    let selector = lock(&self.selector).clone();
                    if let Some(selector) = selector {
                        if let Some(selected) = selector(self.selection.items.to_vec()) {
                            return self.selection.assign_selector_result(core, &selected);
                        }
                    }
                    Ok(())
                }),
            )
        })
    }
}

/// Shared ordered, observable child-collection capability without selection.
pub trait VmCollection<T: VmNode> {
    /// Returns an ordered snapshot of all children.
    fn items(&self) -> Vec<T>;
    /// Returns the child at `index`, if present.
    fn get(&self, index: usize) -> Option<T>;
    /// Returns the number of children.
    fn len(&self) -> usize;
    /// Reports whether the collection has no children.
    fn is_empty(&self) -> bool;
    /// Appends a child and establishes ownership.
    fn add(&self, item: T) -> VmxResult<()>;
    /// Inserts a child at `index` and establishes ownership.
    fn insert(&self, index: usize, item: T) -> VmxResult<()>;
    /// Removes a child by node identity.
    fn remove(&self, item: &T) -> VmxResult<()>;
    /// Removes and returns the child at `index`.
    fn remove_at(&self, index: usize) -> VmxResult<T>;
    /// Replaces and returns the child at `index`.
    fn replace(&self, index: usize, item: T) -> VmxResult<T>;
    /// Removes all children.
    ///
    /// Returns [`VmxError::OwnershipTransactionInProgress`] and changes
    /// nothing while a membership transaction is open (ADR-0187).
    fn clear(&self) -> VmxResult<()>;
    /// Moves a child between valid indices.
    fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()>;
    /// Coalesces notifications produced by `action`.
    fn batch_update<F>(&self, action: F)
    where
        F: FnOnce();
}

/// VM collection that additionally owns a current-child selection slot.
pub trait SelectableVmCollection<T: VmNode>: VmCollection<T> {
    /// Returns the current child, if one is selected.
    fn current(&self) -> Option<T>;
    /// Assigns a current child or clears selection.
    fn set_current(&self, item: Option<T>) -> VmxResult<()>;
    /// Selects a constructed child.
    fn select_component(&self, item: &T) -> VmxResult<()>;
    /// Deselects the current child.
    fn deselect_component(&self, item: &T) -> VmxResult<()>;
    /// Reports whether `item` is a selectable constructed child.
    fn can_select_component(&self, item: &T) -> bool;
}

#[derive(Clone)]
/// A lifecycle-aware, parent-owning child collection with current selection.
///
/// Membership transfers are atomic, selection is restricted to constructed
/// children, and lifecycle transitions propagate through the child snapshot.
///
/// Membership changes run under the membership gate, and selection commits
/// run under the same gate. Under that gate, a child's `Clone` runs in these
/// places, and a `Clone` that calls back into this composite's membership or
/// selection operations may block or deadlock in any of them (derived from the
/// code; not probed):
///
/// - the rollback of a detach or of a replace, which copies the child back into
///   the collection;
/// - the selection commit `commit_locked`, which stores a copy of the selected
///   child as the current child. It runs for `select`, `set_current`,
///   `select_component`, asynchronous selection, and the construct walk's
///   selector result (`assign_selector_result`). The selector result copies its
///   argument under the gate as well.
///
/// Every other copy runs with no gate held. `add`, `insert`, `add_range` and
/// `replace` copy their argument before the gate is taken. `remove` and `clear`
/// copy no child. `remove_at`, `replace` and `dispose` copy the child they
/// return or the children they dispose after the gate is released.
///
/// `current()` copies the current child under the `current` mutex, not under
/// the membership gate. A `Clone` that calls `current()` on the same composite
/// may therefore deadlock. This is derived from the code and was not probed.
///
/// The residuals of #1925 are documented here and are not changed.
pub struct CompositeVm<T: VmNode, D: Dispatcher = NullDispatcher> {
    core: ComponentCore<D>,
    commands: Arc<LazyCommands>,
    items: MemberList<T>,
    ownership: ParentRegistration,
    current: Arc<Mutex<Option<T>>>,
    auto_construct_on_add: Arc<Mutex<bool>>,
    /// The fixed order of the destruct and dispose walks (ADR-0161).
    destruct_order: ChildOrder,
    /// Decides who starts a child an auto-construct add attaches.
    late_starts: LateStarts,
    async_selection: Arc<Mutex<bool>>,
    current_selector: Arc<Mutex<Option<CurrentSelector<T>>>>,
    on_current_changed: Arc<Mutex<Option<CurrentChangedCallback<T>>>>,
    dispose_requested: Arc<AtomicBool>,
    membership_gate: Arc<Mutex<()>>,
    membership_transaction_active: Arc<AtomicBool>,
    membership_transaction_control: Arc<MembershipTransactionControl>,
    /// The shared selection state (spec/06 §4.3).
    selection: CompositeSelection<T>,
    /// The pending population (the builder's children factory or the
    /// modeled projection) until its first construct commits it (spec/06 §1,
    /// ADR-0204).
    population: Arc<Mutex<Option<ChildrenFactory<T>>>>,
    /// Set by a modeled projection: a refused projection disposes its unowned
    /// candidates (spec/06 §6, ADR-0224, ADR-0286).
    projected: Arc<AtomicBool>,
    /// Set while a reconcile runs (spec/06 §4.5 rule 2).
    reconciling: Arc<AtomicBool>,
}

impl<T: VmNode> CompositeVm<T, NullDispatcher> {
    /// Creates an empty composite with null services.
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_services(name, MessageHub::new(), NullDispatcher::new())
    }
}

impl<T: VmNode, D: Dispatcher> CompositeVm<T, D> {
    /// Builds the composite's baseline command set on its first read (#2504).
    fn baseline_commands(&self) -> ComponentCommands {
        let table = Arc::downgrade(&self.commands);
        let destruct_order = self.destruct_order;
        let command_core = self.core.clone();
        let items = self.items.clone();
        let ownership = self.ownership.handle();
        let alive = {
            let table = Arc::downgrade(&self.commands);
            let ownership = ownership.clone();
            move || table.strong_count() > 0 && ownership.is_alive()
        };
        let population = Arc::clone(&self.population);
        let projected = Arc::clone(&self.projected);
        let reconciling = Arc::clone(&self.reconciling);
        let current = Arc::clone(&self.current);
        let auto_construct_on_add = Arc::clone(&self.auto_construct_on_add);
        let late_starts = self.late_starts.clone();
        let async_selection = Arc::clone(&self.async_selection);
        let current_selector = Arc::clone(&self.current_selector);
        let on_current_changed = Arc::clone(&self.on_current_changed);
        let dispose_requested = Arc::clone(&self.dispose_requested);
        let membership_gate = Arc::clone(&self.membership_gate);
        let membership_transaction_active = Arc::clone(&self.membership_transaction_active);
        let membership_transaction_control = Arc::clone(&self.membership_transaction_control);
        let selection = self.selection.clone();
        ComponentCommands::with_liveness(&self.core, alive, move || {
            let (Some(commands), Some(ownership)) = (table.upgrade(), ownership.registration())
            else {
                return Ok(());
            };
            let composite = Self {
                core: command_core.clone(),
                commands,
                items: items.clone(),
                ownership,
                current: Arc::clone(&current),
                auto_construct_on_add: Arc::clone(&auto_construct_on_add),
                destruct_order,
                late_starts: late_starts.clone(),
                async_selection: Arc::clone(&async_selection),
                current_selector: Arc::clone(&current_selector),
                on_current_changed: Arc::clone(&on_current_changed),
                dispose_requested: Arc::clone(&dispose_requested),
                membership_gate: Arc::clone(&membership_gate),
                membership_transaction_active: Arc::clone(&membership_transaction_active),
                membership_transaction_control: Arc::clone(&membership_transaction_control),
                selection: selection.clone(),
                population: Arc::clone(&population),
                projected: Arc::clone(&projected),
                reconciling: Arc::clone(&reconciling),
            };
            composite.reconstruct()
        })
    }

    fn commands_set(&self) -> ComponentCommands {
        self.commands.get_or_build(|| self.baseline_commands())
    }

    /// Creates an empty composite with explicit services.
    pub fn with_services(name: impl Into<String>, hub: MessageHub, dispatcher: D) -> Self {
        Self::with_destruct_order(name, hub, dispatcher, ChildOrder::Insertion)
    }

    /// Creates an empty composite with explicit services whose destruct and
    /// dispose walks use `destruct_order` (ADR-0161). The order is fixed for
    /// the composite's lifetime; [`Self::with_services`] uses
    /// [`ChildOrder::Insertion`].
    pub fn with_destruct_order(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        destruct_order: ChildOrder,
    ) -> Self {
        Self::with_observer(name, hub, dispatcher, destruct_order, None)
    }

    fn with_observer(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        destruct_order: ChildOrder,
        observer: Option<Arc<dyn MemberObserver>>,
    ) -> Self {
        let core = ComponentCore::new("CompositeVm", name, hub.clone(), dispatcher);
        let items: MemberList<T> = MemberList::new(
            ObservableList::with_owner_name(core.id(), core.name(), hub)
                .owned_by(crate::reactive::list_owner(&core)),
        );
        // R4.1 step 2: the activation cascade reaches the children.
        let children = items.weak_reader();
        crate::reactive::set_container_part(&core, move || {
            children().iter().for_each(crate::reactive::activate_child);
        });
        let current = Arc::new(Mutex::new(None));
        let async_selection = Arc::new(Mutex::new(false));
        let current_selector: Arc<Mutex<Option<CurrentSelector<T>>>> = Arc::new(Mutex::new(None));
        let on_current_changed: Arc<Mutex<Option<CurrentChangedCallback<T>>>> =
            Arc::new(Mutex::new(None));
        let dispose_requested = Arc::new(AtomicBool::new(false));
        let membership_gate = Arc::new(Mutex::new(()));
        let membership_transaction_active = Arc::new(AtomicBool::new(false));
        let membership_transaction_control = Arc::new(MembershipTransactionControl::new());
        let selection = CompositeSelection {
            items: items.clone(),
            current: Arc::clone(&current),
            on_current_changed: Arc::clone(&on_current_changed),
            async_selection: Arc::clone(&async_selection),
            gate: Arc::clone(&membership_gate),
            dispose_requested: Arc::clone(&dispose_requested),
            control: Arc::clone(&membership_transaction_control),
            uncommitted: Arc::new(Mutex::new(UncommittedMembership::default())),
            observer,
        };
        let ownership = ParentRegistration::new_selectable(
            core.id(),
            {
                let core = core.clone();
                move || core.parent_handle()
            },
            {
                let items = items.clone();
                move |child_id| items.contains_id(child_id)
            },
            {
                let core = core.clone();
                let items = items.clone();
                let selection = selection.clone();
                let detach_gate = Arc::clone(&membership_gate);
                let detach_disposed = Arc::clone(&dispose_requested);
                let detach_transaction = Arc::clone(&membership_transaction_active);
                let detach_control = Arc::clone(&membership_transaction_control);
                move |child_id, owner_handle| {
                    let transaction =
                        begin_membership_transaction(&detach_transaction, &detach_control)?;
                    let _gate = membership_section(&detach_gate);
                    if detach_disposed.load(Ordering::Acquire) || detach_control.disposal_deferred()
                    {
                        return Err(VmxError::Disposed);
                    }
                    let index = items
                        .position_where(|item| item.id() == child_id)
                        .ok_or(VmxError::InconsistentParent)?;
                    // The child's handle is taken with no `T::clone` under the
                    // gate; the rollback makes the owned copy (#1925).
                    let removed = items
                        .remove_at_handle(index)
                        .ok_or(VmxError::InconsistentParent)?;
                    // The detach stays uncommitted until the commit or the
                    // rollback runs (spec/06 §4.3 rule 4).
                    lock(&selection.uncommitted).begin_detach();
                    let commit_items = items.clone();
                    let commit_selection = selection.clone();
                    let commit_core = core.clone();
                    let commit_removed = Arc::clone(&removed);
                    let rollback_items = items.clone();
                    let rollback_selection = selection.clone();
                    let rollback_gate = Arc::clone(&detach_gate);
                    let rollback_disposed = Arc::clone(&detach_disposed);
                    let commit_transaction = Arc::clone(&detach_transaction);
                    let rollback_transaction = Arc::clone(&detach_transaction);
                    let commit_control = Arc::clone(&detach_control);
                    let rollback_control = Arc::clone(&detach_control);
                    transaction.defer();
                    Ok(ParentTransfer::new(
                        move || {
                            let transaction = MembershipTransactionGuard::release_on_drop(
                                commit_transaction,
                                commit_control,
                            );
                            // Clear `current` only while the moved child is
                            // still current: a selection made after the
                            // detach stays (spec/06 §4.3 rule 6).
                            let (_key, cleared) = {
                                let _gate = lock(&commit_selection.gate);
                                lock(&commit_selection.uncommitted).end_detach();
                                (
                                    commit_selection.left_locked(&commit_removed),
                                    commit_selection.clear_if_current_locked(&commit_removed),
                                )
                            };
                            let Some(cleared) = cleared else {
                                commit_items.publish_remove(index);
                                return transaction.finish();
                            };
                            let published = catch_unwind(AssertUnwindSafe(|| {
                                commit_selection.publish(&commit_core, cleared)
                            }));
                            commit_items.publish_remove(index);
                            let result = transaction.finish();
                            match published {
                                Ok(published) => published.and(result),
                                Err(payload) => resume_unwind(payload),
                            }
                        },
                        move || {
                            let transaction = MembershipTransactionGuard::release_on_drop(
                                rollback_transaction,
                                rollback_control,
                            );
                            let _gate = membership_section(&rollback_gate);
                            lock(&rollback_selection.uncommitted).end_detach();
                            if rollback_disposed.load(Ordering::Acquire) {
                                removed.set_parent_handle(None);
                                drop(_gate);
                                let _ = transaction.finish();
                                return Ok(());
                            }
                            let _ = rollback_items.insert_silent(
                                index.min(rollback_items.len()),
                                into_item(Arc::clone(&removed)),
                            );
                            removed.set_parent_handle(Some(owner_handle));
                            drop(_gate);
                            let _ = transaction.finish();
                            Ok(())
                        },
                    ))
                }
            },
            {
                let current = Arc::clone(&current);
                move |child_id| {
                    lock(&current)
                        .as_ref()
                        .is_some_and(|item: &T| item.id() == child_id)
                }
            },
            {
                let core = core.clone();
                let items = items.clone();
                let selection = selection.clone();
                move |child_id| {
                    let item = items
                        .find_where(|item| item.id() == child_id)
                        .ok_or(VmxError::NonChild)?;
                    selection.request(&core, Some(item), true, None)
                }
            },
            {
                let core = core.clone();
                let selection = selection.clone();
                move |child_id| selection.request(&core, None, false, Some(child_id))
            },
            {
                let core = core.clone();
                let selection = selection.clone();
                move |child_id| selection.clear_for_disposed_child(&core, child_id)
            },
        );
        let auto_construct_on_add = Arc::new(Mutex::new(false));
        let late_starts = LateStarts::new(Arc::clone(&membership_gate));
        let population = Arc::new(Mutex::new(None));
        let projected = Arc::new(AtomicBool::new(false));
        let commands = Arc::new(LazyCommands::default());
        Self {
            core,
            commands,
            items,
            ownership,
            current,
            auto_construct_on_add,
            destruct_order,
            late_starts,
            async_selection,
            current_selector,
            on_current_changed,
            dispose_requested,
            membership_gate,
            membership_transaction_active,
            membership_transaction_control,
            selection,
            population,
            projected,
            reconciling: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns the stable composite identity.
    pub fn id(&self) -> usize {
        self.core.id()
    }

    /// Returns the immutable composite name.
    pub fn name(&self) -> String {
        self.core.name()
    }

    /// Returns the canonical composite family discriminator.
    pub fn view_model_type(&self) -> ViewModelType {
        ViewModelType::Composite
    }

    /// Returns the immutable presentation hint.
    pub fn hint(&self) -> String {
        self.core.hint()
    }

    /// Replaces the hook invoked during composite construction.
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

    /// Replaces the hook invoked during composite destruction.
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

    /// Replaces the hook invoked during composite disposal.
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

    /// Returns an ordered child snapshot.
    pub fn items(&self) -> Vec<T> {
        crate::reactive::track_native(&self.core, MEMBERSHIP);
        self.items.to_vec()
    }

    /// Returns the child at `index`, if present.
    pub fn get(&self, index: usize) -> Option<T> {
        crate::reactive::track_native(&self.core, MEMBERSHIP);
        self.items.get(index)
    }

    /// Returns the number of children.
    pub fn len(&self) -> usize {
        crate::reactive::track_native(&self.core, MEMBERSHIP);
        self.items.len()
    }

    /// Reports whether the composite has no children.
    pub fn is_empty(&self) -> bool {
        crate::reactive::track_native(&self.core, MEMBERSHIP);
        self.items.is_empty()
    }

    /// Appends a child, atomically transferring it from any previous parent.
    pub fn add(&self, item: T) -> VmxResult<()> {
        mutation("CompositeVm::add()", || self.add_now(item))
    }

    fn add_now(&self, item: T) -> VmxResult<()> {
        let site = self.attach_site();
        let mut staged = self.selection.staging();
        attach_child(
            &site,
            &item,
            Slot::Append,
            Some(&mut staged),
            |_| self.selection.admitted_locked(&item),
            |placed, ()| {
                self.items.publish_add(placed.index);
                Ok(())
            },
        )
        .map(|_| ())
    }

    /// Disposes the candidates of a refused projection that nobody owns
    /// (spec/06 §6, ADR-0224, ADR-0286).
    fn dispose_refused_candidates(&self, candidates: &[T]) {
        dispose_unowned_candidates(
            &self.ownership.handle(),
            candidates.iter().map(PopulationCandidate::new).collect(),
        );
    }

    /// Attaches a factory population. With `dispose_refused`, a refusal before
    /// the first child construct starts disposes the candidates nobody owns
    /// (spec/06 §6, ADR-0224, ADR-0286); a failure after that point rolls back
    /// and disposes nothing, so the population stays retryable (spec/06 §4.2).
    fn attach_population(
        &self,
        candidates: Vec<T>,
        dispose_refused: bool,
        on_committed: impl FnOnce(),
    ) -> VmxResult<()> {
        let site = self.attach_site();
        let mut staged = self.selection.staging();
        attach_children(
            &site,
            candidates,
            Some(&mut staged),
            |candidates| {
                if dispose_refused {
                    self.dispose_refused_candidates(candidates);
                }
            },
            on_committed,
        )
    }

    /// Inserts a child at `index` with atomic ownership transfer.
    pub fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        mutation("CompositeVm::insert()", || self.insert_now(index, item))
    }

    fn insert_now(&self, index: usize, item: T) -> VmxResult<()> {
        let site = self.attach_site();
        let mut staged = self.selection.staging();
        attach_child(
            &site,
            &item,
            Slot::Insert(index),
            Some(&mut staged),
            |_| (),
            |placed, ()| {
                self.items.publish_add(placed.index);
                Ok(())
            },
        )
        .map(|_| ())
    }

    /// Removes a child, clearing ownership and current selection if needed.
    pub fn remove(&self, item: &T) -> VmxResult<()> {
        self.remove_reporting(item, || true, &mut false)
    }

    /// [`Self::remove`], which sets `left` when the child leaves. `still` runs
    /// under the gate, and `false` keeps the child.
    fn remove_reporting(
        &self,
        item: &T,
        still: impl FnOnce() -> bool,
        left: &mut bool,
    ) -> VmxResult<()> {
        mutation("CompositeVm::remove()", || {
            self.remove_now(item, still, left)
        })
    }

    fn remove_now(&self, item: &T, still: impl FnOnce() -> bool, left: &mut bool) -> VmxResult<()> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let removed = {
            let _gate = membership_section(&self.membership_gate);
            self.items
                .position_where(|candidate| same_node(candidate, item))
                .filter(|_| still())
                .map(|index| {
                    let removed = self.items.remove_at_handle(index).expect("index checked");
                    *left = true;
                    let key = self.selection.left_locked(&removed);
                    let cleared = self.selection.clear_if_current_locked(&removed);
                    (index, removed, cleared, key)
                })
        };
        let Some((index, removed, cleared, _key)) = removed else {
            return transaction.finish();
        };
        if removed
            .parent_handle()
            .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
        {
            removed.set_parent_handle(None);
        }
        let published = self.publish_current(cleared);
        self.items.publish_remove(index);
        published.and(transaction.finish())
    }

    /// Removes and returns the child at `index`.
    ///
    /// The returned child is copied after the removal is published and the
    /// membership gate is released, so its `Clone` runs with no gate held
    /// (#1925).
    pub fn remove_at(&self, index: usize) -> VmxResult<T> {
        mutation("CompositeVm::remove_at()", || self.remove_at_now(index))
    }

    fn remove_at_now(&self, index: usize) -> VmxResult<T> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let (removed, cleared, _key) = {
            let _gate = membership_section(&self.membership_gate);
            let removed = self
                .items
                .remove_at_handle(index)
                .ok_or_else(|| VmxError::InvalidArgument("index out of range".to_string()))?;
            let key = self.selection.left_locked(&removed);
            let cleared = self.selection.clear_if_current_locked(&removed);
            (removed, cleared, key)
        };
        if removed
            .parent_handle()
            .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
        {
            removed.set_parent_handle(None);
        }
        let published = self.publish_current(cleared);
        self.items.publish_remove(index);
        published.and(transaction.finish())?;
        Ok(into_item(removed))
    }

    /// Replaces and returns a child using atomic ownership transfer.
    pub fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        mutation("CompositeVm::replace()", || self.replace_now(index, item))
    }

    fn replace_now(&self, index: usize, item: T) -> VmxResult<T> {
        let site = self.attach_site();
        let mut staged = self.selection.staging();
        let displaced = attach_child(
            &site,
            &item,
            Slot::Replace(index),
            Some(&mut staged),
            |placed| {
                let old = placed.replaced.as_deref();
                (
                    old.and_then(|old| self.selection.left_locked(old)),
                    old.and_then(|old| self.selection.clear_if_current_locked(old)),
                )
            },
            |placed, (_key, cleared)| {
                // Free `old` only after the clear, as `remove_at` does: a container
                // that adopts it can then select it without this clear resetting its
                // flag (COMP-006, #1219).
                if let Some(old) = &placed.replaced {
                    if old
                        .parent_handle()
                        .is_some_and(|parent| parent.same_owner(&site.owner))
                    {
                        old.set_parent_handle(None);
                    }
                }
                let result = self.publish_current(cleared);
                self.items.publish_replace(placed.index);
                result
            },
        )?;
        // The old child is copied after the replacement is published and
        // the membership gate is released (#1925).
        Ok(into_item(
            displaced.expect("a replacement displaces a child"),
        ))
    }

    /// Moves a child without changing its ownership or selection state.
    pub fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        mutation("CompositeVm::move_item()", || {
            self.move_item_now(from_index, to_index)
        })
    }

    fn move_item_now(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let changed = {
            let _gate = membership_section(&self.membership_gate);
            if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                return Err(VmxError::Disposed);
            }
            self.items.move_item_silent(from_index, to_index)?
        };
        if changed {
            self.items.publish_move(from_index, to_index);
        }
        transaction.finish()
    }

    /// Clears all children, ownership links, and current selection.
    ///
    /// Returns [`VmxError::Disposed`] after disposal. Returns
    /// [`VmxError::OwnershipTransactionInProgress`] at once, and changes
    /// nothing, while a membership transaction of this composite is open on
    /// any thread (spec/06 §4.2, ADR-0187).
    pub fn clear(&self) -> VmxResult<()> {
        mutation("CompositeVm::clear()", || self.clear_now())
    }

    fn clear_now(&self) -> VmxResult<()> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let (removed, cleared, _keys) = {
            let _gate = membership_section(&self.membership_gate);
            for item in self.items.handles() {
                if item
                    .parent_handle()
                    .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
                {
                    item.set_parent_handle(None);
                }
            }
            let removed = self.items.take_silent();
            let keys: Vec<_> = removed
                .iter()
                .filter_map(|item| self.selection.left_locked(item))
                .collect();
            // The current child is matched by its id, so no copy of it runs
            // under the gate (#1925).
            let current_id = lock(&self.current).as_ref().map(|current| current.id());
            let cleared = current_id
                .and_then(|id| removed.iter().find(|item| item.id() == id))
                .and_then(|current| self.selection.clear_if_current_locked(current));
            (removed, cleared, keys)
        };
        // `is_current` is published after the membership gate is released: a
        // subscriber may dispose this composite, which takes the gate (#749).
        // The detach clear committed the previous current child's flag under
        // the gate, as in the other flavors. No removed child's flag is
        // written after the gate: another composite may already have adopted
        // and selected it (spec/06 §4.3 rule 2).
        let published = self.publish_current(cleared);
        // Removed children are dropped after the membership gate is released.
        let changed = !removed.is_empty();
        drop(removed);
        if changed {
            self.items.publish_reset();
        }
        published.and(transaction.finish())
    }

    /// Returns the current child, if selected.
    pub fn current(&self) -> Option<T> {
        crate::reactive::track_native(&self.core, "current");
        lock(&self.current).clone()
    }

    /// Assigns a child as current or clears selection.
    ///
    /// Returns [`VmxError::NonChild`] for values outside this composite.
    ///
    /// The call opens no membership transaction, so another thread's add or
    /// removal never fails or delays it (spec/06 §4.3). It returns
    /// [`VmxError::NonChild`] for a value this composite has not admitted or
    /// that is `Disposed`, [`VmxError::Disposed`] for a value while disposal
    /// is pending or after disposal, and
    /// [`VmxError::OwnershipTransactionInProgress`] on the thread whose own
    /// add, population or transfer of this composite has not committed yet.
    /// Clearing with `None` is legal while disposal is pending. While the
    /// composite is `Destructing`, a value that passes these checks returns
    /// `Ok(())` and changes nothing (spec/06 §4.3 rule 8, ADR-0188).
    pub fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        mutation("CompositeVm::set_current()", || {
            self.selection.request(&self.core, item, false, None)
        })
    }

    /// Selects a constructed child. Refusals follow [`Self::set_current`].
    pub fn select_component(&self, item: &T) -> VmxResult<()> {
        mutation("CompositeVm::select_component()", || {
            self.selection
                .request(&self.core, Some(item.clone()), true, None)
        })
    }

    /// Deselects `item`, rejecting values that are not current. Refusals
    /// follow [`Self::set_current`] for `None`.
    pub fn deselect_component(&self, item: &T) -> VmxResult<()> {
        mutation("CompositeVm::deselect_component()", || {
            self.selection
                .request(&self.core, None, false, Some(item.id()))
        })
    }

    /// Reports whether [`Self::select_component`] would succeed now: `item` is
    /// an admitted, constructed child, no disposal is pending, the composite
    /// is not `Destructing`, and this thread is not inside its own
    /// uncommitted membership transaction of the composite (spec/06 §3.1).
    pub fn can_select_component(&self, item: &T) -> bool {
        !matches!(
            self.status(),
            ConstructionStatus::Disposed | ConstructionStatus::Destructing
        ) && self.selection.can_select(item)
    }

    /// The membership state that an attach works on.
    fn attach_site(&self) -> AttachSite<'_, T, D> {
        AttachSite {
            core: &self.core,
            items: &self.items,
            owner: self.ownership.handle(),
            gate: &self.membership_gate,
            late_starts: &self.late_starts,
            auto_construct_on_add: &self.auto_construct_on_add,
            transaction_active: &self.membership_transaction_active,
            transaction_control: &self.membership_transaction_control,
            dispose_requested: &self.dispose_requested,
            deferred_disposal: MembershipTransactionControl::disposal_deferred,
        }
    }

    /// Test-only seam: runs `probe` after each construct walk's commit step
    /// wrote `Constructed` and before the composite publishes it. Production
    /// code never calls it. Only the non-default `test-seams` feature
    /// exports it.
    #[cfg(feature = "test-seams")]
    #[doc(hidden)]
    pub fn set_seal_probe_for_testing<F>(&self, probe: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.late_starts.set_seal_probe(Arc::new(probe));
    }

    /// Controls construction of additions to a constructed composite.
    pub fn set_auto_construct_on_add(&self, enabled: bool) {
        *lock(&self.auto_construct_on_add) = enabled;
    }

    /// Controls whether selection assignments use the dispatcher. A delivered
    /// selection has no caller to return to: if its publication fails (a
    /// deferred dispose that fails), the error arrives on
    /// [`CompositeVm::background_errors`], once.
    pub fn set_async_selection(&self, enabled: bool) {
        *lock(&self.async_selection) = enabled;
    }

    /// Sets the selector applied after children construct.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn set_current_selector<F>(&self, selector: F)
    where
        F: Fn(Vec<T>) -> Option<T> + Send + Sync + 'static,
    {
        replace_locked(&self.current_selector, Some(Arc::new(selector)));
        // Storing first and re-checking afterwards closes the race with a
        // concurrent dispose (ADR-0289).
        if self.core.is_disposal_complete() {
            replace_locked(&self.current_selector, None);
        }
    }

    /// Sets the callback invoked after effective current changes.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_current_changed<F>(&self, callback: F)
    where
        F: Fn(Option<T>) + Send + Sync + 'static,
    {
        replace_locked(&self.on_current_changed, Some(Arc::new(callback)));
        if self.core.is_disposal_complete() {
            replace_locked(&self.on_current_changed, None);
        }
    }

    /// Coalesces child-collection notifications produced by `action`.
    ///
    /// The outermost batch's `Reset` is sent while this composite holds its
    /// membership transaction, or after the open one ends (spec/06 §4.1,
    /// ADR-0266).
    pub fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        mutation_or("CompositeVm::batch_update()", (), || {
            self.items.batch_update_publishing(action, |reset| {
                publish_in_membership_transaction(
                    &self.membership_transaction_active,
                    &self.membership_transaction_control,
                    Box::new(move || reset.publish()),
                );
            });
        });
    }

    /// Makes the children equal the snapshot `items`, matched by key (spec/06
    /// §4.5, ADR-0451).
    ///
    /// A child whose key is missing from `items` is removed. A child whose key
    /// is in `items` keeps its instance, moves to the place of its item, and
    /// `update` receives both. `create` makes the child of a new key.
    /// Everything runs in one batch, so this composite publishes one `Reset` when
    /// its members or their order changed, and nothing otherwise. `current`
    /// stays, unless its child is removed. After the batch,
    /// each removed child is destructed when it is Constructed, and then
    /// disposed.
    ///
    /// Every key is read once, before the first change. When `create`, `update`
    /// or a change of the composite fails, the call stops there and keeps the
    /// changes that it made. It publishes them, disposes the removed children,
    /// and then returns that failure. A child that `create` returned and the
    /// composite refused stays the caller's. A panic in a callback resumes after
    /// the same steps.
    ///
    /// # Errors
    ///
    /// Before any change: [`VmxError::Disposed`] when the composite is disposed,
    /// [`VmxError::OwnershipTransactionInProgress`] when a reconcile of it
    /// already runs, and [`VmxError::InvalidArgument`] when two items or two
    /// children have one key. Later, `Disposed` when a callback disposed the
    /// composite, and `OwnershipTransactionInProgress` when something else changed
    /// its children during the call.
    ///
    /// # Examples
    ///
    /// ```
    /// use vmx::{ComponentVm, CompositeVm, MessageHub, NullDispatcher};
    ///
    /// # fn main() -> vmx::VmxResult<()> {
    /// let hub = MessageHub::new();
    /// let palette: CompositeVm<ComponentVm<(u32, &str)>> = CompositeVm::new("palette");
    /// let show = |items: &[(u32, &'static str)]| {
    ///     palette.reconcile(
    ///         items,
    ///         |item| item.0,
    ///         |child| child.model().0,
    ///         |item| Ok(ComponentVm::with_model(item.1, *item, hub.clone(), NullDispatcher::new())),
    ///         |child, item| {
    ///             child.set_model(*item);
    ///             Ok(())
    ///         },
    ///     )
    /// };
    /// show(&[(1, "barracks"), (2, "refinery")])?;
    /// let refinery = palette.get(1).expect("a child for key 2");
    /// show(&[(2, "refinery II"), (3, "radar")])?;
    ///
    /// assert_eq!(palette.get(0), Some(refinery.clone()));
    /// assert_eq!(refinery.model(), (2, "refinery II"));
    /// # Ok(())
    /// # }
    /// ```
    pub fn reconcile<I, K>(
        &self,
        items: &[I],
        item_key: impl Fn(&I) -> K,
        child_key: impl Fn(&T) -> K,
        create: impl FnMut(&I) -> VmxResult<T>,
        update: impl FnMut(&T, &I) -> VmxResult<()>,
    ) -> VmxResult<()>
    where
        K: Eq + Hash,
    {
        // R5.7: refused inside an evaluation frame, else untracked. Each change of the children
        // is a library mutation of its own open batch (R15.2).
        lifecycle("CompositeVm::reconcile()", || {
            reconcile_collection(
                self,
                &self.reconciling,
                || self.status(),
                items,
                Callbacks {
                    item_key,
                    child_key,
                    create,
                    update,
                },
            )
        })
    }

    /// Constructs children before completing the composite transition.
    ///
    /// The first construct of a built composite calls the builder's children
    /// factory once, inside the construct transition and after the construct
    /// hook. It attaches and constructs the children as one population before
    /// the construct walk (spec/06 §1, §4.2). A factory result that the
    /// population refuses, such as a duplicate child, or a child whose
    /// construct fails, fails this construct, which rolls back to Destructed.
    /// It attaches nothing and keeps the factory for the next construct. So
    /// does a factory that panics.
    pub fn construct(&self) -> VmxResult<()> {
        self.construct_parts().run(&self.core, || self.populate())
    }

    /// Attaches the children factory's result once (spec/06 §1, ADR-0204).
    /// It runs inside the admitted construct transition, so a concurrent or
    /// re-entrant construct fails with
    /// [`VmxError::InvalidLifecycleTransition`] from `Constructing` instead
    /// of running it again. The factory leaves its slot only when
    /// the population commits.
    fn populate(&self) -> VmxResult<()> {
        // Only an admitted dispose supersedes the hook (ADR-0252 §2.4). A dispose
        // that a membership transaction or publication defers is refused with
        // `VmxError::Disposed` after the factory call, before attach_population
        // begins its membership transaction.
        if self.dispose_requested.load(Ordering::Acquire)
            || self.status() == ConstructionStatus::Disposed
        {
            return Ok(());
        }
        let Some(factory) = lock(&self.population).clone() else {
            return Ok(());
        };
        let population = Arc::clone(&self.population);
        let projected = self.projected.load(Ordering::Acquire);
        let candidates = factory();
        // A dispose that a membership transaction defers is refused here, before
        // attach_population opens its own transaction (ADR-0252 §2.4).
        if self.disposal_pending() {
            if projected {
                self.dispose_refused_candidates(&candidates);
            }
            return Err(VmxError::Disposed);
        }
        self.attach_population(candidates, projected, move || *lock(&population) = None)
    }

    /// The parts a construct walk needs besides the core.
    fn construct_parts(&self) -> CompositeConstruct<T> {
        CompositeConstruct {
            late: self.late_starts.clone(),
            selector: Arc::clone(&self.current_selector),
            selection: self.selection.clone(),
        }
    }

    /// Clears selection and destructs all children, in collection order or,
    /// with [`ChildOrder::Reverse`], from the last child to the first.
    ///
    /// The clear opens no membership transaction and is never refused, so it
    /// also runs while another thread holds one, inside this composite's own
    /// transaction, and while disposal is deferred (spec/06 §5). A disposal
    /// that `on_current_changed(None)` requests is deferred until the clear's
    /// publication ends.
    pub fn destruct(&self) -> VmxResult<()> {
        // The clear runs before the destruct hook, so a failed hook rolls
        // back `Status` and leaves `Current` cleared (spec/06 §5, ADR-0173).
        self.core.transition_with_prelude(
            LifecycleOperation::Destruct,
            || self.selection.clear_for_destruct(&self.core),
            || {
                for item in self.destruct_order.arrange(self.items()) {
                    self.core
                        .transition_child(&item, LifecycleOperation::Destruct)?;
                }
                Ok(())
            },
        )
    }

    /// Disposes all children and returns the first encountered error.
    ///
    /// Children are disposed in the composite's [`ChildOrder`], each before
    /// the composite publishes `Disposed`. When a construct or destruct hook of
    /// the composite runs on another thread, the composite publishes `Disposed`
    /// first. It disposes no child until that hook returns (LIFE-015). A
    /// second `dispose()` returns `Ok(())` at once.
    pub fn dispose(&self) -> VmxResult<()> {
        crate::reactive::lifecycle("dispose()", || self.dispose_now())
    }

    fn dispose_now(&self) -> VmxResult<()> {
        self.core.start_reactive_disposal();
        self.core.abandon_child_settle();
        let snapshot = loop {
            let _gate = membership_section(&self.membership_gate);
            match self.membership_transaction_control.dispose_disposition() {
                // A disposal from a selection's own publication returns at
                // once, before any wait (spec/06 §4.3 rule 5).
                MembershipDisposeDisposition::PublishingThread
                | MembershipDisposeDisposition::Owned => {
                    let deferred = self.clone();
                    self.membership_transaction_control
                        .defer_dispose(move || deferred.dispose());
                    // A disposing container sends no hub message (ADR-0190).
                    self.items.close_hub_publication();
                    return Ok(());
                }
                MembershipDisposeDisposition::Foreign => {
                    drop(_gate);
                    let deferred = self.clone();
                    if self
                        .membership_transaction_control
                        .wait_until_inactive_or_defer(move || deferred.dispose())
                        .is_none()
                    {
                        self.items.close_hub_publication();
                        return Ok(());
                    }
                    continue;
                }
                MembershipDisposeDisposition::Inactive => {
                    // Another thread is publishing a selection: its last
                    // lease runs the disposal (spec/06 §4.3 rule 5).
                    let deferred = self.clone();
                    if self
                        .membership_transaction_control
                        .defer_while_publishing(move || deferred.dispose())
                        .is_none()
                    {
                        self.items.close_hub_publication();
                        return Ok(());
                    }
                    break if self.dispose_requested.swap(true, Ordering::AcqRel) {
                        None
                    } else {
                        // A disposed container publishes nothing (ADR-0142).
                        self.items.close_publication();
                        Some(self.items.handles())
                    };
                }
            }
        };
        let Some(snapshot) = snapshot else {
            return Ok(());
        };
        // The children are copied after the membership gate is released (#1925).
        let snapshot: Vec<T> = snapshot.into_iter().map(into_item).collect();
        let children = self.destruct_order.arrange(snapshot);
        let commands = self.commands.clone();
        // The selector and the callback are released with the terminal cleanups,
        // so a closure that captures this composite does not keep it alive (ADR-0289).
        let selector = Arc::clone(&self.current_selector);
        let changed = Arc::clone(&self.on_current_changed);
        self.core.dispose_container_then(
            Box::new(move || {
                let mut first_failure = None;
                for item in children {
                    retain_first_failure(&mut first_failure, || item.dispose());
                }
                first_failure
            }),
            move || {
                commands.dispose();
                replace_locked(&selector, None);
                replace_locked(&changed, None);
            },
        )
    }

    /// Returns a reader of the current children that does not keep the
    /// composite alive (ADR-0208).
    pub(crate) fn children_reader(&self) -> impl Fn() -> Vec<T> + Send + Sync + 'static {
        self.items.reader()
    }

    /// The children, read untracked: for a view over the composite whose
    /// own nodes follow it (R15.1).
    pub(crate) fn peek_items(&self) -> Vec<T> {
        self.items.to_vec()
    }

    /// Returns the local collection-change stream of the children.
    ///
    /// Each effective mutation sends one `CollectionChangedMessage` here
    /// first, then the equivalent message to [`hub`](Self::hub) (spec/06 §4,
    /// ADR-0208). A hub batch never defers this stream. A list batch sends one
    /// `Reset` when it completes. After disposal the composite sends nothing.
    pub fn collection_changed(&self) -> MessageStream {
        self.items.local_changes().into()
    }

    /// Rejects a membership or selection change after disposal, as `add`,
    /// `insert`, `replace`, and `move_item` do (disposal contract).
    fn reject_if_disposed(&self) -> VmxResult<()> {
        if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
            Err(VmxError::Disposed)
        } else {
            Ok(())
        }
    }

    fn disposal_pending(&self) -> bool {
        self.selection.disposal_pending()
    }

    /// Returns the current lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.core.status()
    }

    /// Destructs and then constructs the composite.
    pub fn reconstruct(&self) -> VmxResult<()> {
        let admission = self.core.admit_reconstruct()?;
        self.destruct()?;
        // The deferred construct holds only the parts it needs, never the
        // composite's core or commands, so it cannot keep the composite
        // alive (#750). Only a Constructed composite reconstructs, so its
        // population is already attached and the construct skips it.
        let parts = self.construct_parts();
        self.core
            .construct_after_destruct(admission, move |core| parts.run(core, || Ok(())))
    }

    /// Reports whether the composite is constructed.
    pub fn is_constructed(&self) -> bool {
        self.core.is_constructed()
    }

    /// Returns the current parent identity, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.core.parent_id()
    }

    /// Reports whether this composite can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.core.can_select()
    }

    /// Selects this composite through its owning selectable parent.
    pub fn select(&self) {
        self.core.select_via_parent();
    }

    /// Reports whether this composite can deselect itself through its parent.
    pub fn can_deselect(&self) -> bool {
        self.core.can_deselect()
    }

    /// Deselects this composite through its owning selectable parent.
    pub fn deselect(&self) {
        self.core.deselect_via_parent();
    }

    /// Reports whether this composite is current in its parent.
    pub fn is_current(&self) -> bool {
        self.core.is_selected()
    }

    /// Marks the composite as expanded.
    pub fn expand(&self) {
        self.core.set_expanded(true);
    }

    /// Marks the composite as collapsed.
    pub fn collapse(&self) {
        self.core.set_expanded(false);
    }

    /// Toggles the composite's expanded state.
    pub fn toggle_expansion(&self) {
        self.core.toggle_expanded();
    }

    /// Reports whether the composite is expanded.
    pub fn is_expanded(&self) -> bool {
        self.core.is_expanded()
    }

    /// Returns the stable command that selects this composite through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.commands_set().select()
    }

    /// Returns the stable command that deselects this composite through its parent.
    pub fn deselect_command(&self) -> RelayCommand {
        self.commands_set().deselect()
    }

    /// Returns the inert baseline next-sibling command.
    pub fn select_next_command(&self) -> RelayCommand {
        self.commands_set().select_next()
    }

    /// Returns the inert baseline previous-sibling command.
    pub fn select_previous_command(&self) -> RelayCommand {
        self.commands_set().select_previous()
    }

    /// Returns the stable command that reconstructs this composite and its children.
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.commands_set().reconstruct()
    }

    /// Publishes a committed `current` change, if there is one.
    fn publish_current(&self, commit: Option<CurrentCommit<T>>) -> VmxResult<()> {
        commit.map_or(Ok(()), |commit| self.selection.publish(&self.core, commit))
    }
}

impl<T: VmNode, D: Dispatcher> VmCollection<T> for CompositeVm<T, D> {
    fn items(&self) -> Vec<T> {
        CompositeVm::items(self)
    }
    fn get(&self, index: usize) -> Option<T> {
        CompositeVm::get(self, index)
    }
    fn len(&self) -> usize {
        CompositeVm::len(self)
    }
    fn is_empty(&self) -> bool {
        CompositeVm::is_empty(self)
    }
    fn add(&self, item: T) -> VmxResult<()> {
        CompositeVm::add(self, item)
    }
    fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        CompositeVm::insert(self, index, item)
    }
    fn remove(&self, item: &T) -> VmxResult<()> {
        CompositeVm::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<T> {
        CompositeVm::remove_at(self, index)
    }
    fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        CompositeVm::replace(self, index, item)
    }
    fn clear(&self) -> VmxResult<()> {
        CompositeVm::clear(self)
    }
    fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        CompositeVm::move_item(self, from_index, to_index)
    }
    fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        CompositeVm::batch_update(self, action);
    }
}

impl<T: VmNode, D: Dispatcher> SelectableVmCollection<T> for CompositeVm<T, D> {
    fn current(&self) -> Option<T> {
        CompositeVm::current(self)
    }
    fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        CompositeVm::set_current(self, item)
    }
    fn select_component(&self, item: &T) -> VmxResult<()> {
        CompositeVm::select_component(self, item)
    }
    fn deselect_component(&self, item: &T) -> VmxResult<()> {
        CompositeVm::deselect_component(self, item)
    }
    fn can_select_component(&self, item: &T) -> bool {
        CompositeVm::can_select_component(self, item)
    }
}

impl<T: VmNode, D: Dispatcher> CompositeVm<T, D> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        &self.core
    }
}

impl<T: VmNode, D: Dispatcher> CompositeVm<T, D> {
    /// Registers `member` for depth-first disposal (spec/02 §7.1, ADR-0162).
    ///
    /// `dispose()` disposes this composite's children first and then the
    /// registered members in registration order, all before the composite
    /// publishes `Disposed` (ADR-0179). When a construct or destruct hook of
    /// the composite runs on another thread, the composite publishes `Disposed`
    /// first and disposes its children and then its members after that hook
    /// returns (spec/02 §2.4, LIFE-015). A member is not a child: registration
    /// sets no parent link, adds no selection state, and does not construct
    /// it. Clones of the composite share the registrations, and the composite
    /// keeps a clone of `member` until it is disposed, so a member must not
    /// hold the composite (#750). A composite dropped without `dispose()` frees
    /// its members: another owner can take them.
    ///
    /// A member registered once the composite's disposal began is disposed now,
    /// and its disposal result is returned. Registering a member twice keeps
    /// one registration.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipCycle`] when `member` is this composite (the same
    /// identity) or an owner above it, reached through container parents,
    /// hierarchy parents and member owners;
    /// [`VmxError::InconsistentParent`] when `member` has a container
    /// parent or another view model registered it (ADR-0403);
    /// [`VmxError::OwnershipTransactionInProgress`] when another ownership
    /// transaction holds `member`; the error of disposing a late member.
    pub fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
        self.core.own_member(member)
    }

    /// Returns the hot error stream for this container's deferred lifecycle
    /// failures. It carries every child failure that rolls the container back
    /// once its walk waits on a child still in flight (a background child, or
    /// one another thread is transitioning), whether the failure settles
    /// before or after `construct`/`destruct` returns. It also carries the
    /// container's own construct failure in a deferred reconstruct. A walk
    /// that never waits returns its failure to the caller as an `Err`. With
    /// async selection, a delivered selection whose publication fails reports
    /// that failure here, since no caller is waiting for it.
    pub fn background_errors(&self) -> crate::LifecycleErrorStream {
        self.core.background_errors()
    }
}

impl_component_family!(
    { T: VmNode, D: Dispatcher } CompositeVm<T, D>,
    publication,
    hand_own_member,
    hand_background_errors
);

impl<T: TreeNode, D: Dispatcher> TreeNode for CompositeVm<T, D> {
    /// Returns the children in order (spec/13 §2).
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(self.items().into_iter().map(TreeNodeRef::new).collect())
    }
}

impl<T: TreeNode, D: Dispatcher> CompositeVm<T, D> {
    /// Returns children as tree nodes.
    pub fn child_nodes(&self) -> Vec<T> {
        self.items()
    }

    /// Reports the composite's own expansion flag.
    ///
    /// [`walk_expanded`](crate::walk_expanded) does not read this flag. It
    /// reads [`TreeNode::expandable`], which a composite leaves at `None`.
    pub fn is_expanded_for_walk(&self) -> bool {
        self.core.is_expanded()
    }
}

impl<T: VmNode, D: Dispatcher> PartialEq for CompositeVm<T, D> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<T: VmNode, D: Dispatcher> Eq for CompositeVm<T, D> {}

type FilterPredicate<T> = Arc<dyn Fn(&T) -> bool + Send + Sync>;
type ScorePredicate<T> = Arc<dyn Fn(&T) -> Option<i32> + Send + Sync>;
type OrderFn<T> = Arc<dyn Fn(&T, &T) -> std::cmp::Ordering + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Policy applied when filtering hides the current item.
pub enum FilteredCursorPolicy {
    /// Clear the filtered current item.
    Clear,
    /// Select the first remaining visible item.
    SnapToFirst,
    /// Deprecated alias of [`Clear`](Self::Clear), with the same behavior.
    #[deprecated(
        since = "0.37.0",
        note = "behaves exactly like `Clear`; use `Clear` (ADR-0443)"
    )]
    PreserveIfVisible,
}

#[derive(Clone)]
/// A filtered or scored projection over a source [`CompositeVm`].
///
/// Predicate projections preserve source order. Scored projections order by
/// descending score with stable source-order ties. Disposal freezes a snapshot.
///
/// The projection subscribes to the source's membership changes. Each source
/// mutation, predicate change, [`refresh`](Self::refresh) and
/// [`refresh_scores`](Self::refresh_scores) reconciles the current item under
/// the cursor policy and then sends one [`changed`](Self::changed)
/// notification. A [`set_current`](Self::set_current) or move that changes
/// the current item also sends one (spec/06 §9, ADR-0207).
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::{
///     ComponentVm, CompositeVm, FilteredCompositeVm, FilteredCursorPolicy, MessageHub,
///     NullDispatcher,
/// };
///
/// let item = |value: i32| ComponentVm::with_model("item", value, MessageHub::new(), NullDispatcher::new());
/// let source = CompositeVm::new("source");
/// for value in [1, 2, 3] {
///     source.add(item(value)).unwrap();
/// }
/// let view = FilteredCompositeVm::with_cursor_policy(
///     source.clone(),
///     |item: &ComponentVm<i32>| item.model() % 2 == 1,
///     FilteredCursorPolicy::Clear,
/// );
/// assert!(view.current().is_none());
///
/// let changes = Arc::new(Mutex::new(0));
/// let sink = Arc::clone(&changes);
/// let _subscription = view.changed().subscribe(move |()| *sink.lock().unwrap() += 1);
/// source.add(item(5)).unwrap();
/// assert_eq!(*changes.lock().unwrap(), 1);
/// assert_eq!(view.visible_count(), 3);
/// ```
pub struct FilteredCompositeVm<T: VmNode, D: Dispatcher = NullDispatcher> {
    inner: Arc<FilteredInner<T, D>>,
}

struct FilteredInner<T: VmNode, D: Dispatcher> {
    source: CompositeVm<T, D>,
    predicate: Mutex<FilterPredicate<T>>,
    scorer: Mutex<Option<ScorePredicate<T>>>,
    /// The comparer that orders the visible items, or `None` for source order
    /// (ADR-0306).
    order: Mutex<Option<OrderFn<T>>>,
    current: Mutex<Option<T>>,
    cursor_policy: Mutex<FilteredCursorPolicy>,
    /// Whether next on the last visible item selects the first, and previous
    /// on the first selects the last. It defaults to `false` (spec/06 §9).
    wrap: Mutex<bool>,
    disposed: Mutex<bool>,
    frozen: Mutex<Vec<T>>,
    /// The projection of the last recompute. [`FilteredCompositeVm::visible`]
    /// returns it, so a predicate or score input change shows only after
    /// `refresh()` or `refresh_scores()` (COMP-061).
    visible: Mutex<Vec<T>>,
    /// Source membership seen at the last reconciliation.
    source_ids: Mutex<Vec<usize>>,
    changed: ValueStream<()>,
    /// Sends `()` after each projection recompute, once `current` is
    /// reconciled and before `changed`. It carries no items: a subscriber
    /// reads [`FilteredCompositeVm::visible`] (ADR-0305).
    visible_changed: ValueStream<()>,
    /// The source membership subscription. Its handler holds only a weak
    /// reference to this state, so the source never keeps the view alive.
    source_subscription: Mutex<Option<Subscription>>,
    /// `visible` and `current`, which announce on `visible_changed` and
    /// `changed`: native nodes (R15.1).
    natives: Natives,
}

/// The native nodes of [`FilteredCompositeVm`]: `visible` (also read by
/// `visible_count`) and `current`.
const VISIBLE: &str = "visible";
const FILTERED_CURRENT: &str = "current";
const FILTERED_NATIVES: &[&str] = &[VISIBLE, FILTERED_CURRENT];

impl<T: VmNode, D: Dispatcher> FilteredCompositeVm<T, D> {
    /// Returns the source composite's family discriminator.
    pub fn view_model_type(&self) -> ViewModelType {
        self.inner.source.view_model_type()
    }

    /// Creates a predicate-filtered projection with the
    /// [`SnapToFirst`](FilteredCursorPolicy::SnapToFirst) cursor policy.
    pub fn new<F>(source: CompositeVm<T, D>, predicate: F) -> Self
    where
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        Self::with_cursor_policy(source, predicate, FilteredCursorPolicy::SnapToFirst)
    }

    /// Creates a predicate-filtered projection with `cursor_policy`.
    ///
    /// The policy also sets the start state: under
    /// [`SnapToFirst`](FilteredCursorPolicy::SnapToFirst) the view starts on
    /// the first visible item, and under the other policies it starts with no
    /// current item.
    pub fn with_cursor_policy<F>(
        source: CompositeVm<T, D>,
        predicate: F,
        cursor_policy: FilteredCursorPolicy,
    ) -> Self
    where
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        Self::create(source, Arc::new(predicate), None, cursor_policy)
    }

    /// Returns the source composite's message hub.
    pub fn hub(&self) -> MessageHub {
        self.inner.source.hub()
    }

    /// Creates a projection that includes scored items in descending order,
    /// with the [`SnapToFirst`](FilteredCursorPolicy::SnapToFirst) cursor
    /// policy.
    pub fn scored<F>(source: CompositeVm<T, D>, scorer: F) -> Self
    where
        F: Fn(&T) -> Option<i32> + Send + Sync + 'static,
    {
        Self::scored_with_cursor_policy(source, scorer, FilteredCursorPolicy::SnapToFirst)
    }

    /// Creates a scored projection with `cursor_policy`, which also sets the
    /// start state as in [`with_cursor_policy`](Self::with_cursor_policy).
    pub fn scored_with_cursor_policy<F>(
        source: CompositeVm<T, D>,
        scorer: F,
        cursor_policy: FilteredCursorPolicy,
    ) -> Self
    where
        F: Fn(&T) -> Option<i32> + Send + Sync + 'static,
    {
        Self::create(
            source,
            Arc::new(|_| true),
            Some(Arc::new(scorer)),
            cursor_policy,
        )
    }

    /// Orders the visible items by `compare` from the start, and returns the
    /// view.
    ///
    /// Items that compare equal keep source order. On a scored view the order
    /// is descending score, then `compare`, then source order (ADR-0306).
    /// `compare` must implement a total order, because the standard sort may
    /// panic on one that does not.
    ///
    /// The start state matches a view built with an order: under
    /// [`SnapToFirst`](FilteredCursorPolicy::SnapToFirst) the first item of the
    /// ordered projection is current.
    ///
    /// Clones share one state, so this call can reach a view in use. There it is
    /// a projection recompute: it resets the current item to the start state
    /// and sends [`visible_changed`](Self::visible_changed) and then
    /// [`changed`](Self::changed). To keep a visible current item, call
    /// [`set_order`](Self::set_order) instead. A disposed view ignores the call
    /// (spec/06 §9).
    pub fn with_order<F>(self, compare: F) -> Self
    where
        F: Fn(&T, &T) -> std::cmp::Ordering + Send + Sync + 'static,
    {
        if *lock(&self.inner.disposed) {
            return self;
        }
        replace_locked(&self.inner.order, Some(Arc::new(compare)));
        replace_locked(&self.inner.current, None);
        self.recompute();
        self
    }

    fn create(
        source: CompositeVm<T, D>,
        predicate: FilterPredicate<T>,
        scorer: Option<ScorePredicate<T>>,
        cursor_policy: FilteredCursorPolicy,
    ) -> Self {
        let filtered = Self {
            inner: Arc::new(FilteredInner {
                source,
                predicate: Mutex::new(predicate),
                scorer: Mutex::new(scorer),
                order: Mutex::new(None),
                current: Mutex::new(None),
                cursor_policy: Mutex::new(cursor_policy),
                wrap: Mutex::new(false),
                disposed: Mutex::new(false),
                frozen: Mutex::new(Vec::new()),
                visible: Mutex::new(Vec::new()),
                source_ids: Mutex::new(Vec::new()),
                changed: ValueStream::hot(()),
                visible_changed: ValueStream::hot(()),
                source_subscription: Mutex::new(None),
                natives: Natives::default(),
            }),
        };
        filtered.reconcile_current();
        let state = Arc::downgrade(&filtered.inner);
        let owner_id = filtered.inner.source.id();
        let subscription = filtered
            .inner
            .source
            .collection_changed()
            .subscribe(move |message| {
                let membership = matches!(message, Message::CollectionChanged(change)
                    if change.sender_id == owner_id && change.property_name == "items");
                if !membership {
                    return;
                }
                if let Some(inner) = state.upgrade() {
                    Self { inner }.recompute();
                }
            });
        replace_locked(&filtered.inner.source_subscription, Some(subscription));
        filtered
    }

    /// Returns the hot change stream.
    ///
    /// It sends `()` once after each source membership change, predicate
    /// change, [`set_order`](Self::set_order), [`clear_order`](Self::clear_order),
    /// [`refresh`](Self::refresh) and [`refresh_scores`](Self::refresh_scores),
    /// and once for each [`set_current`](Self::set_current),
    /// [`move_next_visible`](Self::move_next_visible),
    /// [`move_previous_visible`](Self::move_previous_visible),
    /// [`move_first_visible`](Self::move_first_visible) or
    /// [`move_last_visible`](Self::move_last_visible) call that changes the
    /// current item. A subscriber reads the new state from
    /// [`visible`](Self::visible) and [`current`](Self::current).
    /// [`dispose`](Self::dispose) completes the stream.
    ///
    /// A notification caused by a source mutation runs inside that mutation,
    /// before the source hub's `CollectionChanged`. A subscriber that mutates
    /// the source membership there gets
    /// [`VmxError::OwnershipTransactionInProgress`].
    pub fn changed(&self) -> ReadOnlyValueStream<()> {
        self.inner.changed.clone().into()
    }

    /// Returns the paging-source stream. It sends `()` once after each
    /// projection recompute, the same triggers as [`changed`](Self::changed)
    /// except for [`set_current`](Self::set_current), which moves the cursor
    /// without changing the projection. The send comes after `current` is
    /// reconciled and before `changed`, so a subscriber reads the new
    /// [`visible`](Self::visible) list. A pager made with
    /// [`PagedComposition::from_filtered`](crate::PagedComposition::from_filtered)
    /// subscribes here. [`dispose`](Self::dispose) completes the stream.
    pub fn visible_changed(&self) -> ReadOnlyValueStream<()> {
        self.inner.visible_changed.clone().into()
    }

    /// Returns a reader of the projection that holds the view weakly. The
    /// reader returns `None` once the view is gone, so a subscriber that
    /// outlives the view does not keep it alive.
    pub(crate) fn visible_reader(&self) -> impl Fn() -> Option<Vec<T>> + Send + Sync + 'static {
        let state = Arc::downgrade(&self.inner);
        move || state.upgrade().map(|inner| Self { inner }.visible())
    }

    /// Returns the visible projection of the last recompute, or the frozen
    /// disposed snapshot.
    ///
    /// The items that pass the predicate are ordered by descending score on a
    /// scored view, then by the comparer when one is set, then by source order.
    /// A source membership change shows at once. A predicate or score input
    /// change shows only after [`refresh`](Self::refresh) or
    /// [`refresh_scores`](Self::refresh_scores), so `visible()` and
    /// [`current`](Self::current) always agree (COMP-061).
    pub fn visible(&self) -> Vec<T> {
        self.inner.natives.track(VISIBLE);
        if *lock(&self.inner.disposed) {
            return lock(&self.inner.frozen).clone();
        }
        self.reconcile_if_source_changed();
        lock(&self.inner.visible).clone()
    }

    /// Computes the projection from the source, the current predicate and
    /// scorer, and `order`. Only a recompute stores it.
    fn compute_visible(&self, order: Option<&OrderFn<T>>) -> Vec<T> {
        let predicate = lock(&self.inner.predicate).clone();
        let scorer = lock(&self.inner.scorer).clone();
        let mut indexed = self
            .inner
            .source
            .peek_items()
            .into_iter()
            .enumerate()
            .filter(|(_, item)| predicate(item))
            .filter_map(|(index, item)| match &scorer {
                Some(score) => score(&item).map(|score| (index, Some(score), item)),
                None => Some((index, None, item)),
            })
            .collect::<Vec<_>>();
        if scorer.is_some() || order.is_some() {
            // Without a scorer every score is `None`, so the score key ties.
            indexed.sort_by(
                |(left_index, left_score, left_item), (right_index, right_score, right_item)| {
                    right_score
                        .cmp(left_score)
                        .then_with(|| match order {
                            Some(compare) => compare(left_item, right_item),
                            None => std::cmp::Ordering::Equal,
                        })
                        .then_with(|| left_index.cmp(right_index))
                },
            );
        }
        indexed.into_iter().map(|(_, _, item)| item).collect()
    }

    /// Returns the number of visible items.
    pub fn visible_count(&self) -> usize {
        self.visible().len()
    }

    /// Returns the current visible item.
    ///
    /// A source membership change reconciles the selection under the cursor
    /// policy when the source publishes it (COMP-032, COMP-033). A read also
    /// reconciles a membership change that published nothing, such as one
    /// after the source's disposal closed its publication. An explicit clear
    /// stays cleared until the next source change, predicate change, or
    /// refresh.
    pub fn current(&self) -> Option<T> {
        self.inner.natives.track(FILTERED_CURRENT);
        self.reconcile_if_source_changed();
        lock(&self.inner.current).clone()
    }

    /// Applies a source membership change that no reconciliation has seen
    /// yet, so a later explicit assignment is not undone by it.
    fn reconcile_if_source_changed(&self) {
        if !*lock(&self.inner.disposed) && *lock(&self.inner.source_ids) != self.source_member_ids()
        {
            self.reconcile_current();
        }
    }

    fn source_member_ids(&self) -> Vec<usize> {
        self.inner
            .source
            .peek_items()
            .iter()
            .map(VmNode::id)
            .collect()
    }

    /// Assigns a visible current item or clears it.
    ///
    /// A change of the current item sends one [`changed`](Self::changed)
    /// notification; assigning the current item again sends none.
    pub fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        // R5.7, R16.7: inside an evaluation frame it returns the write error.
        mutation("FilteredCompositeVm::set_current", || {
            self.set_current_now(item)
        })
    }

    fn set_current_now(&self, item: Option<T>) -> VmxResult<()> {
        // A disposed projection stays frozen (disposal contract, DISP-006).
        if *lock(&self.inner.disposed) {
            return Ok(());
        }
        self.reconcile_if_source_changed();
        if let Some(item) = item.as_ref() {
            if !self
                .visible()
                .iter()
                .any(|candidate| same_node(candidate, item))
            {
                return Err(VmxError::NonChild);
            }
        }
        self.assign_current(item);
        Ok(())
    }

    /// Replaces the predicate, reconciles current selection, and sends one
    /// [`changed`](Self::changed) notification.
    pub fn set_predicate<F>(&self, predicate: F)
    where
        F: Fn(&T) -> bool + Send + Sync + 'static,
    {
        self.mutation("FilteredCompositeVm::set_predicate", || {
            replace_locked(&self.inner.predicate, Arc::new(predicate));
            self.recompute();
        });
    }

    /// A projection or cursor change, a library mutation (R5.7): refused
    /// inside an evaluation frame, where it changes nothing (R16.7), and
    /// inert on a disposed projection.
    fn mutation(&self, operation: &str, body: impl FnOnce()) {
        mutation_or(operation, (), || {
            if !*lock(&self.inner.disposed) {
                body();
            }
        });
    }

    /// Orders the visible items by `compare`, replacing any comparer, then
    /// reconciles current selection and sends one [`changed`](Self::changed)
    /// notification. Ordering hides no item, so the current item stays.
    ///
    /// Items that compare equal keep source order. On a scored view the order
    /// is descending score, then `compare`, then source order (ADR-0306). A
    /// disposed projection ignores the call.
    ///
    /// # Panics
    ///
    /// A panic of `compare` during this call resumes on the caller. The
    /// projection keeps its previous comparer, visible items and current item,
    /// and it sends nothing (ADR-0477).
    pub fn set_order<F>(&self, compare: F)
    where
        F: Fn(&T, &T) -> std::cmp::Ordering + Send + Sync + 'static,
    {
        self.mutation("FilteredCompositeVm::set_order", || {
            let compare: OrderFn<T> = Arc::new(compare);
            let source_ids = self.source_member_ids();
            // The comparer is stored only after it ordered the items.
            let visible = self.compute_visible(Some(&compare));
            replace_locked(&self.inner.order, Some(compare));
            replace_locked(&self.inner.source_ids, source_ids);
            self.publish_projection(self.install_projection(visible));
        });
    }

    /// Removes the comparer, so the visible items return to source order (or
    /// to descending score on a scored view). It reconciles current selection
    /// and sends one [`changed`](Self::changed) notification. A disposed
    /// projection ignores the call.
    pub fn clear_order(&self) {
        self.mutation("FilteredCompositeVm::clear_order", || {
            replace_locked(&self.inner.order, None);
            self.recompute();
        });
    }

    /// Sets the policy for a current item hidden by filtering. The next
    /// reconciliation applies it.
    pub fn set_cursor_policy(&self, policy: FilteredCursorPolicy) {
        if *lock(&self.inner.disposed) {
            return;
        }
        *lock(&self.inner.cursor_policy) = policy;
    }

    /// Re-evaluates visibility, reconciles current selection, and sends one
    /// [`changed`](Self::changed) notification. A predicate input change shows
    /// in [`visible`](Self::visible) only after this call (COMP-061).
    pub fn refresh(&self) {
        self.mutation("FilteredCompositeVm::refresh", || self.recompute());
    }

    /// Re-evaluates scores, reconciles current selection, and sends one
    /// [`changed`](Self::changed) notification. A score input change shows in
    /// [`visible`](Self::visible) only after this call.
    pub fn refresh_scores(&self) {
        self.mutation("FilteredCompositeVm::refresh_scores", || self.recompute());
    }

    /// Advances current within the visible projection. Past the last visible
    /// item it clamps, or with [`wrap`](Self::wrap) on it selects the first.
    /// With no current item, or a current item that is not visible, it selects
    /// the first visible item.
    ///
    /// Every move assigns through the same path as
    /// [`set_current`](Self::set_current), so it sends one
    /// [`changed`](Self::changed) notification only when the current item
    /// changes.
    pub fn move_next_visible(&self) {
        self.mutation("FilteredCompositeVm::move_next_visible", || {
            self.move_next_now();
        });
    }

    fn move_next_now(&self) {
        let visible = self.visible();
        if visible.is_empty() {
            self.assign_current(None);
            return;
        }
        let wrap = self.wrap();
        let next_index = self
            .current()
            .and_then(|current| visible.iter().position(|item| same_node(item, &current)))
            .map(|index| {
                if index + 1 < visible.len() {
                    index + 1
                } else if wrap {
                    0
                } else {
                    index
                }
            })
            .unwrap_or(0);
        self.assign_current(Some(visible[next_index].clone()));
    }

    /// Moves current backward within the visible projection. Before the first
    /// visible item it clamps, or with [`wrap`](Self::wrap) on it selects the
    /// last. The rules for a missing or hidden current item match
    /// [`move_next_visible`](Self::move_next_visible).
    pub fn move_previous_visible(&self) {
        self.mutation("FilteredCompositeVm::move_previous_visible", || {
            self.move_previous_now();
        });
    }

    fn move_previous_now(&self) {
        let visible = self.visible();
        if visible.is_empty() {
            self.assign_current(None);
            return;
        }
        let wrap = self.wrap();
        let previous_index = self
            .current()
            .and_then(|current| visible.iter().position(|item| same_node(item, &current)))
            .map(|index| {
                if index > 0 {
                    index - 1
                } else if wrap {
                    visible.len() - 1
                } else {
                    0
                }
            })
            .unwrap_or(0);
        self.assign_current(Some(visible[previous_index].clone()));
    }

    /// Selects the first visible item, or clears current when nothing is
    /// visible. A disposed projection ignores the call.
    ///
    /// ```
    /// use vmx::{ComponentVm, CompositeVm, FilteredCompositeVm, MessageHub, NullDispatcher};
    ///
    /// let item = |value: i32| {
    ///     ComponentVm::with_model("item", value, MessageHub::new(), NullDispatcher::new())
    /// };
    /// let source = CompositeVm::new("source");
    /// for value in [1, 2, 3, 4] {
    ///     source.add(item(value)).unwrap();
    /// }
    /// let view = FilteredCompositeVm::new(source, |item: &ComponentVm<i32>| item.model() % 2 == 0);
    ///
    /// // The visible items are 2 and 4.
    /// view.move_last_visible();
    /// assert_eq!(view.current().map(|vm| vm.model()), Some(4));
    /// view.move_first_visible();
    /// assert_eq!(view.current().map(|vm| vm.model()), Some(2));
    /// ```
    pub fn move_first_visible(&self) {
        self.mutation("FilteredCompositeVm::move_first_visible", || {
            let first = self.visible().first().cloned();
            self.assign_current(first);
        });
    }

    /// Selects the last visible item, or clears current when nothing is
    /// visible. A disposed projection ignores the call.
    pub fn move_last_visible(&self) {
        self.mutation("FilteredCompositeVm::move_last_visible", || {
            let last = self.visible().last().cloned();
            self.assign_current(last);
        });
    }

    /// Returns whether next on the last visible item selects the first, and
    /// previous on the first selects the last. The default is `false`, which
    /// clamps at the ends.
    pub fn wrap(&self) -> bool {
        *lock(&self.inner.wrap)
    }

    /// Sets whether the visible moves wrap at the ends. It sends no
    /// [`changed`](Self::changed) notification and moves no current item. On a
    /// disposed projection the value is stored and has no effect, because the
    /// moves already do nothing.
    pub fn set_wrap(&self, wrap: bool) {
        replace_locked(&self.inner.wrap, wrap);
    }

    /// Freezes the current visible projection for subsequent reads, releases
    /// the source subscription, and completes [`changed`](Self::changed) and
    /// [`visible_changed`](Self::visible_changed).
    pub fn dispose(&self) {
        self.mutation("FilteredCompositeVm::dispose", || self.dispose_now());
    }

    fn dispose_now(&self) {
        // Apply a source change no reconciliation has seen yet, so the frozen
        // `current` is a member of the frozen `visible`. A predicate input
        // change needs no reconciliation: `current` is always in the cached
        // projection, which only a recompute replaces.
        self.reconcile_if_source_changed();
        let visible = lock(&self.inner.visible).clone();
        replace_locked(&self.inner.frozen, visible);
        *lock(&self.inner.disposed) = true;
        self.inner.natives.release();
        let subscription = lock(&self.inner.source_subscription).take();
        drop(subscription);
        self.inner.visible_changed.dispose();
        self.inner.changed.dispose();
    }

    /// Computes and stores the projection, reconciles the current item, and
    /// publishes the change.
    fn recompute(&self) {
        if *lock(&self.inner.disposed) {
            return;
        }
        self.publish_projection(self.reconcile_current());
    }

    /// Publishes the paging-source stream and sends one change notification.
    /// `visible`, and `current` when the reconciliation moved it, commit before
    /// both sends (R15.2).
    fn publish_projection(&self, current_moved: bool) {
        let names = if current_moved {
            FILTERED_NATIVES
        } else {
            &FILTERED_NATIVES[..1]
        };
        self.inner.natives.publish(names, || {
            self.inner.visible_changed.send(());
            self.inner.changed.send(());
        });
    }

    /// Replaces the current item and sends one change notification when the
    /// item changes; `current` commits before it (R15.2). The replaced item
    /// is dropped after the lock is released.
    fn assign_current(&self, next: Option<T>) {
        let previous = {
            let mut current = lock(&self.inner.current);
            if same_optional_node(current.as_ref(), next.as_ref()) {
                return;
            }
            std::mem::replace(&mut *current, next)
        };
        drop(previous);
        self.inner
            .natives
            .publish(&[FILTERED_CURRENT], || self.inner.changed.send(()));
    }

    /// Computes the projection once, stores it as the cached `visible`, and
    /// reconciles `current` against it. The constructor, `with_order`, an
    /// unseen source change and every recompute except `set_order` reach this
    /// method. Returns whether `current` changed.
    fn reconcile_current(&self) -> bool {
        replace_locked(&self.inner.source_ids, self.source_member_ids());
        let order = lock(&self.inner.order).clone();
        let visible = self.compute_visible(order.as_ref());
        self.install_projection(visible)
    }

    /// Stores `visible` and reconciles `current` against it. Returns whether
    /// `current` changed.
    #[allow(deprecated)] // PreserveIfVisible is a deprecated alias of Clear (ADR-0443).
    fn install_projection(&self, visible: Vec<T>) -> bool {
        replace_locked(&self.inner.visible, visible.clone());
        let previous = lock(&self.inner.current).clone();
        let current_is_visible = previous
            .as_ref()
            .is_some_and(|current| visible.iter().any(|item| same_node(item, current)));
        if current_is_visible {
            return false;
        }
        let next = match *lock(&self.inner.cursor_policy) {
            FilteredCursorPolicy::Clear | FilteredCursorPolicy::PreserveIfVisible => None,
            FilteredCursorPolicy::SnapToFirst => visible.first().cloned(),
        };
        let changed = !same_optional_node(previous.as_ref(), next.as_ref());
        replace_locked(&self.inner.current, next);
        changed
    }
}

impl<T: VmNode, D: Dispatcher> ReadSource for FilteredCompositeVm<T, D> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        // `visible_count` reads the node of `visible`.
        let name = if name == "visible_count" {
            VISIBLE
        } else {
            name
        };
        self.inner
            .natives
            .track_read("FilteredCompositeVm", FILTERED_NATIVES, name)
    }
}

type ChildrenFactory<T> = Arc<dyn Fn() -> Vec<T> + Send + Sync>;

#[derive(Clone)]
/// A fluent builder for [`CompositeVm`] instances and initial children.
pub struct CompositeVmBuilder<T: VmNode, D: Dispatcher = NullDispatcher> {
    name: Option<String>,
    hint: Option<String>,
    hub: Option<MessageHub>,
    dispatcher: Option<D>,
    children: Option<ChildrenFactory<T>>,
    auto_construct_on_add: bool,
    async_selection: bool,
    current_selector: Option<CurrentSelector<T>>,
    destruct_order: ChildOrder,
    on_construct: Option<BuilderLifecycleHook>,
    on_destruct: Option<BuilderLifecycleHook>,
    on_current_changed: Option<CurrentChangedCallback<T>>,
}

impl<T: VmNode> Default for CompositeVmBuilder<T, NullDispatcher> {
    fn default() -> Self {
        Self {
            name: None,
            hint: Some(String::new()),
            hub: None,
            dispatcher: None,
            children: None,
            auto_construct_on_add: false,
            async_selection: false,
            current_selector: None,
            destruct_order: ChildOrder::Insertion,
            on_construct: None,
            on_destruct: None,
            on_current_changed: None,
        }
    }
}

impl<T: VmNode, D: Dispatcher> CompositeVmBuilder<T, D> {
    /// Sets the required composite name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the optional presentation hint.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Supplies the required message hub and dispatcher.
    pub fn services(mut self, hub: MessageHub, dispatcher: D) -> Self {
        self.hub = Some(hub);
        self.dispatcher = Some(dispatcher);
        self
    }

    /// Supplies the required initial-child factory.
    pub fn children<F>(mut self, children: F) -> Self
    where
        F: Fn() -> Vec<T> + Send + Sync + 'static,
    {
        self.children = Some(Arc::new(children));
        self
    }

    /// Configures construction of later additions.
    pub fn auto_construct_on_add(mut self, enabled: bool) -> Self {
        self.auto_construct_on_add = enabled;
        self
    }

    /// Configures dispatcher-based selection assignment. A delivered selection
    /// has no caller to return to: if its publication fails (a deferred dispose
    /// that fails), the error arrives on the built composite's
    /// `background_errors()`, once.
    pub fn async_selection(mut self, enabled: bool) -> Self {
        self.async_selection = enabled;
        self
    }

    /// Sets the order of the destruct and dispose walks (ADR-0161). The
    /// default is [`ChildOrder::Insertion`]; construct order is unchanged.
    pub fn destruct_order(mut self, order: ChildOrder) -> Self {
        self.destruct_order = order;
        self
    }

    /// Supplies the selector applied after construction.
    pub fn current<F>(mut self, selector: F) -> Self
    where
        F: Fn(Vec<T>) -> Option<T> + Send + Sync + 'static,
    {
        self.current_selector = Some(Arc::new(selector));
        self
    }

    /// Sets the optional construction hook (spec/10 §4). `build()` installs it
    /// with [`CompositeVm::on_construct`]; clones of this builder share it.
    pub fn on_construct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_construct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the optional destruction hook (spec/10 §4). `build()` installs it
    /// with [`CompositeVm::on_destruct`]; clones of this builder share it.
    pub fn on_destruct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_destruct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the callback that observes each change of the current child
    /// (spec/06 §3.2). `build()` installs it before the initial selection, so
    /// the initial selection is reported.
    pub fn on_current_changed<F>(mut self, callback: F) -> Self
    where
        F: Fn(Option<T>) + Send + Sync + 'static,
    {
        self.on_current_changed = Some(Arc::new(callback));
        self
    }

    /// Validates required fields and creates the composite.
    ///
    /// The built composite has no children. Its first `construct()` calls
    /// the children factory once and attaches the result (spec/06 §1,
    /// ADR-0204); a factory error such as a duplicate child comes from that
    /// `construct()`.
    pub fn build(self) -> VmxResult<CompositeVm<T, D>> {
        let name = self
            .name
            .ok_or_else(|| VmxError::BuilderValidation("name is required".to_string()))?;
        let children = self
            .children
            .ok_or_else(|| VmxError::BuilderValidation("children is required".to_string()))?;
        let hub = self
            .hub
            .ok_or_else(|| VmxError::BuilderValidation("hub is required".to_string()))?;
        let dispatcher = self
            .dispatcher
            .ok_or_else(|| VmxError::BuilderValidation("dispatcher is required".to_string()))?;
        let vm = CompositeVm::with_destruct_order(name, hub, dispatcher, self.destruct_order);
        if let Some(hint) = self.hint {
            vm.core.set_hint(hint);
        }
        vm.set_auto_construct_on_add(self.auto_construct_on_add);
        vm.set_async_selection(self.async_selection);
        if let Some(selector) = self.current_selector {
            vm.set_current_selector(move |items| selector(items));
        }
        if let Some(hook) = self.on_construct {
            vm.on_construct(move || (*lock(&hook))());
        }
        if let Some(hook) = self.on_destruct {
            vm.on_destruct(move || (*lock(&hook))());
        }
        if let Some(callback) = self.on_current_changed {
            vm.on_current_changed(move |current| callback(current));
        }
        *lock(&vm.population) = Some(children);
        Ok(vm)
    }
}

impl<T: VmNode> CompositeVm<T, NullDispatcher> {
    /// Returns a composite builder configured for null dispatch.
    pub fn builder() -> CompositeVmBuilder<T, NullDispatcher> {
        CompositeVmBuilder::default()
    }

    /// Creates a composite from an options value.
    pub fn create(options: CompositeVmOptions<T>) -> VmxResult<Self> {
        let mut builder = Self::builder();
        if let Some(name) = options.name {
            builder = builder.name(name);
        }
        if let Some(hint) = options.hint {
            builder = builder.hint(hint);
        }
        if let Some(children) = options.children {
            builder = builder.children(move || children.clone());
        }
        builder
            .services(options.hub, options.dispatcher)
            .auto_construct_on_add(options.auto_construct_on_add)
            .destruct_order(options.destruct_order)
            .build()
    }
}

/// Options for creating a null-dispatcher [`CompositeVm`].
pub struct CompositeVmOptions<T: VmNode> {
    /// Optional name; validation fails when omitted.
    pub name: Option<String>,
    /// Optional presentation hint.
    pub hint: Option<String>,
    /// Message hub shared with the child collection.
    pub hub: MessageHub,
    /// Dispatcher used for foreground work.
    pub dispatcher: NullDispatcher,
    /// Optional initial children; validation fails when omitted.
    pub children: Option<Vec<T>>,
    /// Whether later additions auto-construct.
    pub auto_construct_on_add: bool,
    /// The order of the destruct and dispose walks; use
    /// [`ChildOrder::Insertion`] for the default.
    pub destruct_order: ChildOrder,
}

impl<T: VmNode> CompositeVmOptions<T> {
    /// Returns options with the required name, children and hub. The other
    /// fields take the builder defaults: no hint, `NullDispatcher`, no
    /// auto-construct on add and insertion order. Change a field with struct
    /// update syntax: `CompositeVmOptions { hint: Some(h), ..CompositeVmOptions::new(n, c, hub) }`.
    pub fn new(name: impl Into<String>, children: Vec<T>, hub: MessageHub) -> Self {
        Self {
            name: Some(name.into()),
            hint: None,
            hub,
            dispatcher: NullDispatcher::new(),
            children: Some(children),
            auto_construct_on_add: false,
            destruct_order: ChildOrder::Insertion,
        }
    }
}

type ModelFactory<M> = Arc<dyn Fn() -> Vec<M> + Send + Sync>;
type ChildModelMapper<M, T> = Arc<dyn Fn(M) -> T + Send + Sync>;

#[derive(Clone)]
/// A composite that materializes child view models from child models on first construction.
///
/// The projection commits once. The first construct that commits maps the model
/// factory's output to children inside the construct transition, after the
/// construct hook, and attaches and constructs them as one population (spec/06
/// §5, §6). A failed projection keeps the factory for the next construct, and a
/// construct on a disposed composite projects nothing.
pub struct ModeledCompositeVm<
    M: Clone + PartialEq + Send + Sync + 'static,
    T: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    inner: CompositeVm<T, D>,
    /// The model type, which the projection in `inner` carries.
    _model: std::marker::PhantomData<M>,
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    ModeledCompositeVm<M, T, D>
{
    /// Returns the modeled composite family discriminator.
    pub fn view_model_type(&self) -> ViewModelType {
        self.inner.view_model_type()
    }

    /// Returns the stable composite identity.
    pub fn id(&self) -> usize {
        self.inner.id()
    }

    /// Returns the immutable composite name.
    pub fn name(&self) -> String {
        self.inner.name()
    }

    /// Returns the immutable presentation hint.
    pub fn hint(&self) -> String {
        self.inner.hint()
    }

    /// Creates a modeled composite from model and mapping factories. A mapper that
    /// panics fails the population (ADR-0288).
    pub fn new<F, G>(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        children_models: F,
        child_model_to_child_view_model: G,
    ) -> Self
    where
        F: Fn() -> Vec<M> + Send + Sync + 'static,
        G: Fn(M) -> T + Send + Sync + 'static,
    {
        Self::with_projection(
            CompositeVm::with_services(name, hub, dispatcher),
            Arc::new(children_models),
            Arc::new(child_model_to_child_view_model),
        )
    }

    /// Makes `children_models`, mapped through `mapper`, the population of
    /// `inner`. The first construct projects it and constructs its children
    /// inside the population (spec/06 §1, §5; COMP-040).
    fn with_projection(
        inner: CompositeVm<T, D>,
        children_models: ModelFactory<M>,
        mapper: ChildModelMapper<M, T>,
    ) -> Self {
        crate::reactive::set_class(&inner.core, "ModeledCompositeVm");
        let owner = inner.ownership.handle();
        let children: ChildrenFactory<T> = Arc::new(move || {
            let mut projected = Vec::new();
            for model in children_models() {
                match catch_unwind(AssertUnwindSafe(|| mapper(model))) {
                    Ok(child) => projected.push(child),
                    Err(payload) => {
                        // A panicking projector fails the population: the
                        // children it already projected that nobody owns are
                        // disposed before the panic resumes (spec/06 §6, ADR-0288).
                        let candidates = projected.iter().map(PopulationCandidate::new).collect();
                        dispose_unowned_candidates(&owner, candidates);
                        resume_unwind(payload)
                    }
                }
            }
            projected
        });
        *lock(&inner.population) = Some(children);
        inner.projected.store(true, Ordering::Release);
        Self {
            inner,
            _model: std::marker::PhantomData,
        }
    }

    /// Returns a fluent modeled-composite builder.
    pub fn builder() -> ModeledCompositeVmBuilder<M, T, D> {
        ModeledCompositeVmBuilder::default()
    }

    /// Returns the materialized child snapshot.
    pub fn items(&self) -> Vec<T> {
        self.inner.items()
    }

    /// Returns the local collection-change stream of the children (see
    /// [`CompositeVm::collection_changed`]).
    pub fn collection_changed(&self) -> MessageStream {
        self.inner.collection_changed()
    }

    /// Replaces the hook invoked during construction, including the construct
    /// phase of `reconstruct` (spec/02 §2.2, ADR-0203). It runs as
    /// [`CompositeVm::on_construct`] does, before the children are projected
    /// and constructed (spec/06 §5). The hook must not capture this composite
    /// (#750).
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

    /// Replaces the hook invoked during destruction, including the destruct
    /// phase of `reconstruct` (spec/02 §2.2, ADR-0203). The hook must not
    /// capture this composite (#750).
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

    /// Replaces the hook invoked during disposal (spec/02 §2.2, ADR-0203).
    /// The hook must not capture this composite (#750).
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

    /// Returns the child at `index`, if materialized.
    pub fn get(&self, index: usize) -> Option<T> {
        self.inner.get(index)
    }

    /// Returns the number of materialized children.
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    /// Reports whether no children are materialized.
    pub fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }

    /// Returns the current child, if selected.
    pub fn current(&self) -> Option<T> {
        self.inner.current()
    }

    /// Assigns a materialized child as current or clears selection.
    pub fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        self.inner.set_current(item)
    }

    /// Selects a constructed materialized child.
    pub fn select_component(&self, item: &T) -> VmxResult<()> {
        self.inner.select_component(item)
    }

    /// Constructs the composite. The first construct that commits projects the
    /// model factory's output once, inside the construct transition and after
    /// the construct hook, and attaches and constructs the children as one
    /// population (spec/06 §5, §6). A construct on a disposed composite projects
    /// nothing.
    pub fn construct(&self) -> VmxResult<()> {
        self.inner.construct()
    }

    /// Returns the current lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.inner.status()
    }

    /// Reconstructs the already-materialized composite.
    pub fn reconstruct(&self) -> VmxResult<()> {
        self.inner.reconstruct()
    }

    /// Reports whether the composite is constructed.
    pub fn is_constructed(&self) -> bool {
        self.inner.is_constructed()
    }

    /// Returns the current parent identity, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.inner.parent_id()
    }

    /// Borrows the composite that holds the children. Clone it to build a
    /// filter or a forwarding decorator; a clone shares the same children.
    pub fn as_composite(&self) -> &CompositeVm<T, D> {
        &self.inner
    }

    /// Appends a child, atomically transferring it from any previous parent.
    ///
    /// A child added before the first `construct()` stays ahead of the model
    /// children, as with a `CompositeVm` built with a `children` factory.
    pub fn add(&self, item: T) -> VmxResult<()> {
        self.inner.add(item)
    }

    /// Inserts a child at `index` with atomic ownership transfer.
    pub fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        self.inner.insert(index, item)
    }

    /// Removes a child, clearing ownership and current selection if needed.
    pub fn remove(&self, item: &T) -> VmxResult<()> {
        self.inner.remove(item)
    }

    /// Removes and returns the child at `index`.
    ///
    /// The returned child is copied after the removal is published and the
    /// membership gate is released, so its `Clone` runs with no gate held
    /// (#1925).
    pub fn remove_at(&self, index: usize) -> VmxResult<T> {
        self.inner.remove_at(index)
    }

    /// Replaces and returns a child using atomic ownership transfer.
    pub fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        self.inner.replace(index, item)
    }

    /// Clears all children, ownership links, and current selection.
    ///
    /// Returns [`VmxError::Disposed`] after disposal. Returns
    /// [`VmxError::OwnershipTransactionInProgress`] at once, and changes
    /// nothing, while a membership transaction of this composite is open on
    /// any thread (spec/06 §4.2, ADR-0187).
    pub fn clear(&self) -> VmxResult<()> {
        self.inner.clear()
    }

    /// Moves a child without changing its ownership or selection state.
    pub fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        self.inner.move_item(from_index, to_index)
    }

    /// Coalesces child-collection notifications produced by `action`.
    ///
    /// The outermost batch's `Reset` is sent while this composite holds its
    /// membership transaction, or after the open one ends (spec/06 §4.1,
    /// ADR-0266).
    pub fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        self.inner.batch_update(action);
    }

    /// Makes the children equal a snapshot, matched by key; see
    /// [`CompositeVm::reconcile`].
    pub fn reconcile<I, K>(
        &self,
        items: &[I],
        item_key: impl Fn(&I) -> K,
        child_key: impl Fn(&T) -> K,
        create: impl FnMut(&I) -> VmxResult<T>,
        update: impl FnMut(&T, &I) -> VmxResult<()>,
    ) -> VmxResult<()>
    where
        K: Eq + Hash,
    {
        self.inner
            .reconcile(items, item_key, child_key, create, update)
    }

    /// Selects this composite through its owning selectable parent.
    pub fn select(&self) {
        self.inner.select();
    }

    /// Deselects this composite through its owning selectable parent.
    pub fn deselect(&self) {
        self.inner.deselect();
    }

    /// Reports whether this composite can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.inner.can_select()
    }

    /// Reports whether this composite can deselect itself through its parent.
    pub fn can_deselect(&self) -> bool {
        self.inner.can_deselect()
    }

    /// Deselects `item`, rejecting values that are not current. Refusals
    /// follow [`Self::set_current`] for `None`.
    pub fn deselect_component(&self, item: &T) -> VmxResult<()> {
        self.inner.deselect_component(item)
    }

    /// Reports whether [`Self::select_component`] would succeed now: `item` is
    /// an admitted, constructed child, no disposal is pending, the composite
    /// is not `Destructing`, and this thread is not inside its own
    /// uncommitted membership transaction of the composite (spec/06 §3.1).
    pub fn can_select_component(&self, item: &T) -> bool {
        self.inner.can_select_component(item)
    }

    /// Sets the callback invoked after effective current changes.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_current_changed<F>(&self, callback: F)
    where
        F: Fn(Option<T>) + Send + Sync + 'static,
    {
        self.inner.on_current_changed(callback);
    }

    /// Sets the selector applied after children construct.
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn set_current_selector<F>(&self, selector: F)
    where
        F: Fn(Vec<T>) -> Option<T> + Send + Sync + 'static,
    {
        self.inner.set_current_selector(selector)
    }

    /// Controls whether selection assignments use the dispatcher. A delivered
    /// selection has no caller to return to: if its publication fails (a
    /// deferred dispose that fails), the error arrives on
    /// [`CompositeVm::background_errors`], once.
    pub fn set_async_selection(&self, enabled: bool) {
        self.inner.set_async_selection(enabled);
    }

    /// Reports whether this composite is current in its parent.
    pub fn is_current(&self) -> bool {
        self.inner.is_current()
    }

    /// Controls construction of additions to a constructed composite.
    pub fn set_auto_construct_on_add(&self, enabled: bool) {
        self.inner.set_auto_construct_on_add(enabled);
    }

    /// Clears selection and destructs all children, in collection order or,
    /// with [`ChildOrder::Reverse`], from the last child to the first.
    ///
    /// The clear opens no membership transaction and is never refused, so it
    /// also runs while another thread holds one, inside this composite's own
    /// transaction, and while disposal is deferred (spec/06 §5). A disposal
    /// that `on_current_changed(None)` requests is deferred until the clear's
    /// publication ends.
    pub fn destruct(&self) -> VmxResult<()> {
        self.inner.destruct()
    }

    /// Disposes all children and returns the first encountered error.
    ///
    /// Children are disposed in the composite's [`ChildOrder`], each before
    /// the composite publishes `Disposed`. When a construct or destruct hook of
    /// the composite runs on another thread, the composite publishes `Disposed`
    /// first. It disposes no child until that hook returns (LIFE-015). A
    /// second `dispose()` returns `Ok(())` at once.
    pub fn dispose(&self) -> VmxResult<()> {
        self.inner.dispose()
    }

    /// Marks the composite as expanded.
    pub fn expand(&self) {
        self.inner.expand();
    }

    /// Marks the composite as collapsed.
    pub fn collapse(&self) {
        self.inner.collapse();
    }

    /// Toggles the composite's expanded state.
    pub fn toggle_expansion(&self) {
        self.inner.toggle_expansion();
    }

    /// Reports whether the composite is expanded.
    pub fn is_expanded(&self) -> bool {
        self.inner.is_expanded()
    }

    /// Returns the stable command that selects this composite through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.inner.select_command()
    }

    /// Returns the stable command that deselects this composite through its parent.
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

    /// Returns the stable command that reconstructs this composite and its children.
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.inner.reconstruct_command()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: TreeNode, D: Dispatcher> TreeNode
    for ModeledCompositeVm<M, T, D>
{
    /// Returns the children in order (spec/13 §2).
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(self.items().into_iter().map(TreeNodeRef::new).collect())
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    ModeledCompositeVm<M, T, D>
{
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        self.inner.node_core()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    ModeledCompositeVm<M, T, D>
{
    /// Registers `member` for depth-first disposal, as
    /// [`CompositeVm::own_member`] does.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipCycle`] when `member` is this composite (the same
    /// identity) or an owner above it, reached through container parents,
    /// hierarchy parents and member owners;
    /// [`VmxError::InconsistentParent`] when `member` has a container
    /// parent or another view model registered it (ADR-0403);
    /// [`VmxError::OwnershipTransactionInProgress`] when another ownership
    /// transaction holds `member`; the error of disposing a late member.
    pub fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
        self.inner.own_member(member)
    }

    /// Returns the hot error stream for this container's deferred lifecycle
    /// failures. It carries every child failure that rolls the container back
    /// once its walk waits on a child still in flight (a background child, or
    /// one another thread is transitioning), whether the failure settles
    /// before or after `construct`/`destruct` returns. It also carries the
    /// container's own construct failure in a deferred reconstruct. A walk
    /// that never waits returns its failure to the caller as an `Err`. With
    /// async selection, a delivered selection whose publication fails reports
    /// that failure here, since no caller is waiting for it.
    pub fn background_errors(&self) -> crate::LifecycleErrorStream {
        self.inner.background_errors()
    }
}

impl_component_family!(
    { M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher } ModeledCompositeVm<M, T, D>,
    wrapped,
    publication,
    hand_own_member,
    hand_background_errors
);

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher> PartialEq
    for ModeledCompositeVm<M, T, D>
{
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher> Eq
    for ModeledCompositeVm<M, T, D>
{
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher> VmCollection<T>
    for ModeledCompositeVm<M, T, D>
{
    fn items(&self) -> Vec<T> {
        ModeledCompositeVm::items(self)
    }
    fn get(&self, index: usize) -> Option<T> {
        ModeledCompositeVm::get(self, index)
    }
    fn len(&self) -> usize {
        ModeledCompositeVm::len(self)
    }
    fn is_empty(&self) -> bool {
        ModeledCompositeVm::is_empty(self)
    }
    fn add(&self, item: T) -> VmxResult<()> {
        ModeledCompositeVm::add(self, item)
    }
    fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        ModeledCompositeVm::insert(self, index, item)
    }
    fn remove(&self, item: &T) -> VmxResult<()> {
        ModeledCompositeVm::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<T> {
        ModeledCompositeVm::remove_at(self, index)
    }
    fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        ModeledCompositeVm::replace(self, index, item)
    }
    fn clear(&self) -> VmxResult<()> {
        ModeledCompositeVm::clear(self)
    }
    fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        ModeledCompositeVm::move_item(self, from_index, to_index)
    }
    fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        ModeledCompositeVm::batch_update(self, action);
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    SelectableVmCollection<T> for ModeledCompositeVm<M, T, D>
{
    fn current(&self) -> Option<T> {
        ModeledCompositeVm::current(self)
    }
    fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        ModeledCompositeVm::set_current(self, item)
    }
    fn select_component(&self, item: &T) -> VmxResult<()> {
        ModeledCompositeVm::select_component(self, item)
    }
    fn deselect_component(&self, item: &T) -> VmxResult<()> {
        ModeledCompositeVm::deselect_component(self, item)
    }
    fn can_select_component(&self, item: &T) -> bool {
        ModeledCompositeVm::can_select_component(self, item)
    }
}

#[derive(Clone)]
/// A fluent builder for [`ModeledCompositeVm`].
pub struct ModeledCompositeVmBuilder<
    M: Clone + PartialEq + Send + Sync + 'static,
    T: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    name: Option<String>,
    hint: Option<String>,
    hub: Option<MessageHub>,
    dispatcher: Option<D>,
    children_models: Option<ModelFactory<M>>,
    child_model_to_child_view_model: Option<ChildModelMapper<M, T>>,
    async_selection: bool,
    current_selector: Option<CurrentSelector<T>>,
    destruct_order: ChildOrder,
    on_construct: Option<BuilderLifecycleHook>,
    on_destruct: Option<BuilderLifecycleHook>,
    on_current_changed: Option<CurrentChangedCallback<T>>,
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher> Default
    for ModeledCompositeVmBuilder<M, T, D>
{
    fn default() -> Self {
        Self {
            name: None,
            hint: Some(String::new()),
            hub: None,
            dispatcher: None,
            children_models: None,
            child_model_to_child_view_model: None,
            async_selection: false,
            current_selector: None,
            destruct_order: ChildOrder::Insertion,
            on_construct: None,
            on_destruct: None,
            on_current_changed: None,
        }
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    ModeledCompositeVmBuilder<M, T, D>
{
    /// Sets the required composite name.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Sets the optional presentation hint.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Supplies the required message hub and dispatcher.
    pub fn services(mut self, hub: MessageHub, dispatcher: D) -> Self {
        self.hub = Some(hub);
        self.dispatcher = Some(dispatcher);
        self
    }

    /// Supplies the required child-model factory.
    pub fn children_models<F>(mut self, children_models: F) -> Self
    where
        F: Fn() -> Vec<M> + Send + Sync + 'static,
    {
        self.children_models = Some(Arc::new(children_models));
        self
    }

    /// Supplies the required model-to-view-model mapper. A mapper that panics fails
    /// the population (ADR-0288).
    pub fn child_model_to_child_view_model<G>(mut self, mapper: G) -> Self
    where
        G: Fn(M) -> T + Send + Sync + 'static,
    {
        self.child_model_to_child_view_model = Some(Arc::new(mapper));
        self
    }

    /// Configures dispatcher-based selection assignment. A delivered selection
    /// has no caller to return to: if its publication fails (a deferred dispose
    /// that fails), the error arrives on the built composite's
    /// `background_errors()`, once.
    pub fn async_selection(mut self, enabled: bool) -> Self {
        self.async_selection = enabled;
        self
    }

    /// Sets the order of the destruct and dispose walks (ADR-0161). The
    /// default is [`ChildOrder::Insertion`]; construct order is unchanged.
    pub fn destruct_order(mut self, order: ChildOrder) -> Self {
        self.destruct_order = order;
        self
    }

    /// Supplies the selector applied after child construction.
    pub fn current<F>(mut self, selector: F) -> Self
    where
        F: Fn(Vec<T>) -> Option<T> + Send + Sync + 'static,
    {
        self.current_selector = Some(Arc::new(selector));
        self
    }

    /// Sets the optional construction hook (spec/10 §4). `build()` installs it
    /// with [`CompositeVm::on_construct`]; clones of this builder share it.
    pub fn on_construct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_construct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the optional destruction hook (spec/10 §4). `build()` installs it
    /// with [`CompositeVm::on_destruct`]; clones of this builder share it.
    pub fn on_destruct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_destruct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the callback that observes each change of the current child
    /// (spec/06 §3.2). `build()` installs it before the initial selection, so
    /// the initial selection is reported.
    pub fn on_current_changed<F>(mut self, callback: F) -> Self
    where
        F: Fn(Option<T>) + Send + Sync + 'static,
    {
        self.on_current_changed = Some(Arc::new(callback));
        self
    }

    /// Validates required fields and creates the modeled composite.
    pub fn build(self) -> VmxResult<ModeledCompositeVm<M, T, D>> {
        let name = self
            .name
            .ok_or_else(|| VmxError::BuilderValidation("name is required".to_string()))?;
        let hub = self
            .hub
            .ok_or_else(|| VmxError::BuilderValidation("hub is required".to_string()))?;
        let dispatcher = self
            .dispatcher
            .ok_or_else(|| VmxError::BuilderValidation("dispatcher is required".to_string()))?;
        let children_models = self.children_models.ok_or_else(|| {
            VmxError::BuilderValidation("children_models is required".to_string())
        })?;
        let child_model_to_child_view_model =
            self.child_model_to_child_view_model.ok_or_else(|| {
                VmxError::BuilderValidation(
                    "child_model_to_child_view_model is required".to_string(),
                )
            })?;
        let vm = ModeledCompositeVm::with_projection(
            CompositeVm::with_destruct_order(name, hub, dispatcher, self.destruct_order),
            children_models,
            child_model_to_child_view_model,
        );
        if let Some(hint) = self.hint {
            vm.inner.core.set_hint(hint);
        }
        vm.inner.set_async_selection(self.async_selection);
        if let Some(selector) = self.current_selector {
            vm.inner.set_current_selector(move |items| selector(items));
        }
        if let Some(hook) = self.on_construct {
            vm.inner.on_construct(move || (*lock(&hook))());
        }
        if let Some(hook) = self.on_destruct {
            vm.inner.on_destruct(move || (*lock(&hook))());
        }
        if let Some(callback) = self.on_current_changed {
            vm.inner
                .on_current_changed(move |current| callback(current));
        }
        Ok(vm)
    }
}
