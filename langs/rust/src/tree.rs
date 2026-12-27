//! Parent links, ownership claims and tree nodes.
//!
//! Spec: `spec/06-composite-vm.md` §4 and `spec/13-tree-utilities.md`.

use super::{catch_unwind, Arc, AssertUnwindSafe, HashMap, HashSet, Mutex, OnceLock, Weak};
use crate::errors::{retain_first_error, VmxError, VmxResult};
use crate::lifecycle::{ConstructionStatus, LifecycleSettleCallback};
use crate::services::LifecycleErrorStream;
use crate::sync_support::lock;

pub(crate) type ParentLookup = Arc<dyn Fn() -> Option<ParentHandle> + Send + Sync>;
type ParentContains = Arc<dyn Fn(usize) -> bool + Send + Sync>;
type ParentDetach = Arc<dyn Fn(usize, ParentHandle) -> VmxResult<ParentTransfer> + Send + Sync>;
type ParentSelectionPredicate = Arc<dyn Fn(usize) -> bool + Send + Sync>;
type ParentSelectionAction = Arc<dyn Fn(usize) -> VmxResult<()> + Send + Sync>;

struct ParentSelection {
    is_current: ParentSelectionPredicate,
    select: ParentSelectionAction,
    deselect: ParentSelectionAction,
    child_disposed: ParentSelectionAction,
}

pub(crate) struct ParentHandleInner {
    id: usize,
    parent: ParentLookup,
    contains: ParentContains,
    detach: ParentDetach,
    selection: Option<ParentSelection>,
}

/// Type-erased weak reference to an owning VMx container.
///
/// This is exposed only so third-party `VmNode` implementations can preserve
/// exclusive ownership. Its operations remain crate-internal.
#[doc(hidden)]
#[derive(Clone)]
pub struct ParentHandle {
    pub(crate) inner: Weak<ParentHandleInner>,
}

impl ParentHandle {
    pub(crate) fn is_alive(&self) -> bool {
        self.inner.strong_count() > 0
    }

    pub(crate) fn id(&self) -> Option<usize> {
        self.inner.upgrade().map(|inner| inner.id)
    }

    /// The owner's registration while the owner is alive. A stored command
    /// keeps only this weak handle, so it does not keep a dropped container
    /// registered as its children's parent.
    pub(crate) fn registration(&self) -> Option<ParentRegistration> {
        self.inner
            .upgrade()
            .map(|inner| ParentRegistration { inner })
    }

    pub(crate) fn parent(&self) -> Option<Self> {
        self.inner.upgrade().and_then(|inner| (inner.parent)())
    }

    pub(crate) fn contains(&self, child_id: usize) -> bool {
        self.inner
            .upgrade()
            .is_some_and(|inner| (inner.contains)(child_id))
    }

    pub(crate) fn detach(&self, child_id: usize) -> VmxResult<ParentTransfer> {
        let inner = self.inner.upgrade().ok_or(VmxError::InconsistentParent)?;
        (inner.detach)(child_id, self.clone())
    }

    pub(crate) fn supports_child_selection(&self) -> bool {
        self.inner
            .upgrade()
            .is_some_and(|inner| inner.selection.is_some())
    }

    pub(crate) fn is_current(&self, child_id: usize) -> bool {
        self.inner
            .upgrade()
            .and_then(|inner| {
                inner
                    .selection
                    .as_ref()
                    .map(|selection| (selection.is_current)(child_id))
            })
            .unwrap_or(false)
    }

    pub(crate) fn select(&self, child_id: usize) -> VmxResult<()> {
        let inner = self.inner.upgrade().ok_or(VmxError::InconsistentParent)?;
        let selection = inner
            .selection
            .as_ref()
            .ok_or(VmxError::InconsistentParent)?;
        (selection.select)(child_id)
    }

    pub(crate) fn deselect(&self, child_id: usize) -> VmxResult<()> {
        let inner = self.inner.upgrade().ok_or(VmxError::InconsistentParent)?;
        let selection = inner
            .selection
            .as_ref()
            .ok_or(VmxError::InconsistentParent)?;
        (selection.deselect)(child_id)
    }

