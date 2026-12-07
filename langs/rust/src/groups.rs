//! Group view models with managed child membership and selection.
//!
//! Spec: `spec/07-group-vm.md`.

use super::{
    begin_membership_transaction, begin_parent_transfer, compensate_auto_start,
    finish_with_first_error, lock, publish_in_membership_transaction, resume_unwind,
    retain_first_error, retain_first_failure, retain_parent_transfer_commit, rollback_error, Arc,
    AtomicBool, ChildOrder, ComponentCore, ConstructionStatus, Dispatcher, HashSet, LateStarts,
    LifecycleOperation, MembershipDisposeDisposition, MembershipTransactionControl,
    MembershipTransactionGuard, MessageHub, Mutex, NullDispatcher, ObservableList, Ordering,
    ParentRegistration, ParentTransfer, RelayCommand, StartAttempt, ViewModelType, VmCollection,
    VmNode, VmxError, VmxResult,
};
use crate::collections::into_item;
use crate::components::{BuilderLifecycleHook, ComponentCommands};
use crate::selection_inputs::membership_section;
use crate::{TreeNode, TreeNodeRef};

type ChildrenFactory<T> = Arc<dyn Fn() -> Vec<T> + Send + Sync>;

#[derive(Clone)]
/// A lifecycle-aware, parent-owning collection of view-model children.
///
/// Membership operations transfer each child's parent registration atomically.
/// Lifecycle transitions propagate to the current children, and optional
/// auto-construction constructs children added to an already-constructed group.
///
/// Membership changes run under the membership gate. Under that gate, a
/// child's `Clone` runs in one place: the rollback of a detach or of a
/// replace, which copies the child back into the group. A child whose `Clone`
/// calls back into this group's membership operations may block or deadlock
/// there (derived from the code; not probed). Every other copy runs with no
/// gate held. `add`, `insert`, `add_range`
/// and `replace` copy their argument before the gate is taken. `remove` and
/// `clear` copy no child. `remove_at`, `replace` and `dispose` copy the child
/// they return or the children they dispose after the gate is released (#1925).
/// This residual of #1925 is documented here and is not changed.
pub struct GroupVm<T: VmNode, D: Dispatcher = NullDispatcher> {
    core: ComponentCore<D>,
    commands: Arc<ComponentCommands>,
    items: ObservableList<T>,
    ownership: ParentRegistration,
    auto_construct_on_add: Arc<Mutex<bool>>,
    /// The fixed order of the destruct and dispose walks (ADR-0161).
    destruct_order: ChildOrder,
    /// Decides who starts a child an auto-construct add attaches.
    late_starts: LateStarts,
    dispose_requested: Arc<AtomicBool>,
    membership_gate: Arc<Mutex<()>>,
    membership_transaction_active: Arc<AtomicBool>,
    membership_transaction_control: Arc<MembershipTransactionControl>,
    /// The builder's children factory until its first construct attaches
    /// the population (spec/07 §3, ADR-0204).
    population: Arc<Mutex<Option<ChildrenFactory<T>>>>,
}

/// A group's construct: constructs the group and each member in order. It
/// takes the core and the parts a construct walk needs, so a deferred
/// construct need not hold the whole group (#750).
fn construct_group<T: VmNode, D: Dispatcher>(
    core: &ComponentCore<D>,
    items: &ObservableList<T>,
    late: &LateStarts,
    populate: impl FnOnce() -> VmxResult<()>,
) -> VmxResult<()> {
    core.transition_with(LifecycleOperation::Construct, || {
        populate()?;
        let members = items.clone();
        core.construct_children(
            Arc::new(move || members.to_vec()),
            late.clone(),
            Box::new(|_| Ok(())),
        )
    })
}

impl<T: VmNode> GroupVm<T, NullDispatcher> {
    /// Creates an empty group with null services.
    pub fn new(name: impl Into<String>) -> Self {
        Self::with_services(name, MessageHub::new(), NullDispatcher::new())
    }
}

impl<T: VmNode, D: Dispatcher> GroupVm<T, D> {
    /// Creates an empty group with explicit message and dispatch services.
    pub fn with_services(name: impl Into<String>, hub: MessageHub, dispatcher: D) -> Self {
        Self::with_destruct_order(name, hub, dispatcher, ChildOrder::Insertion)
    }

    /// Creates an empty group with explicit services whose destruct and
    /// dispose walks use `destruct_order` (ADR-0161). The order is fixed for
    /// the group's lifetime; [`Self::with_services`] uses
    /// [`ChildOrder::Insertion`].
    pub fn with_destruct_order(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        destruct_order: ChildOrder,
    ) -> Self {
        let core = ComponentCore::new(name, hub.clone(), dispatcher);
        let items: ObservableList<T> = ObservableList::with_owner_name(core.id(), core.name(), hub);
        let dispose_requested = Arc::new(AtomicBool::new(false));
        let membership_gate = Arc::new(Mutex::new(()));
        let membership_transaction_active = Arc::new(AtomicBool::new(false));
        let membership_transaction_control = Arc::new(MembershipTransactionControl::new());
        let ownership = ParentRegistration::new(
            core.id(),
            {
                let core = core.clone();
                move || core.parent_handle()
            },
            {
                let items = items.clone();
                move |child_id| items.position_where(|item| item.id() == child_id).is_some()
            },
            {
                let items = items.clone();
                let detach_gate = Arc::clone(&membership_gate);
                let detach_disposed = Arc::clone(&dispose_requested);
                let detach_transaction = Arc::clone(&membership_transaction_active);
                let detach_control = Arc::clone(&membership_transaction_control);
                move |child_id, owner_handle| {
                    let transaction =
                        begin_membership_transaction(&detach_transaction, &detach_control)?;
                    let _gate = membership_section(&detach_gate);
                    if detach_disposed.load(Ordering::Acquire)
                        || detach_control.has_deferred_dispose()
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
                    let commit_items = items.clone();
                    let rollback_items = items.clone();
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
                            commit_items.publish_remove(index);
                            transaction.finish()
                        },
                        move || {
                            let transaction = MembershipTransactionGuard::release_on_drop(
                                rollback_transaction,
                                rollback_control,
                            );
                            let _gate = membership_section(&rollback_gate);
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
        );
        let auto_construct_on_add = Arc::new(Mutex::new(false));
        let late_starts = LateStarts::new(Arc::clone(&membership_gate));
        let population = Arc::new(Mutex::new(None));
        // The command runs the full `reconstruct()` (spec/05 §5), so a fix to
        // the walk lands in one place. The command table and the ownership
        // registration are held weakly, so the stored command can keep
        // neither its container alive nor that container registered as its
        // children's parent. Its predicate checks the same handles, so a
        // command that outlives its container is disabled (#1483).
        let commands = Arc::new_cyclic(|table| {
            let table = table.clone();
            let command_core = core.clone();
            let items = items.clone();
            let ownership = ownership.handle();
            let alive = {
                let table = table.clone();
                let ownership = ownership.clone();
                move || table.strong_count() > 0 && ownership.is_alive()
            };
            let population = Arc::clone(&population);
            let auto_construct_on_add = Arc::clone(&auto_construct_on_add);
            let late_starts = late_starts.clone();
            let dispose_requested = Arc::clone(&dispose_requested);
            let membership_gate = Arc::clone(&membership_gate);
            let membership_transaction_active = Arc::clone(&membership_transaction_active);
            let membership_transaction_control = Arc::clone(&membership_transaction_control);
            ComponentCommands::with_liveness(&core, alive, move || {
                let (Some(commands), Some(ownership)) = (table.upgrade(), ownership.registration())
                else {
                    return Ok(());
                };
                let group = Self {
                    core: command_core.clone(),
                    commands,
                    items: items.clone(),
                    ownership,
                    auto_construct_on_add: Arc::clone(&auto_construct_on_add),
                    destruct_order,
                    late_starts: late_starts.clone(),
                    dispose_requested: Arc::clone(&dispose_requested),
                    membership_gate: Arc::clone(&membership_gate),
                    membership_transaction_active: Arc::clone(&membership_transaction_active),
                    membership_transaction_control: Arc::clone(&membership_transaction_control),
                    population: Arc::clone(&population),
                };
                group.reconstruct()
            })
        });
        Self {
            core,
            commands,
            items,
            ownership,
            auto_construct_on_add,
            destruct_order,
            late_starts,
            dispose_requested,
            membership_gate,
            membership_transaction_active,
            membership_transaction_control,
            population,
        }
    }

    /// Returns the stable identity of this group.
    pub fn id(&self) -> usize {
        self.core.id()
    }

    /// Returns the immutable group name.
    pub fn name(&self) -> String {
        self.core.name()
    }

    /// Returns the canonical group family discriminator.
    pub fn view_model_type(&self) -> ViewModelType {
        ViewModelType::Group
    }

    /// Returns the immutable presentation hint.
    pub fn hint(&self) -> String {
        self.core.hint()
    }

    /// Replaces the hook invoked during group construction.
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

    /// Replaces the hook invoked during group destruction.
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

    /// Replaces the hook invoked during group disposal.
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

    /// Returns a snapshot of the current children in collection order.
    pub fn items(&self) -> Vec<T> {
        self.items.to_vec()
    }

    /// Returns the child at `index`, if present.
    pub fn get(&self, index: usize) -> Option<T> {
        self.items.get(index)
    }

    /// Returns the number of children.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Reports whether the group has no children.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Appends a child, transferring it from any previous parent atomically.
    ///
    /// When auto-construction is active on a constructed group, construction
    /// failure rolls back both membership and the previous-parent transfer.
    pub fn add(&self, item: T) -> VmxResult<()> {
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let transfer = begin_parent_transfer(&item, &self.ownership.handle())?;
        let original_status = item.status();
        let mut late_start;
        // The stored copy is made before the membership gate is taken (#1925).
        let stored = item.clone();
        let index = {
            let _gate = membership_section(&self.membership_gate);
            if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                if let Some(transfer) = transfer {
                    let _ = transfer.rollback();
                }
                return Err(VmxError::Disposed);
            }
            let index = self.len();
            item.set_parent_handle(Some(self.ownership.handle()));
            self.items.insert_silent(index, stored)?;
            late_start = self.attach_start(&item);
            index
        };
        let admission = self
            .auto_construct_attached(late_start.as_mut(), &item)
            .and_then(|()| {
                if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                    Err(VmxError::Disposed)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = admission {
            let _gate = membership_section(&self.membership_gate);
            if let Some(start) = late_start.as_mut() {
                start.forget();
            }
            if let Some(index) = self.items.position_where(|child| child.id() == item.id()) {
                let _ = self.items.remove_at_handle(index);
            }
            if item
                .parent_handle()
                .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
            {
                item.set_parent_handle(None);
            }
            // Destruct after releasing the gate: its messages can reach a
            // subscriber that disposes this container (#1066).
            drop(_gate);
            let compensation_error = compensate_auto_start(&item, original_status);
            if let Some(transfer) = transfer {
                let _ = transfer.rollback();
            }
            // The start attempt ends after the transaction, so a walk waiting
            // on it resumes outside it (ADR-0218 rule 4).
            drop(transaction);
            drop(late_start);
            return Err(rollback_error(error, compensation_error));
        }
        let mut commit_error = None;
        let mut commit_panic = None;
        if let Some(transfer) = transfer {
            retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
        }
        self.items.publish_add(index);
        retain_first_error(&mut commit_error, transaction.finish());
        // The start attempt ends after the transaction (ADR-0218 rule 4).
        drop(late_start);
        if let Some(payload) = commit_panic {
            resume_unwind(payload);
        }
        finish_with_first_error(commit_error)
    }

    fn attach_population(&self, candidates: Vec<T>, on_committed: impl FnOnce()) -> VmxResult<()> {
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let mut identities = HashSet::with_capacity(candidates.len());
        if !candidates.iter().all(|child| identities.insert(child.id())) {
            return Err(VmxError::DuplicateChild);
        }
        let mut transfers = Vec::with_capacity(candidates.len());
        let mut original_statuses = Vec::with_capacity(candidates.len());
        // The stored copies are made before the membership gate is taken (#1925).
        let copies = candidates.clone();
        let result = (|| {
            for child in &candidates {
                let transfer = begin_parent_transfer(child, &self.ownership.handle())?;
                transfers.push(transfer);
                original_statuses.push(child.status());
            }
            {
                let _gate = membership_section(&self.membership_gate);
                if self.disposal_pending() {
                    return Err(VmxError::Disposed);
                }
                for (child, copy) in candidates.iter().zip(copies) {
                    child.set_parent_handle(Some(self.ownership.handle()));
                    self.items.insert_silent(self.len(), copy)?;
                }
            }
            // Make the entire snapshot visible before any child hook runs, then
            // construct each child inside the population: a failing child rolls
            // the whole population back (spec/06 §4.2).
            for child in &candidates {
                if child.status() != ConstructionStatus::Constructed {
                    child.construct()?;
                }
            }
            if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                return Err(VmxError::Disposed);
            }
            Ok(())
        })();
        if let Err(error) = result {
            let mut compensation_error = None;
            let _gate = membership_section(&self.membership_gate);
            for child in candidates.iter().rev() {
                if let Some(index) = self.items.position_where(|item| item.id() == child.id()) {
                    let _ = self.items.remove_at_handle(index);
                }
            }
            drop(_gate);
            for (child, original_status) in candidates
                .iter()
                .zip(&original_statuses)
                .take(transfers.len())
                .rev()
            {
                // Detached first, so a deferred compensation finds no parent
                // (ADR-0218 rule 7).
                if child
                    .parent_handle()
                    .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
                {
                    child.set_parent_handle(None);
                }
                if let Some(error) = compensate_auto_start(child, *original_status) {
                    compensation_error.get_or_insert(error);
                }
            }
            for transfer in transfers.into_iter().rev().flatten() {
                let _ = transfer.rollback();
            }
            return Err(rollback_error(error, compensation_error));
        }

        let mut commit_error = None;
        let mut commit_panic = None;
        for transfer in transfers.into_iter().flatten() {
            retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
        }
        on_committed();
        for child in &candidates {
            if let Some(index) = self
                .items
                .position_where(|candidate| candidate.id() == child.id())
            {
                self.items.publish_add(index);
            }
        }
        retain_first_error(&mut commit_error, transaction.finish());
        if let Some(payload) = commit_panic {
            resume_unwind(payload);
        }
        finish_with_first_error(commit_error)
    }

    /// Inserts a child at `index` with the same ownership rules as [`add`](Self::add).
    pub fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let transfer = begin_parent_transfer(&item, &self.ownership.handle())?;
        let original_status = item.status();
        let mut late_start;
        // The stored copy is made before the membership gate is taken (#1925).
        let stored = item.clone();
        {
            let _gate = membership_section(&self.membership_gate);
            if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                if let Some(transfer) = transfer {
                    let _ = transfer.rollback();
                }
                return Err(VmxError::Disposed);
            }
            if index > self.len() {
                if let Some(transfer) = transfer {
                    let _ = transfer.rollback();
                }
                return Err(VmxError::InvalidArgument("index out of range".to_string()));
            }
            item.set_parent_handle(Some(self.ownership.handle()));
            self.items.insert_silent(index, stored)?;
            late_start = self.attach_start(&item);
        }
        let admission = self
            .auto_construct_attached(late_start.as_mut(), &item)
            .and_then(|()| {
                if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                    Err(VmxError::Disposed)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = admission {
            let _gate = membership_section(&self.membership_gate);
            if let Some(start) = late_start.as_mut() {
                start.forget();
            }
            if let Some(position) = self.items.position_where(|child| child.id() == item.id()) {
                let _ = self.items.remove_at_handle(position);
            }
            if item
                .parent_handle()
                .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
            {
                item.set_parent_handle(None);
            }
            // Destruct after releasing the gate: its messages can reach a
            // subscriber that disposes this container (#1066).
            drop(_gate);
            let compensation_error = compensate_auto_start(&item, original_status);
            if let Some(transfer) = transfer {
                let _ = transfer.rollback();
            }
            // The start attempt ends after the transaction, so a walk waiting
            // on it resumes outside it (ADR-0218 rule 4).
            drop(transaction);
            drop(late_start);
            return Err(rollback_error(error, compensation_error));
        }
        let mut commit_error = None;
        let mut commit_panic = None;
        if let Some(transfer) = transfer {
            retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
        }
        self.items.publish_add(index);
        retain_first_error(&mut commit_error, transaction.finish());
        // The start attempt ends after the transaction (ADR-0218 rule 4).
        drop(late_start);
        if let Some(payload) = commit_panic {
            resume_unwind(payload);
        }
        finish_with_first_error(commit_error)
    }

    /// Removes `item` and clears this group as its parent.
    ///
    /// Removing an item that is not a member is a no-op.
    pub fn remove(&self, item: &T) -> VmxResult<()> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let removed = {
            let _gate = membership_section(&self.membership_gate);
            self.items
                .position_where(|candidate| candidate.id() == item.id())
                .map(|index| {
                    let removed = self.items.remove_at_handle(index).expect("index checked");
                    (index, removed)
                })
        };
        let Some((index, removed)) = removed else {
            return transaction.finish();
        };
        if removed
            .parent_handle()
            .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
        {
            removed.set_parent_handle(None);
        }
        self.items.publish_remove(index);
        transaction.finish()
    }

    /// Removes and returns the child at `index`, clearing its parent link.
    ///
    /// The returned child is copied after the removal is published and the
    /// membership gate is released, so its `Clone` runs with no gate held
    /// (#1925).
    pub fn remove_at(&self, index: usize) -> VmxResult<T> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let removed = {
            let _gate = membership_section(&self.membership_gate);
            self.items
                .remove_at_handle(index)
                .ok_or_else(|| VmxError::InvalidArgument("index out of range".to_string()))?
        };
        if removed
            .parent_handle()
            .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
        {
            removed.set_parent_handle(None);
        }
        self.items.publish_remove(index);
        transaction.finish()?;
        Ok(into_item(removed))
    }