    /// The dispose clear (spec/06 §4.3 rule 9, ADR-0189): a child that
    /// published `Disposed` from its own `dispose()` reports it, and a
    /// selectable owner clears `current` while that child is still current.
    /// An owner without child selection, or one already dropped, does
    /// nothing.
    pub(crate) fn child_disposed(&self, child_id: usize) -> VmxResult<()> {
        let Some(inner) = self.inner.upgrade() else {
            return Ok(());
        };
        inner
            .selection
            .as_ref()
            .map_or(Ok(()), |selection| (selection.child_disposed)(child_id))
    }

    pub(crate) fn same_owner(&self, other: &Self) -> bool {
        self.inner.ptr_eq(&other.inner)
    }
}

#[derive(Clone)]
pub(crate) struct ParentRegistration {
    inner: Arc<ParentHandleInner>,
}

impl ParentRegistration {
    pub(crate) fn new(
        id: usize,
        parent: impl Fn() -> Option<ParentHandle> + Send + Sync + 'static,
        contains: impl Fn(usize) -> bool + Send + Sync + 'static,
        detach: impl Fn(usize, ParentHandle) -> VmxResult<ParentTransfer> + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner: Arc::new(ParentHandleInner {
                id,
                parent: Arc::new(parent),
                contains: Arc::new(contains),
                detach: Arc::new(detach),
                selection: None,
            }),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_selectable(
        id: usize,
        parent: impl Fn() -> Option<ParentHandle> + Send + Sync + 'static,
        contains: impl Fn(usize) -> bool + Send + Sync + 'static,
        detach: impl Fn(usize, ParentHandle) -> VmxResult<ParentTransfer> + Send + Sync + 'static,
        is_current: impl Fn(usize) -> bool + Send + Sync + 'static,
        select: impl Fn(usize) -> VmxResult<()> + Send + Sync + 'static,
        deselect: impl Fn(usize) -> VmxResult<()> + Send + Sync + 'static,
        child_disposed: impl Fn(usize) -> VmxResult<()> + Send + Sync + 'static,
    ) -> Self {
        Self {
            inner: Arc::new(ParentHandleInner {
                id,
                parent: Arc::new(parent),
                contains: Arc::new(contains),
                detach: Arc::new(detach),
                selection: Some(ParentSelection {
                    is_current: Arc::new(is_current),
                    select: Arc::new(select),
                    deselect: Arc::new(deselect),
                    child_disposed: Arc::new(child_disposed),
                }),
            }),
        }
    }

    pub(crate) fn handle(&self) -> ParentHandle {
        ParentHandle {
            inner: Arc::downgrade(&self.inner),
        }
    }
}

pub(crate) struct ParentTransfer {
    commit: Option<Box<dyn FnOnce() -> VmxResult<()> + Send>>,
    rollback: Option<Box<dyn FnOnce() -> VmxResult<()> + Send>>,
}

pub(crate) fn retain_parent_transfer_commit(
    first_error: &mut Option<VmxError>,
    first_panic: &mut Option<Box<dyn std::any::Any + Send>>,
    transfer: ParentTransfer,
) {
    match catch_unwind(AssertUnwindSafe(|| transfer.commit())) {
        Ok(result) => retain_first_error(first_error, result),
        Err(payload) => {
            if first_panic.is_none() {
                *first_panic = Some(payload);
            }
        }
    }
}

impl ParentTransfer {
    pub(crate) fn new(
        commit: impl FnOnce() -> VmxResult<()> + Send + 'static,
        rollback: impl FnOnce() -> VmxResult<()> + Send + 'static,
    ) -> Self {
        Self {
            commit: Some(Box::new(commit)),
            rollback: Some(Box::new(rollback)),
        }
    }

    pub(crate) fn commit(mut self) -> VmxResult<()> {
        self.rollback = None;
        if let Some(commit) = self.commit.take() {
            commit()
        } else {
            Ok(())
        }
    }

    pub(crate) fn rollback(mut self) -> VmxResult<()> {
        self.commit = None;
        if let Some(rollback) = self.rollback.take() {
            rollback()
        } else {
            Ok(())
        }
    }
}

impl Drop for ParentTransfer {
    fn drop(&mut self) {
        self.commit = None;
        if let Some(rollback) = self.rollback.take() {
            let _ = rollback();
        }
    }
}

/// A view-model on an owner chain: a component core or a container
/// (ADR-0403, registered reactive state R11.3). Implementations hold the
/// view-model weakly (#750).
pub(crate) trait OwnerLink: Send + Sync {
    /// The view-model above this one, and its id: its container parent, else
    /// its hierarchy parent, else its member owner. `None` at the top of the
    /// chain, or once this view-model is gone.
    fn up(&self) -> Option<(usize, Arc<dyn OwnerLink>)>;