    /// Replaces and returns the child at `index` using atomic parent transfer.
    pub fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let transfer = begin_parent_transfer(&item, &self.ownership.handle())?;
        let original_status = item.status();
        let mut late_start;
        // The stored copy is made before the membership gate is taken (#1925).
        let stored = item.clone();
        let old = {
            let _gate = membership_section(&self.membership_gate);
            if self.disposal_pending() {
                if let Some(transfer) = transfer {
                    let _ = transfer.rollback();
                }
                return Err(VmxError::Disposed);
            }
            item.set_parent_handle(Some(self.ownership.handle()));
            match self.items.replace_handle(index, stored) {
                Ok(old) => {
                    late_start = self.attach_start(&item);
                    old
                }
                Err(error) => {
                    item.set_parent_handle(None);
                    drop(_gate);
                    if let Some(transfer) = transfer {
                        let _ = transfer.rollback();
                    }
                    return Err(error);
                }
            }
        };
        let admission = self
            .auto_construct_attached(late_start.as_mut(), &item)
            .and_then(|()| {
                if self.disposal_pending() || self.status() == ConstructionStatus::Disposed {
                    Err(VmxError::Disposed)
                } else {
                    Ok(())
                }
            });
        if let Err(error) = admission {
            let _gate = membership_section(&self.membership_gate);
            if let Some(start) = late_start.as_mut() {
                start.forget();
            }
            if let Some(attached) = self
                .items
                .position_where(|candidate| candidate.id() == item.id())
            {
                let _ = self
                    .items
                    .replace_handle(attached, into_item(Arc::clone(&old)));
                old.set_parent_handle(Some(self.ownership.handle()));
                item.set_parent_handle(None);
            }
            drop(_gate);
            let compensation_error = compensate_auto_start(&item, original_status);
            if let Some(transfer) = transfer {
                let _ = transfer.rollback();
            }
            // The start attempt ends after the transaction, so a walk waiting
            // on it resumes outside it (ADR-0218 rule 4).
            drop(transaction);
            drop(late_start);
            return Err(rollback_error(error, compensation_error));
        }
        let mut commit_error = None;
        let mut commit_panic = None;
        if let Some(transfer) = transfer {
            retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
        }
        old.set_parent_handle(None);
        self.items.publish_replace(index);
        retain_first_error(&mut commit_error, transaction.finish());
        // The start attempt ends after the transaction (ADR-0218 rule 4).
        drop(late_start);
        if let Some(payload) = commit_panic {
            resume_unwind(payload);
        }
        match commit_error {
            Some(error) => Err(error),
            // The old child is copied after the replacement is published and
            // the membership gate is released (#1925).
            None => Ok(into_item(old)),
        }
    }

    /// Moves a child between collection indices without changing ownership.
    pub fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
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

    /// Removes all children and clears their links to this parent.
    ///
    /// Returns [`VmxError::Disposed`] after disposal. Returns
    /// [`VmxError::OwnershipTransactionInProgress`] at once, and changes
    /// nothing, while a membership transaction of this group is open on any
    /// thread (spec/07 §1.1, ADR-0187).
    pub fn clear(&self) -> VmxResult<()> {
        self.reject_if_disposed()?;
        let transaction = begin_membership_transaction(
            &self.membership_transaction_active,
            &self.membership_transaction_control,
        )?;
        let removed = {
            let _gate = membership_section(&self.membership_gate);
            for item in self.items.handles() {
                if item
                    .parent_handle()
                    .is_some_and(|parent| parent.same_owner(&self.ownership.handle()))
                {
                    item.set_parent_handle(None);
                }
            }
            self.items.take_silent()
        };
        // Removed children are dropped after the membership gate is released.
        let changed = !removed.is_empty();
        drop(removed);
        if changed {
            self.items.publish_reset();
        }
        transaction.finish()
    }

    /// Registers this add's start record for `item` in the current construct
    /// walk's scope, under the membership gate that attaches it, when the add
    /// will auto-start the child: auto-construct-on-add is on and the
    /// container is Constructing (spec/06 §5.1). Otherwise drops any record
    /// for `item` from that scope.
    fn attach_start(&self, item: &T) -> Option<StartAttempt> {
        let will_start =
            *lock(&self.auto_construct_on_add) && self.status() == ConstructionStatus::Constructing;
        self.late_starts.attach(item.id(), will_start)
    }

    /// The add's auto-construct of `item`. With a start record, it constructs
    /// a Destructed child; the add marks the record done after it ends its
    /// membership transaction, which lets a construct walk waiting on it join
    /// the child (ADR-0218 rule 4). Without one, it constructs only for a
    /// Constructed container.
    fn auto_construct_attached(&self, start: Option<&mut StartAttempt>, item: &T) -> VmxResult<()> {
        if let Some(start) = start {
            return start.run(&self.core, item);
        }
        let enabled = *lock(&self.auto_construct_on_add);
        if self.core.auto_constructs_when_constructed(enabled) {
            item.construct()
        } else {
            Ok(())
        }
    }

    /// Controls whether new children are constructed in a constructed group.
    pub fn set_auto_construct_on_add(&self, enabled: bool) {
        *lock(&self.auto_construct_on_add) = enabled;
    }

    /// Coalesces collection notifications produced by `action`.
    ///
    /// The outermost batch's `Reset` is sent while this group holds its
    /// membership transaction, or after the open one ends (spec/07 §5,
    /// ADR-0266).
    pub fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        self.items.batch_update_publishing(action, |reset| {
            publish_in_membership_transaction(
                &self.membership_transaction_active,
                &self.membership_transaction_control,
                Box::new(move || reset.publish()),
            );
        });
    }

    /// Test-only seam: runs `probe` after each construct walk's last late
    /// scan, before the group commits `Constructed`. Production code never
    /// calls it. Only the non-default `test-seams` feature exports it.
    #[cfg(feature = "test-seams")]
    #[doc(hidden)]
    pub fn set_last_scan_probe_for_testing<F>(&self, probe: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        self.late_starts.set_last_scan_probe(Arc::new(probe));
    }

    /// Test-only seam: runs `probe` after each construct walk's commit step
    /// wrote `Constructed` and before the group publishes it. Production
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

    /// Constructs the group and each current child in collection order.
    ///
    /// The first construct of a built group calls the builder's children
    /// factory once, inside the construct transition and after the construct
    /// hook. It attaches and constructs the children as one population before
    /// the construct walk (spec/07 §3, chapter 06 §4.2). A factory result that
    /// the population refuses, such as a duplicate child, or a child whose
    /// construct fails, fails this construct, which rolls back to Destructed.
    /// It attaches nothing and keeps the factory for the next construct. So
    /// does a factory that panics.
    pub fn construct(&self) -> VmxResult<()> {
        construct_group(&self.core, &self.items, &self.late_starts, || {
            self.populate()
        })
    }

    /// Attaches the children factory's result once (spec/07 §3, ADR-0204).
    /// It runs inside the admitted construct transition, so a concurrent or
    /// re-entrant construct fails with
    /// [`VmxError::InvalidLifecycleTransition`] from `Constructing` instead
    /// of running it again. The factory leaves its slot only when
    /// the population commits.
    fn populate(&self) -> VmxResult<()> {
        if self.dispose_requested.load(Ordering::Acquire)
            || self.status() == ConstructionStatus::Disposed
        {
            return Ok(());
        }
        let Some(factory) = lock(&self.population).clone() else {
            return Ok(());
        };
        let population = Arc::clone(&self.population);
        let candidates = factory();
        // A dispose that a membership transaction defers is refused here, before
        // attach_population opens its own transaction (ADR-0252 §2.4).
        if self.disposal_pending() {
            return Err(VmxError::Disposed);
        }
        self.attach_population(candidates, move || *lock(&population) = None)
    }

    /// Destructs the group and each current child, in collection order or,
    /// with [`ChildOrder::Reverse`], from the last child to the first.
    pub fn destruct(&self) -> VmxResult<()> {
        self.core.transition_with(LifecycleOperation::Destruct, || {
            for item in self.destruct_order.arrange(self.items()) {
                self.core
                    .transition_child(&item, LifecycleOperation::Destruct)?;
            }
            Ok(())
        })
    }

    /// Disposes all children and the group, returning the first encountered error.
    ///
    /// Children are disposed in the group's [`ChildOrder`], each before
    /// the group publishes `Disposed`. When a construct or destruct hook of
    /// the group runs on another thread, the group publishes `Disposed`
    /// first. It disposes no child until that hook returns (LIFE-015). A
    /// second `dispose()` returns `Ok(())` at once.
    pub fn dispose(&self) -> VmxResult<()> {
        self.core.abandon_child_settle();
        let snapshot = loop {
            let _gate = membership_section(&self.membership_gate);
            match self.membership_transaction_control.dispose_disposition() {
                MembershipDisposeDisposition::Owned
                | MembershipDisposeDisposition::PublishingThread => {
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
        self.core.dispose_container_then(
            Box::new(move || {
                let mut first_failure = None;
                for item in children {
                    retain_first_failure(&mut first_failure, || item.dispose());
                }
                first_failure
            }),
            move || commands.dispose(),
        )
    }

    /// Returns the local collection-change stream of the children.
    ///
    /// Each effective mutation sends one `CollectionChangedMessage` here
    /// first, then the equivalent message to [`hub`](Self::hub) (spec/06 §4,
    /// ADR-0208). A hub batch never defers this stream. A list batch sends one
    /// `Reset` when it completes. After disposal the group sends nothing.
    pub fn collection_changed(&self) -> MessageHub {
        self.items.local_changes()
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
        self.dispose_requested.load(Ordering::Acquire)
            || self.membership_transaction_control.has_deferred_dispose()
    }

    /// Returns the current lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.core.status()
    }

    /// Destructs and then constructs the group.
    pub fn reconstruct(&self) -> VmxResult<()> {
        self.core.admit_reconstruct()?;
        self.destruct()?;
        // The deferred construct holds only the parts it needs, never the
        // group's core or commands, so it cannot keep the group alive (#750).
        // Only a Constructed group reconstructs, so its population is
        // already attached and the construct skips it.
        let items = self.items.clone();
        let late = self.late_starts.clone();
        self.core
            .construct_after_destruct(move |core| construct_group(core, &items, &late, || Ok(())))
    }

    /// Reports whether the group is constructed.
    pub fn is_constructed(&self) -> bool {
        self.status() == ConstructionStatus::Constructed
    }

    /// Reports whether this group can select itself through its parent.
    pub fn can_select(&self) -> bool {
        self.core.can_select()
    }

    /// Selects the group through its owning selectable parent.
    pub fn select(&self) {
        self.core.select_via_parent();
    }

    /// Reports whether this group can deselect itself through its parent.
    pub fn can_deselect(&self) -> bool {
        self.core.can_deselect()
    }

    /// Deselects the group through its owning selectable parent.
    pub fn deselect(&self) {
        self.core.deselect_via_parent();
    }

    /// Reports whether the group is current in its parent.
    pub fn is_current(&self) -> bool {
        self.core.is_selected()
    }

    /// Compatibility alias for [`Self::is_current`].
    pub fn is_selected(&self) -> bool {
        self.is_current()
    }

    /// Marks the group as expanded.
    pub fn expand(&self) {
        self.core.set_expanded(true);
    }

    /// Marks the group as collapsed.
    pub fn collapse(&self) {
        self.core.set_expanded(false);
    }

    /// Toggles the group's expanded state.
    pub fn toggle_expansion(&self) {
        self.core.set_expanded(!self.core.is_expanded());
    }

    /// Reports whether the group is expanded.
    pub fn is_expanded(&self) -> bool {
        self.core.is_expanded()
    }

    /// Returns the group parent identity, when attached.
    pub fn parent_id(&self) -> Option<usize> {
        self.core.parent_id()
    }

    /// Returns the stable command that selects this group through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.commands.select()
    }

    /// Returns the stable command that deselects this group through its parent.
    pub fn deselect_command(&self) -> RelayCommand {
        self.commands.deselect()
    }

    /// Returns the inert baseline next-sibling command.
    pub fn select_next_command(&self) -> RelayCommand {
        self.commands.select_next()
    }

    /// Returns the inert baseline previous-sibling command.
    pub fn select_previous_command(&self) -> RelayCommand {
        self.commands.select_previous()
    }

    /// Returns the stable command that reconstructs the group and its children.
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.commands.reconstruct()
    }
}

impl<T: VmNode, D: Dispatcher> VmCollection<T> for GroupVm<T, D> {
    fn items(&self) -> Vec<T> {
        GroupVm::items(self)
    }
    fn get(&self, index: usize) -> Option<T> {
        GroupVm::get(self, index)
    }
    fn len(&self) -> usize {
        GroupVm::len(self)
    }
    fn is_empty(&self) -> bool {
        GroupVm::is_empty(self)
    }
    fn add(&self, item: T) -> VmxResult<()> {
        GroupVm::add(self, item)
    }
    fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        GroupVm::insert(self, index, item)
    }
    fn remove(&self, item: &T) -> VmxResult<()> {
        GroupVm::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<T> {
        GroupVm::remove_at(self, index)
    }
    fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        GroupVm::replace(self, index, item)
    }
    fn clear(&self) -> VmxResult<()> {
        GroupVm::clear(self)
    }
    fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        GroupVm::move_item(self, from_index, to_index)
    }
    fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        GroupVm::batch_update(self, action);
    }
}

impl<T: TreeNode, D: Dispatcher> TreeNode for GroupVm<T, D> {
    /// Returns the children in order (spec/13 §2).
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(self.items().into_iter().map(TreeNodeRef::new).collect())
    }
}

impl<T: VmNode, D: Dispatcher> GroupVm<T, D> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        &self.core
    }
}