    /// R11.5: the member `member_id`, registered with `member()`, reached
    /// `Disposed`; an owner core forgets it. Other links do nothing.
    fn member_disposed(&self, _member_id: usize) {}
}

impl OwnerLink for ParentHandle {
    fn up(&self) -> Option<(usize, Arc<dyn OwnerLink>)> {
        // A container is never a hierarchy node, so it has no hierarchy step.
        match self.parent() {
            Some(parent) => Some((parent.id()?, Arc::new(parent))),
            None => member_owner_of(self.id()?),
        }
    }
}

/// The owner of a member registered with `own_member` or `member()`, held
/// weakly (#750).
pub(crate) struct MemberOwner {
    pub(crate) owner_id: usize,
    pub(crate) owner: Arc<dyn OwnerLink>,
    /// Set for a `member()` registration: the member follows its owner's
    /// lifecycle and leaves it when it reaches `Disposed` (R11.1, R11.5).
    pub(crate) lifecycle: bool,
}

/// The owner of each member id, from registration until the owner takes its
/// members for disposal or is dropped, or until a `member()` registration's
/// member reaches `Disposed` (spec/02 §7.1, ADR-0403, R11.5).
pub(crate) fn member_owners() -> &'static Mutex<HashMap<usize, MemberOwner>> {
    static OWNERS: OnceLock<Mutex<HashMap<usize, MemberOwner>>> = OnceLock::new();
    OWNERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether another component registered `member_id` with `own_member` or
/// `member()`.
pub(crate) fn has_member_owner(member_id: usize) -> bool {
    lock(member_owners()).contains_key(&member_id)
}

/// The member owner of `member_id` and its link, when it has one.
pub(crate) fn member_owner_of(member_id: usize) -> Option<(usize, Arc<dyn OwnerLink>)> {
    lock(member_owners())
        .get(&member_id)
        .map(|owner| (owner.owner_id, Arc::clone(&owner.owner)))
}

/// Whether registering `member_id` as a member of the view-model `start`,
/// whose id is `start_id`, closes an owner cycle: `member_id` is an owner
/// above it, at any depth (ADR-0403; #669's reading of R11.3). The walk stops
/// at a view-model it visited.
pub(crate) fn closes_owner_cycle(
    start: Arc<dyn OwnerLink>,
    start_id: usize,
    member_id: usize,
) -> bool {
    let mut visited = HashSet::from([start_id]);
    let mut cursor = start;
    while let Some((id, next)) = cursor.up() {
        if id == member_id {
            return true;
        }
        if !visited.insert(id) {
            return false;
        }
        cursor = next;
    }
    false
}

fn active_ownership_claims() -> &'static Mutex<HashSet<usize>> {
    static ACTIVE: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
    ACTIVE.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) struct OwnershipClaim {
    child_id: usize,
}

impl Drop for OwnershipClaim {
    fn drop(&mut self) {
        lock(active_ownership_claims()).remove(&self.child_id);
    }
}

pub(crate) fn begin_ownership_claim(child_id: usize) -> VmxResult<OwnershipClaim> {
    let inserted = lock(active_ownership_claims()).insert(child_id);
    if !inserted {
        return Err(VmxError::OwnershipTransactionInProgress);
    }
    Ok(OwnershipClaim { child_id })
}

/// The usage error of a container that refuses `child_id` because the child
/// has an owner (R11.3).
pub(crate) fn owned_child_refusal(child_id: usize) -> VmxError {
    VmxError::InvalidArgument(format!(
        "view model {child_id} has an owner and cannot become a container child"
    ))
}

/// Reports whether an ownership transaction holds `child_id` now. The check
/// never waits for that transaction.
pub(crate) fn ownership_claim_active(child_id: usize) -> bool {
    lock(active_ownership_claims()).contains(&child_id)
}