impl<T: VmNode, D: Dispatcher> GroupVm<T, D> {
    /// Registers `member` for depth-first disposal (spec/02 §7.1, ADR-0162).
    ///
    /// `dispose()` disposes this group's children first and then the
    /// registered members in registration order, all before the group
    /// publishes `Disposed` (ADR-0179). When a construct or destruct hook of
    /// the group runs on another thread, the group publishes `Disposed`
    /// first and disposes its children and then its members after that hook
    /// returns (spec/02 §2.4, LIFE-015). A member is not a child: registration
    /// sets no parent link, adds no selection state, and does not construct
    /// it. Clones of the group share the registrations, and the group
    /// keeps a clone of `member` until it is disposed, so a member must not
    /// hold the group (#750).
    ///
    /// A member registered once the group's disposal began is disposed now,
    /// and its disposal result is returned. Registering a member twice keeps
    /// one registration.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipCycle`] when `member` is this group (the same
    /// identity); the error of disposing a late member.
    pub fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
        let member = member.clone();
        self.core
            .own_member(member.id(), Box::new(move || member.dispose()))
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
}

impl_component_family!(
    { T: VmNode, D: Dispatcher } GroupVm<T, D>,
    publication,
    hand_own_member,
    hand_background_errors
);

impl<T: VmNode, D: Dispatcher> PartialEq for GroupVm<T, D> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<T: VmNode, D: Dispatcher> Eq for GroupVm<T, D> {}

#[derive(Clone)]
/// A fluent builder for [`GroupVm`] instances and initial populations.
pub struct GroupVmBuilder<T: VmNode, D: Dispatcher = NullDispatcher> {
    name: Option<String>,
    hint: Option<String>,
    hub: Option<MessageHub>,
    dispatcher: Option<D>,
    children: Option<ChildrenFactory<T>>,
    auto_construct_on_add: bool,
    destruct_order: ChildOrder,
    on_construct: Option<BuilderLifecycleHook>,
    on_destruct: Option<BuilderLifecycleHook>,
}

impl<T: VmNode> Default for GroupVmBuilder<T, NullDispatcher> {
    fn default() -> Self {
        Self {
            name: None,
            hint: Some(String::new()),
            hub: None,
            dispatcher: None,
            children: None,
            auto_construct_on_add: false,
            destruct_order: ChildOrder::Insertion,
            on_construct: None,
            on_destruct: None,
        }
    }
}

impl<T: VmNode, D: Dispatcher> GroupVmBuilder<T, D> {
    /// Sets the required group name.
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

    /// Supplies the required factory for the initial child snapshot.
    pub fn children<F>(mut self, children: F) -> Self
    where
        F: Fn() -> Vec<T> + Send + Sync + 'static,
    {
        self.children = Some(Arc::new(children));
        self
    }