pub(crate) fn begin_parent_transfer<T: VmNode>(
    child: &T,
    destination: &ParentHandle,
) -> VmxResult<Option<ParentTransfer>> {
    let child_id = child.id();
    let claim = begin_ownership_claim(child_id)?;
    // R11.3, ADR-0236 §2.1 rule 2: a container refuses a view-model that has
    // an owner, before it changes anything.
    if has_member_owner(child_id) {
        return Err(owned_child_refusal(child_id));
    }

    let staged = (|| {
        if destination.contains(child_id) {
            return Err(VmxError::DuplicateChild);
        }

        let mut cursor = Some(destination.clone());
        let mut visited = HashSet::new();
        while let Some(parent) = cursor {
            let parent_id = parent.id().ok_or(VmxError::InconsistentParent)?;
            if parent_id == child_id {
                return Err(VmxError::OwnershipCycle);
            }
            if !visited.insert(parent_id) {
                return Err(VmxError::OwnershipCycle);
            }
            cursor = parent.parent();
        }

        match child.parent_handle() {
            Some(parent) if !parent.is_alive() => {
                child.set_parent_handle(None);
                Ok(None)
            }
            Some(parent) => match parent.detach(child_id) {
                Ok(transfer) => Ok(Some(transfer)),
                Err(VmxError::InconsistentParent) if !parent.is_alive() => {
                    child.set_parent_handle(None);
                    Ok(None)
                }
                Err(error) => Err(error),
            },
            None if child.parent_id().is_some() => Err(VmxError::InconsistentParent),
            None => Ok(None),
        }
    })();

    let staged = staged?;
    let staged = Arc::new(Mutex::new(staged));
    let claim = Arc::new(Mutex::new(Some(claim)));
    let commit_state = Arc::clone(&staged);
    let rollback_state = Arc::clone(&staged);
    let commit_claim = Arc::clone(&claim);
    let rollback_claim = Arc::clone(&claim);
    Ok(Some(ParentTransfer::new(
        move || {
            let _claim = lock(&commit_claim).take();
            let transfer = lock(&commit_state).take();
            if let Some(transfer) = transfer {
                transfer.commit()
            } else {
                Ok(())
            }
        },
        move || {
            let _claim = lock(&rollback_claim).take();
            let transfer = lock(&rollback_state).take();
            if let Some(transfer) = transfer {
                transfer.rollback()
            } else {
                Ok(())
            }
        },
    )))
}

/// Reports whether a child is still a member of the container whose
/// construct walk asks, read under that container's membership gate
/// (spec/06 §5.1, ADR-0186).
pub(crate) type MemberCheck = Arc<dyn Fn(usize) -> bool + Send + Sync>;

/// The settle result of a child a construct walk joined. A child that is no
/// longer a member settles without effect on the container (ADR-0186).
pub(crate) fn walk_child_result<N: VmNode>(
    child: &N,
    expected: ConstructionStatus,
    member: Option<&MemberCheck>,
) -> VmxResult<()> {
    if member.is_some_and(|member| !member(child.id())) {
        return Ok(());
    }
    child_settled_result(child, expected)
}

/// A child that settled at the expected status, or that is `Disposed`, ends
/// the wait as a success (spec/02 §6, ADR-0189).
fn child_settled_result<N: VmNode>(child: &N, expected: ConstructionStatus) -> VmxResult<()> {
    let status = child.status();
    if status == expected || status == ConstructionStatus::Disposed {
        return Ok(());
    }
    Err(VmxError::Other(format!(
        "child {} settled at {status:?} instead of {expected:?}",
        child.id()
    )))
}