    /// Configures automatic construction of children added after construction.
    pub fn auto_construct_on_add(mut self, enabled: bool) -> Self {
        self.auto_construct_on_add = enabled;
        self
    }

    /// Sets the order of the destruct and dispose walks (ADR-0161). The
    /// default is [`ChildOrder::Insertion`]; construct order is unchanged.
    pub fn destruct_order(mut self, order: ChildOrder) -> Self {
        self.destruct_order = order;
        self
    }

    /// Validates the configuration and creates the group.
    ///
    /// Sets the optional construction hook (spec/10 §4). `build()` installs it
    /// with [`GroupVm::on_construct`]; clones of this builder share it.
    pub fn on_construct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_construct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// Sets the optional destruction hook (spec/10 §4). `build()` installs it
    /// with [`GroupVm::on_destruct`]; clones of this builder share it.
    pub fn on_destruct<F>(mut self, hook: F) -> Self
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.on_destruct = Some(Arc::new(Mutex::new(hook)));
        self
    }

    /// The built group has no children. Its first `construct()` calls the
    /// children factory once and attaches the result atomically before the
    /// group's construct walk (spec/07 §3, ADR-0204); a factory error such as
    /// a duplicate child comes from that `construct()`.
    pub fn build(self) -> VmxResult<GroupVm<T, D>> {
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
        let vm = GroupVm::with_destruct_order(name, hub, dispatcher, self.destruct_order);
        if let Some(hint) = self.hint {
            vm.core.set_hint(hint);
        }
        vm.set_auto_construct_on_add(self.auto_construct_on_add);
        if let Some(hook) = self.on_construct {
            vm.on_construct(move || (*lock(&hook))());
        }
        if let Some(hook) = self.on_destruct {
            vm.on_destruct(move || (*lock(&hook))());
        }
        *lock(&vm.population) = Some(children);
        Ok(vm)
    }
}

impl<T: VmNode> GroupVm<T, NullDispatcher> {
    /// Returns a builder configured for null dispatch services.
    pub fn builder() -> GroupVmBuilder<T, NullDispatcher> {
        GroupVmBuilder::default()
    }

    /// Creates a group from an options value.
    pub fn create(options: GroupVmOptions<T>) -> VmxResult<Self> {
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

/// Options for creating a null-dispatcher [`GroupVm`].
pub struct GroupVmOptions<T: VmNode> {
    /// Optional group name; validation fails when omitted.
    pub name: Option<String>,
    /// Optional presentation hint.
    pub hint: Option<String>,
    /// Message hub shared with the group collection.
    pub hub: MessageHub,
    /// Dispatcher used for lifecycle and property work.
    pub dispatcher: NullDispatcher,
    /// Optional initial children; validation fails when omitted.
    pub children: Option<Vec<T>>,
    /// Whether later additions auto-construct in a constructed group.
    pub auto_construct_on_add: bool,
    /// The order of the destruct and dispose walks; use
    /// [`ChildOrder::Insertion`] for the default.
    pub destruct_order: ChildOrder,
}

impl<T: VmNode> GroupVmOptions<T> {
    /// Returns options with the required name, children and hub. The other
    /// fields take the builder defaults: no hint, `NullDispatcher`, no
    /// auto-construct on add and insertion order. Change a field with struct
    /// update syntax: `GroupVmOptions { hint: Some(h), ..GroupVmOptions::new(n, c, hub) }`.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComponentVm;

    #[test]
    fn population_surfaces_lifecycle_compensation_failure() {
        let first =
            ComponentVm::with_model("first", "first", MessageHub::new(), NullDispatcher::new());
        first.on_destruct(|| Err(VmxError::Other("compensation failed".to_string())));
        let failing = ComponentVm::with_model(
            "failing",
            "failing",
            MessageHub::new(),
            NullDispatcher::new(),
        );
        failing.on_construct(|| Err(VmxError::Other("construction failed".to_string())));
        let group = GroupVm::new("group");

        assert_eq!(
            group.attach_population(vec![first.clone(), failing], || {}),
            Err(VmxError::ContainerRollback {
                original: Box::new(VmxError::Other("construction failed".to_string())),
                compensation: Box::new(VmxError::Other("compensation failed".to_string())),
            })
        );
        assert_eq!(first.status(), ConstructionStatus::Constructed);
        assert!(group.is_empty());
    }
}