/// Common identity, lifecycle, ownership, and selection contract for VM nodes.
pub trait VmNode: Clone + PartialEq + Send + Sync + 'static {
    /// Returns the stable node identity.
    fn id(&self) -> usize;
    /// Constructs the node.
    fn construct(&self) -> VmxResult<()>;
    /// Destructs the node.
    fn destruct(&self) -> VmxResult<()>;
    /// Disposes the node terminally.
    fn dispose(&self) -> VmxResult<()>;
    /// Returns the current lifecycle status.
    fn status(&self) -> ConstructionStatus;
    /// Sets legacy parent identity for implementations without parent handles.
    fn set_parent_id(&self, parent_id: Option<usize>);
    /// Returns the current parent identity.
    fn parent_id(&self) -> Option<usize>;
    #[doc(hidden)]
    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        self.set_parent_id(parent.as_ref().and_then(ParentHandle::id));
    }
    #[doc(hidden)]
    fn parent_handle(&self) -> Option<ParentHandle> {
        None
    }
    /// Updates the node's container-owned current flag.
    fn set_current_flag(&self, _is_current: bool) {}
    /// Commits the container-owned current flag without publishing it, and
    /// reports whether [`VmNode::publish_current_flag`] must run.
    ///
    /// A container commits the flag under its membership gate, so two
    /// selections that commit in turn leave the flags in commit order
    /// (spec/06 §4.3). It publishes after releasing the gate. Built-in view
    /// models commit silently here and return whether the flag changed;
    /// wrapper nodes should forward both methods. The default commits nothing
    /// and returns `true`, so `publish_current_flag` sets the flag through
    /// [`VmNode::set_current_flag`].
    #[doc(hidden)]
    fn commit_current_flag(&self, _is_current: bool) -> bool {
        true
    }
    /// Publishes a flag that [`VmNode::commit_current_flag`] committed. The
    /// default calls [`VmNode::set_current_flag`].
    #[doc(hidden)]
    fn publish_current_flag(&self, is_current: bool) {
        self.set_current_flag(is_current);
    }
    /// Reports whether the node is current in its container.
    fn is_current(&self) -> bool {
        false
    }
    /// Registers `callback` to run once the node's in-flight construct or
    /// destruct settles and its terminal status is published. Returns `false`
    /// (dropping `callback`) when no transition is in flight.
    ///
    /// Containers use this hook to stay transient until a background child
    /// settles (spec/02 §6). Wrapper nodes should forward it to the wrapped
    /// VM. The default returns `false`. A container then falls back to its
    /// own message hub (spec/11 §4, ADR-0205): when it started the node and,
    /// by the time the start call returned, the hub delivered or queued the
    /// node's Constructing/Destructing status, it waits on that hub for a
    /// status of the node that arrives once the node is no longer in flight,
    /// and rolls back when the node settles anywhere else. Otherwise (the
    /// node publishes on another hub, or the container joined a node
    /// already in flight) it accepts the node while it is still
    /// Constructing/Destructing instead of waiting for it.
    fn when_lifecycle_settled(&self, _callback: LifecycleSettleCallback) -> bool {
        false
    }
    /// Reports whether the node's Constructed state is committed but its
    /// publication has not started yet (a container's sealed construct walk,
    /// spec/06 §5.1). The lifecycle predicates are false meanwhile, so they
    /// agree with the operations, which still see a transition in flight.
    /// Wrapper nodes should forward it. The default returns `false`.
    #[doc(hidden)]
    fn lifecycle_publication_pending(&self) -> bool {
        false
    }
    /// Returns the stream on which the node reports a failed fire-and-forget
    /// background hook. A failed deferred compensation destruct of the node
    /// goes there too (spec/06 §4.2, ADR-0218 rule 7). Wrapper nodes should
    /// forward it. The default returns `None`, and that failure is dropped.
    #[doc(hidden)]
    fn background_failure_stream(&self) -> Option<LifecycleErrorStream> {
        None
    }
    /// Reports whether the node's `dispose()` has started: true from the
    /// start of `dispose()`, before the node publishes `Disposed`. An owner
    /// registers no such node as a member (registered reactive state R11.4).
    /// Wrapper nodes should forward it. The default reports whether the node
    /// is `Disposed`.
    #[doc(hidden)]
    fn disposal_started(&self) -> bool {
        self.status() == ConstructionStatus::Disposed
    }
    /// Activates the node's registered reactive state, when its owner is
    /// activated or it joins an activated owner (registered reactive state
    /// R4.2 c, d). Wrapper nodes should forward it. The default does nothing.
    #[doc(hidden)]
    fn activate_registered_state(&self) {}
}

/// A VM node that the tree walks can visit (spec/13, ADR-0207).
///
/// A container lists its members as type-erased [`TreeNodeRef`] handles, so
/// a walk crosses containers whose children have other types: a
/// [`CompositeVm`](crate::CompositeVm),
/// [`ModeledCompositeVm`](crate::ModeledCompositeVm),
/// [`KeyedCompositeVm`](crate::KeyedCompositeVm) or
/// [`GroupVm`](crate::GroupVm) lists its children, an aggregate lists its
/// present components in `component_1`, `component_2`, … order, and a
/// [`HierarchicalVm`](crate::HierarchicalVm) lists its children. A
/// [`ForwardingCompositeVm`](crate::ForwardingCompositeVm) lists the children
/// of the composite it wraps (ADR-0395). A leaf keeps the default, which lists
/// no children.
pub trait TreeNode: VmNode {
    /// Returns the node's children in traversal order, or the error that
    /// stops their materialization.
    ///
    /// A type implements this method to list its children, its tree-children
    /// hook (spec/13 §2). [`TreeNodeRef::try_children_nodes`] reads it, and
    /// [`walk`](crate::walk), [`walk_expanded`](crate::walk_expanded) and
    /// [`find`](crate::find) read children only through that method, so a
    /// node whose children can fail to load reports that failure to the
    /// caller (spec/13 §6.1, ADR-0170). The default returns no children.
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(Vec::new())
    }

    /// Returns the node's opt-in expansion capability, when present.
    /// [`walk_expanded`](crate::walk_expanded) does not descend into a node
    /// whose capability reports collapsed.
    fn expandable(&self) -> Option<&dyn crate::Expandable> {
        None
    }
}

/// The object-safe view of a [`TreeNode`] behind a [`TreeNodeRef`]. The
/// lifecycle methods serve a member's walks ([`MemberNode`]).
trait ErasedTreeNode: Send + Sync {
    fn node_id(&self) -> usize;
    fn node_status(&self) -> ConstructionStatus;
    fn node_children(&self) -> VmxResult<Vec<TreeNodeRef>>;
    fn node_expandable(&self) -> Option<&dyn crate::Expandable>;
    fn as_any(&self) -> &dyn std::any::Any;
    fn node_type_name(&self) -> &'static str;
    fn node_construct(&self) -> VmxResult<()>;
    fn node_destruct(&self) -> VmxResult<()>;
    fn node_dispose(&self) -> VmxResult<()>;
    fn node_set_parent_id(&self, parent_id: Option<usize>);
    fn node_parent_id(&self) -> Option<usize>;
    fn node_parent_handle(&self) -> Option<ParentHandle>;
    fn node_when_settled(&self, callback: LifecycleSettleCallback) -> bool;
    fn node_publication_pending(&self) -> bool;
    fn node_background_failures(&self) -> Option<LifecycleErrorStream>;
    fn node_disposal_started(&self) -> bool;
    fn node_activate(&self);
}

impl<T: TreeNode> ErasedTreeNode for T {
    fn node_id(&self) -> usize {
        self.id()
    }

    fn node_status(&self) -> ConstructionStatus {
        self.status()
    }

    fn node_construct(&self) -> VmxResult<()> {
        self.construct()
    }

    fn node_destruct(&self) -> VmxResult<()> {
        self.destruct()
    }

    fn node_dispose(&self) -> VmxResult<()> {
        self.dispose()
    }

    fn node_set_parent_id(&self, parent_id: Option<usize>) {
        self.set_parent_id(parent_id);
    }

    fn node_parent_id(&self) -> Option<usize> {
        self.parent_id()
    }

    fn node_parent_handle(&self) -> Option<ParentHandle> {
        self.parent_handle()
    }

    fn node_when_settled(&self, callback: LifecycleSettleCallback) -> bool {
        self.when_lifecycle_settled(callback)
    }

    fn node_publication_pending(&self) -> bool {
        self.lifecycle_publication_pending()
    }

    fn node_background_failures(&self) -> Option<LifecycleErrorStream> {
        self.background_failure_stream()
    }

    fn node_disposal_started(&self) -> bool {
        self.disposal_started()
    }

    fn node_activate(&self) {
        self.activate_registered_state();
    }

    fn node_children(&self) -> VmxResult<Vec<TreeNodeRef>> {
        self.try_children_nodes()
    }

    fn node_expandable(&self) -> Option<&dyn crate::Expandable> {
        self.expandable()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn node_type_name(&self) -> &'static str {
        std::any::type_name::<T>()
    }
}

/// A type-erased handle to a [`TreeNode`], which the tree walks yield.
///
/// A handle shares the node it wraps, as a clone of the node does. It
/// compares equal to another handle for the same node identity.
/// [`downcast`](Self::downcast) returns the concrete node.
///
/// ```
/// use vmx::{walk, ComponentVm, CompositeVm, TreeNodeRef};
///
/// let root = CompositeVm::new("root");
/// let leaf = ComponentVm::new("leaf");
/// root.add(leaf.clone()).unwrap();
///
/// let nodes = walk(&root).unwrap();
/// assert_eq!(nodes, vec![TreeNodeRef::new(root.clone()), TreeNodeRef::new(leaf.clone())]);
/// assert!(nodes[1].downcast::<ComponentVm>() == Some(leaf));
/// assert!(nodes[0].downcast::<ComponentVm>().is_none());
/// ```
#[derive(Clone)]
pub struct TreeNodeRef {
    node: Arc<dyn ErasedTreeNode>,
}

impl TreeNodeRef {
    /// Wraps `node`.
    pub fn new<T: TreeNode>(node: T) -> Self {
        Self {
            node: Arc::new(node),
        }
    }

    /// Returns the wrapped node's identity.
    pub fn id(&self) -> usize {
        self.node.node_id()
    }

    /// Returns the wrapped node's lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.node.node_status()
    }

    /// Returns the wrapped node's Rust type name, for diagnostics.
    pub fn type_name(&self) -> &'static str {
        self.node.node_type_name()
    }

    /// Reports whether the wrapped node is a `T`.
    pub fn is<T: TreeNode>(&self) -> bool {
        self.node.as_any().is::<T>()
    }

    /// Returns the wrapped node as a `T`, or `None` for another type.
    pub fn downcast_ref<T: TreeNode>(&self) -> Option<&T> {
        self.node.as_any().downcast_ref::<T>()
    }

    /// Returns a clone of the wrapped node as a `T`, or `None` for another
    /// type.
    pub fn downcast<T: TreeNode>(&self) -> Option<T> {
        self.downcast_ref::<T>().cloned()
    }

    /// Lists the children that [`walk`](crate::walk),
    /// [`walk_expanded`](crate::walk_expanded) and [`find`](crate::find)
    /// visit below the wrapped node, in walk order (spec/13 §2.1): those that
    /// its [`TreeNode::try_children_nodes`] returns. A leaf has none. The
    /// walks read children only through this method.
    ///
    /// ```
    /// use vmx::{ComponentVm, CompositeVm, TreeNodeRef};
    ///
    /// let root = CompositeVm::new("root");
    /// let leaf = ComponentVm::new("leaf");
    /// root.add(leaf.clone()).unwrap();
    ///
    /// let node = TreeNodeRef::new(root);
    /// assert_eq!(node.try_children_nodes().unwrap(), vec![TreeNodeRef::new(leaf)]);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns the error of [`TreeNode::try_children_nodes`].
    pub fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        let mut children = self.node.node_children()?;
        // The registered members follow the children, each once (registered
        // reactive state R11.6).
        crate::reactive::append_members(self.id(), &mut children);
        Ok(children)
    }

    /// Returns the wrapped node's expansion capability, when present.
    pub fn expandable(&self) -> Option<&dyn crate::Expandable> {
        self.node.node_expandable()
    }
}

impl PartialEq for TreeNodeRef {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for TreeNodeRef {}

/// A member registered with an owner (registered reactive state R11.1): the
/// handle that the walks yield, and the node that the owner's construct and
/// destruct walks transition, through the erased `VmNode` methods.
#[derive(Clone, PartialEq)]
pub(crate) struct MemberNode(pub(crate) TreeNodeRef);

impl VmNode for MemberNode {
    fn id(&self) -> usize {
        self.0.id()
    }

    fn construct(&self) -> VmxResult<()> {
        self.0.node.node_construct()
    }

    fn destruct(&self) -> VmxResult<()> {
        self.0.node.node_destruct()
    }

    fn dispose(&self) -> VmxResult<()> {
        self.0.node.node_dispose()
    }

    fn status(&self) -> ConstructionStatus {
        self.0.status()
    }

    fn set_parent_id(&self, parent_id: Option<usize>) {
        self.0.node.node_set_parent_id(parent_id);
    }

    fn parent_id(&self) -> Option<usize> {
        self.0.node.node_parent_id()
    }

    fn parent_handle(&self) -> Option<ParentHandle> {
        self.0.node.node_parent_handle()
    }

    fn when_lifecycle_settled(&self, callback: LifecycleSettleCallback) -> bool {
        self.0.node.node_when_settled(callback)
    }

    fn lifecycle_publication_pending(&self) -> bool {
        self.0.node.node_publication_pending()
    }

    fn background_failure_stream(&self) -> Option<LifecycleErrorStream> {
        self.0.node.node_background_failures()
    }

    fn disposal_started(&self) -> bool {
        self.0.node.node_disposal_started()
    }

    fn activate_registered_state(&self) {
        self.0.node.node_activate();
    }
}

impl std::fmt::Debug for TreeNodeRef {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TreeNodeRef")
            .field("type", &self.type_name())
            .field("id", &self.id())
            .finish()
    }
}
