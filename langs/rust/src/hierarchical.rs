//! Recursive hierarchical view models, batch attachment, and tree traversal.
//!
//! Spec: `spec/18-hierarchical-vm.md`; ADR-0048 and ADR-0087.

use super::{
    catch_unwind, lock, resume_unwind, thread, Arc, AssertUnwindSafe, ComponentVm, Condvar,
    ConstructionStatus, Dispatcher, Expandable, ExpandableState, Hash, HashMap, HashSet, Message,
    MessageHub, Mutex, NullDispatcher, OnceLock, PropertyChangedMessage, RelayCommand, ThreadId,
    TreeNode, TreeNodeRef, TreeStructureChange, TreeStructureChangedMessage, VmNode, VmxError,
    VmxResult, Weak, HIERARCHY_TOPOLOGY_GATE,
};
use crate::components::{ComponentCommands, LazyCommands};
use crate::reactive::{
    is_probing, keep_probed, library_operation, mutation, mutation_or, probed, OperationKind,
};
use crate::sync_support::wait_for_owner;
use crate::wait_for_graph::{waits, Resource};

type HierChildrenFactory<M, N> =
    Arc<dyn Fn(&HierarchicalVm<M, N>) -> Vec<HierarchicalVm<M, N>> + Send + Sync>;

/// A node's materialized children.
type HierChildren<M, N> = Vec<HierarchicalVm<M, N>>;

// The hook runs only for the node whose identity it names, so tests that
// materialize other trees in parallel never reach it.
#[cfg(test)]
type MaterializationValidationHook = (usize, Box<dyn Fn() + Send + 'static>);

#[cfg(test)]
static MATERIALIZATION_VALIDATION_HOOK: Mutex<Option<MaterializationValidationHook>> =
    Mutex::new(None);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Controls how batch attachment handles items whose parent key is unavailable.
pub enum MissingParentPolicy {
    /// Retain the item at the structural root for a later batch.
    Park,
    /// Reject the item without retaining it.
    Reject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Classifies a non-throwing batch-attachment rejection.
pub enum BatchAttachRejectionReason {
    /// The key already belongs to a node in the existing tree.
    DuplicateExistingKey,
    /// The key appears more than once in the incoming batch.
    DuplicateBatchKey,
    /// The item is already attached to a hierarchy.
    AlreadyAttached,
    /// The selected parent key could not be resolved.
    MissingParent,
    /// The attachment would create a hierarchy cycle.
    Cycle,
    /// A key selector failed or returned an invalid key.
    SelectorFailed,
    /// The final structural attachment failed.
    AttachmentFailed,
}

/// One rejected batch-attachment item with a stable reason and optional detail.
pub struct BatchAttachRejection<N> {
    /// The rejected input item.
    pub item: N,
    /// The stable rejection classification.
    pub reason: BatchAttachRejectionReason,
    /// Optional diagnostic detail from the failing operation.
    pub detail: Option<String>,
}

/// Partitioned outcome of a non-throwing hierarchical batch attachment.
pub struct BatchAttachResult<N> {
    /// Items attached during this batch.
    pub added: Vec<N>,
    /// Items rejected because of duplicate keys.
    pub duplicates: Vec<N>,
    /// Items whose selected parent was unavailable.
    pub orphans: Vec<N>,
    /// Structured rejections in deterministic input order.
    pub rejections: Vec<BatchAttachRejection<N>>,
}

struct BatchAttachCandidate<N, K> {
    item: N,
    key: K,
    parent_key: Option<K>,
    retain_if_missing: bool,
    /// Keys and nodes of the candidate's materialized descendants, in
    /// pre-order (spec/18 §6, ADR-0212). They join the index on attach.
    subtree: Vec<(K, N)>,
}

/// The message of the overlap error that a structural call takes while a
/// children materialization is active. A materialization that would wait
/// inside a wait-for cycle takes it too (ADR-0260).
const MATERIALIZATION_OVERLAP: &str =
    "structural operation overlaps active children materialization";

#[derive(Default)]
struct ChildrenMaterializationState {
    owner: Option<ThreadId>,
    epoch: u64,
    reentered_epoch: u64,
    /// The threads that wait for the materialization to end.
    waiters: usize,
}

impl ChildrenMaterializationState {
    fn waiters(&mut self) -> &mut usize {
        &mut self.waiters
    }
}

/// A recursive modeled VM with lazy children and derived topology properties.
///
/// Hierarchies do not implicitly opt in to expansion. A consumer composes an
/// [`ExpandableState`] with [`compose_expansion`](Self::compose_expansion)
/// when expanded traversal is needed, and [`walk_expanded`] then stops at the
/// node while the state is collapsed (spec/18 §9, ADR-0207). The node itself
/// does not implement [`Expandable`]:
///
/// ```compile_fail
/// use vmx::{Expandable, HierarchicalVm};
///
/// fn requires_expandable<T: Expandable>(_: &T) {}
/// requires_expandable(&HierarchicalVm::new("root", "root".to_string()));
/// ```
///
/// # Node data
///
/// `N` is consumer node data, the Rust form of a `TVM` subclass (spec/18 §2,
/// ADR-0202). Every node of one tree has the same type
/// `HierarchicalVm<M, N>`, so [`parent`](Self::parent),
/// [`children`](Self::children) and [`path`](Self::path) return nodes whose
/// [`node_data`](Self::node_data) needs no downcast. `N` defaults to `()`, so
/// `HierarchicalVm<M>` names a node without data.
///
/// Clones of a node share one `N`, so `N` needs no `Clone` or `PartialEq`.
/// Keep changing state behind interior mutability, such as a `Mutex` or an
/// atomic, and add node methods through an extension trait. `N` must not hold
/// a strong handle to its own node or to an ancestor: that makes a reference
/// cycle, and the nodes are never dropped.
pub struct HierarchicalVm<
    M: Clone + PartialEq + Send + Sync + 'static,
    N: Send + Sync + 'static = (),
> {
    inner: Arc<HierarchicalVmInner<M, N>>,
    materialization_context: Option<u64>,
}

struct HierarchicalVmInner<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> {
    /// The inner component has no commands. The node's commands are in
    /// `commands`, and they reconstruct with the eager child cascade (#1853).
    component: ComponentVm<M>,
    /// The node's commands, built on their first read (#2504).
    commands: LazyCommands,
    node_data: N,
    children: Arc<Mutex<Option<HierChildren<M, N>>>>,
    materializing_children: Arc<(Mutex<ChildrenMaterializationState>, Condvar)>,
    parent: Mutex<Option<Weak<HierarchicalVmInner<M, N>>>>,
    /// The tree root, stamped on every node of a tree (ADR-0247 D1). A root
    /// holds itself. The link is weak, as `parent` is, so no `Rc` cycle forms.
    root: Mutex<Weak<HierarchicalVmInner<M, N>>>,
    children_factory: HierChildrenFactory<M, N>,
    eager_children: Arc<Mutex<bool>>,
    parked_attach_items: Arc<Mutex<Vec<HierarchicalVm<M, N>>>>,
    hub: MessageHub,
    /// The composed expansion capability, set at most once.
    expansion: OnceLock<ExpandableState>,
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> Drop
    for HierarchicalVmInner<M, N>
{
    /// Releases the subtree without recursion (#2204). A plain drop releases
    /// each child inside its parent's drop, one stack frame per level. Here the
    /// children and parked items move onto one work list, and each node is
    /// emptied before it drops. A node that another handle still holds keeps
    /// its subtree until that handle is dropped.
    fn drop(&mut self) {
        let mut pending = take_child_handles(self);
        while let Some(node) = pending.pop() {
            if let Ok(inner) = Arc::try_unwrap(node.inner) {
                pending.extend(take_child_handles(&inner));
                // `inner` drops here with no children left, so it does not recurse.
            }
        }
    }
}

/// The container part of a hierarchical node's core, holding the node and
/// its children weakly: the activation cascade reaches the materialized
/// subtree (R4.1 step 2), and the owner chain steps to the node's parent
/// (R11.3).
struct HierarchyPart<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> {
    children: Weak<Mutex<Option<HierChildren<M, N>>>>,
    node: Weak<HierarchicalVmInner<M, N>>,
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static>
    crate::reactive::ContainerPart for HierarchyPart<M, N>
{
    fn cascade(&self) {
        let children = self
            .children
            .upgrade()
            .and_then(|children| lock(&children).clone())
            .unwrap_or_default();
        crate::reactive::activate_subtree(
            children,
            |node: &HierarchicalVm<M, N>| node.node_core().clone(),
            |node: &HierarchicalVm<M, N>| lock(&node.inner.children).clone().unwrap_or_default(),
        );
    }

    fn hierarchy_parent(&self) -> Option<crate::component_core::ComponentCore> {
        let node = self.node.upgrade()?;
        let parent = lock(&node.parent).as_ref().and_then(Weak::upgrade)?;
        Some(parent.component.node_core().clone())
    }
}

/// Moves a node's child and parked-item handles out of it, so that the caller
/// can drop them one at a time.
fn take_child_handles<M, N>(inner: &HierarchicalVmInner<M, N>) -> Vec<HierarchicalVm<M, N>>
where
    M: Clone + PartialEq + Send + Sync + 'static,
    N: Send + Sync + 'static,
{
    let mut handles = lock(&inner.children).take().unwrap_or_default();
    handles.append(&mut lock(&inner.parked_attach_items));
    handles
}

/// Whether the children factory of a node runs now for a development check,
/// and whether it read the node's children.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Building {
    No,
    Running,
    Reentered,
}

/// A node with the children that a development check made for it. The node is
/// kept with them, so that its address stays its own.
#[derive(Clone)]
struct ProbedChildren<T>(T, Vec<T>);

/// The node that a development check linked a child to.
#[derive(Clone)]
struct ProbedParent<T>(T);

/// Commits the tree's native nodes that a structural change changed, each
/// `(node, "children")` or `(node, "parent")`, as one write (R15.1, R15.2).
fn commit_structure<'a, M, N>(
    changed: impl IntoIterator<Item = (&'a HierarchicalVm<M, N>, &'static str)>,
) where
    M: Clone + PartialEq + Send + Sync + 'static,
    N: Send + Sync + 'static,
{
    for (node, name) in changed {
        crate::reactive::commit_native(node.node_core(), &[name]);
    }
}

/// The nodes that a change of the child list of `node` to or from `children`
/// changes: its `children` and each child's `parent`.
fn structure_of<'a, M, N>(
    node: &'a HierarchicalVm<M, N>,
    children: &'a [HierarchicalVm<M, N>],
) -> impl Iterator<Item = (&'a HierarchicalVm<M, N>, &'static str)>
where
    M: Clone + PartialEq + Send + Sync + 'static,
    N: Send + Sync + 'static,
{
    std::iter::once((node, "children")).chain(children.iter().map(|child| (child, "parent")))
}

impl<M: Clone + PartialEq + Send + Sync + 'static> HierarchicalVm<M> {
    /// Creates a leaf-like VM whose children factory initially returns no children.
    pub fn new(name: impl Into<String>, model: M) -> Self {
        Self::with_children_factory(name, model, |_| Vec::new(), false, MessageHub::new())
    }

    /// Creates a VM with an explicit lazy or eager children factory.
    pub fn with_children_factory<F>(
        name: impl Into<String>,
        model: M,
        children_factory: F,
        eager_children: bool,
        hub: MessageHub,
    ) -> Self
    where
        F: Fn(&Self) -> Vec<Self> + Send + Sync + 'static,
    {
        Self::with_node_data(name, model, (), children_factory, eager_children, hub)
    }

    /// Creates an immutable hierarchy builder.
    pub fn builder() -> HierarchicalVmBuilder<M> {
        HierarchicalVmBuilder::new()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> HierarchicalVm<M, N> {
    /// Creates a VM that carries consumer node data, with an explicit lazy or
    /// eager children factory.
    ///
    /// ```
    /// use vmx::{HierarchicalVm, MessageHub};
    ///
    /// struct FolderData {
    ///     size: u64,
    /// }
    ///
    /// let root = HierarchicalVm::with_node_data(
    ///     "root",
    ///     "root".to_string(),
    ///     FolderData { size: 1 },
    ///     |_| {
    ///         vec![HierarchicalVm::with_node_data(
    ///             "child",
    ///             "child".to_string(),
    ///             FolderData { size: 2 },
    ///             |_| Vec::new(),
    ///             false,
    ///             MessageHub::new(),
    ///         )]
    ///     },
    ///     false,
    ///     MessageHub::new(),
    /// );
    ///
    /// let child = &root.children()[0];
    /// assert_eq!(child.node_data().size, 2);
    /// assert_eq!(child.parent().unwrap().node_data().size, 1);
    /// ```
    pub fn with_node_data<F>(
        name: impl Into<String>,
        model: M,
        node_data: N,
        children_factory: F,
        eager_children: bool,
        hub: MessageHub,
    ) -> Self
    where
        F: Fn(&Self) -> Vec<Self> + Send + Sync + 'static,
    {
        Self {
            inner: Arc::new_cyclic(|this| {
                // Invariant: `HierarchicalVm::hub()` (emitted by
                // `impl_component_family!`) returns the component core's hub.
                // That is this `hub` clone, the same hub as `inner.hub`, only
                // while nothing calls `detach_hub` on this component. Only
                // `FormVm` detaches a hub, so a hierarchical node must never be
                // detached.
                let component = ComponentVm::with_model_without_commands(
                    name,
                    model,
                    hub.clone(),
                    NullDispatcher::new(),
                );
                crate::reactive::set_class(component.node_core(), "HierarchicalVm");
                let children: Arc<Mutex<Option<HierChildren<M, N>>>> = Arc::new(Mutex::new(None));
                crate::reactive::set_container_part(
                    component.node_core(),
                    HierarchyPart {
                        children: Arc::downgrade(&children),
                        node: this.clone(),
                    },
                );
                HierarchicalVmInner {
                    component,
                    commands: LazyCommands::default(),
                    node_data,
                    children,
                    materializing_children: Arc::new((
                        Mutex::new(ChildrenMaterializationState::default()),
                        Condvar::new(),
                    )),
                    parent: Mutex::new(None),
                    root: Mutex::new(this.clone()),
                    children_factory: Arc::new(children_factory),
                    eager_children: Arc::new(Mutex::new(eager_children)),
                    parked_attach_items: Arc::new(Mutex::new(Vec::new())),
                    hub,
                    expansion: OnceLock::new(),
                }
            }),
            materialization_context: None,
        }
    }

    /// Composes `expansion` as this node's opt-in expansion capability.
    ///
    /// [`TreeNode::expandable`] then returns it, so [`walk_expanded`] yields
    /// this node but not its descendants while `expansion` is collapsed.
    /// Clones of the node share the composition. The node does not dispose
    /// the state; the caller keeps that ownership.
    ///
    /// ```
    /// use vmx::{walk_expanded, ExpandableState, HierarchicalVm};
    ///
    /// let root = HierarchicalVm::new("root", "root".to_string());
    /// root.add_child(HierarchicalVm::new("child", "child".to_string())).unwrap();
    /// let expansion = ExpandableState::new();
    /// root.compose_expansion(expansion.clone()).unwrap();
    /// assert_eq!(walk_expanded(&root).unwrap().len(), 1);
    ///
    /// expansion.expand();
    /// assert_eq!(walk_expanded(&root).unwrap().len(), 2);
    /// ```
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::InvalidArgument`] when the node already composes
    /// an expansion state; the first composition stays.
    pub fn compose_expansion(&self, expansion: ExpandableState) -> VmxResult<()> {
        self.inner.expansion.set(expansion).map_err(|_| {
            VmxError::InvalidArgument("the node already composes an expansion state".to_string())
        })
    }

    /// Returns the composed expansion state, when present.
    pub fn expansion(&self) -> Option<&ExpandableState> {
        self.inner.expansion.get()
    }

    /// Returns this node's own consumer node data. Clones of this node share it.
    pub fn node_data(&self) -> &N {
        &self.inner.node_data
    }

    /// Returns this node's stable identity.
    pub fn id(&self) -> usize {
        self.inner.component.id()
    }

    /// Returns this node's name.
    pub fn name(&self) -> String {
        self.inner.component.name()
    }

    /// Returns the canonical component family discriminator.
    pub fn view_model_type(&self) -> crate::ViewModelType {
        self.inner.component.view_model_type()
    }

    /// Returns this node's model.
    pub fn model(&self) -> M {
        self.inner.component.model()
    }

    /// Returns this node's hint.
    pub fn hint(&self) -> String {
        self.inner.component.hint()
    }

    /// Replaces the hook invoked during construction (spec/02 §2.2,
    /// ADR-0203).
    ///
    /// The hook runs once in the `Constructing` phase, before an eager node
    /// constructs its children. An `Err` (or a panic) rolls the node back to
    /// `Destructed`, as for [`ComponentVm::on_construct`]. The hook must not
    /// capture this node or a value that holds it (#750).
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

    /// Replaces the hook invoked during destruction (spec/02 §2.2,
    /// ADR-0203). The hook must not capture this node (#750).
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

    /// Replaces the hook invoked during disposal (spec/02 §2.2, ADR-0203).
    /// The hook must not capture this node (#750).
    ///
    /// The closure is released when disposal completes, and a closure set after that is
    /// dropped (ADR-0289). A closure that captures a clone of this view-model keeps it
    /// alive until `dispose()`.
    pub fn on_dispose<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.component.on_dispose(hook);
    }

    /// Returns this node's parent, when attached.
    ///
    /// `parent` and `children` are the tree's native nodes (R15.1): `is_root`,
    /// `depth` and `path` read the parent links, and `is_leaf`, `is_first`
    /// and `is_last` the child lists, so a computed over any of them follows
    /// the structure.
    pub fn parent(&self) -> Option<Self> {
        crate::reactive::track_native(self.node_core(), "parent");
        let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        self.parent_unlocked()
    }

    fn parent_unlocked(&self) -> Option<Self> {
        if let Some(ProbedParent(parent)) = probed(self.probe_key()) {
            return Some(parent);
        }
        lock(&self.inner.parent)
            .as_ref()
            .and_then(Weak::upgrade)
            .map(|inner| Self {
                inner,
                materialization_context: None,
            })
    }

    /// Returns the root of this node's tree, the node with no parent (ADR-0247
    /// D1). The stamped root answers in O(1). A stamped root that has been
    /// dropped no longer names this node's tree, so the parent links give the
    /// top of the tree instead, in O(depth) (ADR-0249 §2.1), as they do in a
    /// development check, whose links are stamped nowhere (R19.1).
    fn root_unlocked(&self) -> Self {
        let stamped = lock(&self.inner.root).upgrade();
        if let Some(inner) = stamped.filter(|_| !is_probing()) {
            return Self {
                inner,
                materialization_context: None,
            };
        }
        let mut current = Self {
            inner: Arc::clone(&self.inner),
            materialization_context: None,
        };
        while let Some(parent) = current.parent_unlocked() {
            current = parent;
        }
        current
    }

    /// Stamps every materialized node of this subtree with `root` (ADR-0247
    /// D1). The traversal uses an explicit stack. The caller holds
    /// `HIERARCHY_TOPOLOGY_GATE`.
    fn restamp_subtree_unlocked(&self, root: &Weak<HierarchicalVmInner<M, N>>) {
        let mut stack = vec![Arc::clone(&self.inner)];
        while let Some(node) = stack.pop() {
            *lock(&node.root) = root.clone();
            if let Some(children) = lock(&node.children).as_ref() {
                stack.extend(children.iter().map(|child| Arc::clone(&child.inner)));
            }
        }
    }

    /// Adds or transfers `child` beneath this node.
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::Disposed`] when this node or the child's current
    /// parent is disposed, also when the call would do nothing (spec/18 §7.1).
    /// Returns [`VmxError::InconsistentParent`] when a container holds `child`
    /// (ADR-0009 §2.46).
    pub fn add_child(&self, child: Self) -> VmxResult<()> {
        mutation("HierarchicalVm::add_child()", || {
            self.reject_structural_reentry()?;
            self.reject_if_disposed()?;
            self.attach_child(&child, false)
        })
    }

    /// Removes `child` from this node without disposing it.
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::Disposed`] when this node is disposed, also when
    /// `child` is not a member (spec/18 §7.1).
    pub fn remove_child(&self, child: &Self) -> VmxResult<()> {
        mutation("HierarchicalVm::remove_child()", || {
            self.remove_child_now(child)
        })
    }

    fn remove_child_now(&self, child: &Self) -> VmxResult<()> {
        self.reject_structural_reentry()?;
        self.reject_if_disposed()?;
        self.try_children()?;
        let removed = {
            let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
            let mut children = lock(&self.inner.children);
            let children = children.as_mut().expect("children materialized");
            let removed = children
                .iter()
                .position(|candidate| candidate == child)
                .map(|index| (children.remove(index), index));
            if let Some((removed, _)) = &removed {
                removed.set_parent_state(None);
            }
            removed
        };
        let Some((removed, index)) = removed else {
            return Ok(());
        };
        // R15.2: the structure commits as one write before the first send.
        commit_structure([(self, "children"), (&removed, "parent")]);
        self.send_structure(TreeStructureChange::Removed, removed.id(), index as isize);
        // The structure message goes first; the child's Parent message follows,
        // so a change made by a Parent subscriber is published after it (ADR-0284).
        removed.publish_parent_changed();
        Ok(())
    }

    /// Transfers `child` from its current parent beneath this node.
    ///
    /// # Errors
    ///
    /// Returns [`VmxError::Disposed`] when this node or the child's current
    /// parent is disposed (spec/18 §7.1). Returns
    /// [`VmxError::InconsistentParent`] when a container holds `child`
    /// (ADR-0009 §2.46).
    pub fn reparent_child(&self, child: &Self) -> VmxResult<()> {
        mutation("HierarchicalVm::reparent_child()", || {
            self.reject_structural_reentry()?;
            self.reject_if_disposed()?;
            self.attach_child(child, true)
        })
    }

    fn attach_child(&self, child: &Self, explicit_reparent: bool) -> VmxResult<()> {
        // A disposed parent's child list is frozen, so a transfer out of it
        // refuses before the receiver materializes (spec/18 §7.1).
        if let Some(parent) = child.parent() {
            parent.reject_if_disposed()?;
        }
        // Materialize the destination before detaching so a child factory
        // failure cannot orphan an attached child.
        let (reparented, index, old_parent) = loop {
            self.try_children()?;
            let attached = {
                let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
                if lock(&self.inner.children).is_none() {
                    None
                } else {
                    let old_parent = child.parent_unlocked();
                    // Check again: the parent can change during materialization.
                    if let Some(parent) = &old_parent {
                        parent.reject_if_disposed()?;
                    }
                    self.ensure_not_reparenting_cycle_unlocked(child)?;
                    // R11.3: a hierarchy refuses a view-model that has an
                    // owner, before it changes anything.
                    if crate::tree::has_member_owner(child.id()) {
                        return Err(crate::tree::owned_child_refusal(child.id()));
                    }
                    if old_parent.as_ref() == Some(self) {
                        return Ok(());
                    }
                    // A node that a container holds keeps that link: the tree
                    // attach is refused (ADR-0470, ADR-0009 §2.46).
                    if crate::VmNode::parent_handle(child).is_some() {
                        return Err(VmxError::InconsistentParent);
                    }
                    let reparented = explicit_reparent || old_parent.is_some();
                    if let Some(parent) = &old_parent {
                        if let Some(children) = lock(&parent.inner.children).as_mut() {
                            children.retain(|candidate| candidate != child);
                        }
                    }
                    let mut children = lock(&self.inner.children);
                    let children = children.as_mut().expect("children materialized");
                    let index = children.len();
                    if !children.iter().any(|candidate| candidate == child) {
                        children.push(child.clone());
                    }
                    child.set_parent_state(Some(self.clone()));
                    // HIER-047: items parked while the child was a structural root
                    // join the receiver's structural root. This runs only after the
                    // link succeeded, and under the topology gate.
                    let moved = std::mem::take(&mut *lock(&child.inner.parked_attach_items));
                    if !moved.is_empty() {
                        let receiver_root = self.root_unlocked();
                        lock(&receiver_root.inner.parked_attach_items).extend(moved);
                    }
                    Some((reparented, index, old_parent))
                }
            };
            if let Some(attached) = attached {
                break attached;
            }
        };
        // R15.2: the structure commits as one write before the first send.
        // The old parent's children change too, though it sends nothing.
        let old_children = old_parent.as_ref().map(|parent| (parent, "children"));
        commit_structure(
            [(self, "children"), (child, "parent")]
                .into_iter()
                .chain(old_children),
        );
        let (change, index) = if reparented {
            (TreeStructureChange::Reparented, -1)
        } else {
            (TreeStructureChange::Added, index as isize)
        };
        self.send_structure(change, child.id(), index);
        // The structure message goes first; the child's Parent message follows,
        // so a change made by a Parent subscriber is published after it (ADR-0284).
        child.publish_parent_changed();
        // R4.2 (c): a child added under an activated node is activated.
        if crate::reactive::is_activated(self.node_core()) {
            crate::reactive::activate_core(child.node_core());
        }
        Ok(())
    }

    /// Returns the number of missing-parent items parked at the structural root.
    pub fn parked_attach_count(&self) -> usize {
        lock(&self.tree_root().inner.parked_attach_items).len()
    }

    /// Keeps `item` pending at the structural root unless the root is disposed.
    /// The status check and the push share the lock, so a dispose that landed
    /// first leaves nothing parked (spec/18 §7.1). Returns whether it was kept.
    fn keep_pending(root: &Self, item: &Self) -> bool {
        let mut pending = lock(&root.inner.parked_attach_items);
        if root.status() == ConstructionStatus::Disposed {
            return false;
        }
        pending.push(item.clone());
        true
    }

    /// Rejects a candidate whose selector failed. A parked candidate stays
    /// pending unless the root is disposed, and then it reports
    /// `AttachmentFailed` (spec/18 §7.1).
    fn selector_rejection(
        root: &Self,
        item: Self,
        was_parked: bool,
        detail: Option<String>,
    ) -> BatchAttachRejection<Self> {
        if was_parked && !Self::keep_pending(root, &item) {
            return BatchAttachRejection {
                item,
                reason: BatchAttachRejectionReason::AttachmentFailed,
                detail: Some(VmxError::Disposed.to_string()),
            };
        }
        BatchAttachRejection {
            item,
            reason: BatchAttachRejectionReason::SelectorFailed,
            detail,
        }
    }

    /// Attaches an out-of-order batch by stable item and parent keys.
    ///
    /// When this node or its structural root is disposed, every item is
    /// returned as an [`BatchAttachRejectionReason::AttachmentFailed`]
    /// rejection and nothing is parked (spec/18 §7.1).
    pub fn attach_many<K, FKey, FParent>(
        &self,
        items: Vec<Self>,
        key_of: FKey,
        parent_key_of: FParent,
        on_missing_parent: MissingParentPolicy,
    ) -> BatchAttachResult<Self>
    where
        K: Clone + Eq + Hash,
        FKey: Fn(&Self) -> VmxResult<K>,
        FParent: Fn(&Self) -> VmxResult<Option<K>>,
    {
        // R5.7, R16.7: inside an evaluation frame the call is refused as a
        // structural refusal is: every item is rejected and nothing changes.
        let refused = crate::reactive::refuse_in_frame("HierarchicalVm::attach_many()")
            .map_err(crate::reactive::vmx_error)
            .and_then(|()| self.reject_structural_reentry())
            .and_then(|()| {
                self.reject_if_disposed()?;
                self.tree_root().reject_if_disposed()
            });
        if let Err(error) = refused {
            return BatchAttachResult {
                added: Vec::new(),
                duplicates: Vec::new(),
                orphans: Vec::new(),
                rejections: items
                    .into_iter()
                    .map(|item| BatchAttachRejection {
                        item,
                        reason: BatchAttachRejectionReason::AttachmentFailed,
                        detail: Some(error.to_string()),
                    })
                    .collect(),
            };
        }
        library_operation(OperationKind::Mutation, || {
            let mut batch = BatchAttach::<M, N, K>::new(self.tree_root(), items, on_missing_parent);
            if batch.index_existing(&key_of) {
                batch.classify(&key_of, &parent_key_of);
                batch.resolve_parents();
                batch.classify_unresolved();
            }
            batch.into_result()
        })
    }

    /// Materializes and returns this node's ordered children.
    ///
    /// # Panics
    ///
    /// Panics when the children factory returns structurally invalid output
    /// (a duplicate child, this node or an ancestor, an already-parented child,
    /// or a child that a container holds) or re-enters structural
    /// materialization on its receiver. It also panics when the call would close
    /// a wait-for cycle by waiting for another thread's materialization
    /// (ADR-0260); that panic names the refused wait.
    /// This is the fail-fast accessor of spec/18 §4 and ADR-0127, matching
    /// Swift's `children`; use [`try_children`](Self::try_children) to receive
    /// the error instead.
    pub fn children(&self) -> Vec<Self> {
        self.try_children().unwrap_or_else(|error| {
            if matches!(&error, VmxError::InvalidArgument(message)
                if message.as_str() == MATERIALIZATION_OVERLAP)
            {
                panic!("children materialization would close a wait-for cycle: {error}");
            }
            panic!("children factory returned structurally invalid output: {error}")
        })
    }

    /// Materializes children after atomically validating the complete factory
    /// snapshot. Invalid output leaves the hierarchy unchanged and can be retried.
    /// A call that would close a wait-for cycle by waiting for another thread's
    /// materialization returns the structural overlap error instead of waiting
    /// (ADR-0260).
    pub fn try_children(&self) -> VmxResult<Vec<Self>> {
        // A read that materializes is a getter (R5.7): the factory's change
        // commits as a library change, and the read records the node after it.
        let children = self.materialize_children();
        crate::reactive::track_native(self.node_core(), "children");
        children
    }

    /// Reports whether this node holds a child cache (spec 18 §4.1).
    pub fn is_children_materialized(&self) -> bool {
        let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        lock(&self.inner.children).is_some()
    }

    /// Reports whether this node has no parent.
    pub fn is_root(&self) -> bool {
        self.parent().is_none()
    }

    /// Reports whether this node has no children.
    ///
    /// # Panics
    ///
    /// Materializes this node's children through [`children`](Self::children), so it panics
    /// under the same conditions.
    pub fn is_leaf(&self) -> bool {
        self.children().is_empty()
    }

    /// Returns this node's zero-based depth from the root.
    pub fn depth(&self) -> usize {
        let mut depth = 0;
        let mut current = self.parent();
        while let Some(parent) = current {
            depth += 1;
            current = parent.parent();
        }
        depth
    }

    /// Returns the root-to-self path.
    pub fn path(&self) -> Vec<Self> {
        let mut path = vec![self.clone()];
        let mut current = self.parent();
        while let Some(parent) = current {
            current = parent.parent();
            path.push(parent);
        }
        path.reverse();
        path
    }

    /// Reports whether this is the first child of its parent.
    ///
    /// # Panics
    ///
    /// Materializes the parent's children through [`children`](Self::children), so it panics
    /// under the same conditions.
    pub fn is_first(&self) -> bool {
        self.parent()
            .and_then(|parent| parent.children().first().cloned())
            .map(|first| first == *self)
            .unwrap_or(false)
    }

    /// Reports whether this is the last child of its parent.
    ///
    /// # Panics
    ///
    /// Materializes the parent's children through [`children`](Self::children), so it panics
    /// under the same conditions.
    pub fn is_last(&self) -> bool {
        self.parent()
            .and_then(|parent| parent.children().last().cloned())
            .map(|last| last == *self)
            .unwrap_or(false)
    }

    /// Constructs this node and, when configured eager, its direct children.
    ///
    /// The eager option applies to this node's children only. It continues
    /// deeper only through children that are eager themselves.
    pub fn construct(&self) -> VmxResult<()> {
        if !*lock(&self.inner.eager_children) {
            return self.inner.component.construct();
        }
        // Cascade inside this node's own Constructing phase: a rejected
        // transition (disposed or already constructed) constructs no child, and
        // the parent reaches Constructed only after every child that this
        // cascade constructs (spec/18 §3).
        self.inner.component.construct_with(|| {
            for child in self.try_children()? {
                self.inner
                    .component
                    .core
                    .transition_child(&child, crate::LifecycleOperation::Construct)?;
            }
            Ok(())
        })
    }

    /// Returns this node's lifecycle status.
    pub fn status(&self) -> ConstructionStatus {
        self.inner.component.status()
    }

    /// Builds the node's command set over its component core (#1853).
    ///
    /// The reconstruct action runs this node's `reconstruct`, with the eager
    /// child cascade. It holds the node weakly, so a stored command keeps no
    /// node alive (#750), and the predicate is false once the node is gone
    /// (#1483).
    fn build_commands(
        component: &ComponentVm<M>,
        node: &Weak<HierarchicalVmInner<M, N>>,
    ) -> ComponentCommands {
        let alive = {
            let node = node.clone();
            move || node.strong_count() > 0
        };
        let reconstruct = {
            let node = node.clone();
            move || match node.upgrade() {
                Some(inner) => HierarchicalVm {
                    inner,
                    materialization_context: None,
                }
                .reconstruct(),
                None => Ok(()),
            }
        };
        ComponentCommands::with_liveness(&component.core, alive, reconstruct)
    }

    /// Returns the node's command set, building it on the first read (#2504).
    fn commands_set(&self) -> ComponentCommands {
        self.inner.commands.get_or_build(|| {
            Self::build_commands(&self.inner.component, &Arc::downgrade(&self.inner))
        })
    }

    /// Destructs this node. Its children are not destructed (spec/18 §3).
    pub fn destruct(&self) -> VmxResult<()> {
        self.inner.component.destruct()
    }

    /// Destructs and then constructs this node. The construct phase is the
    /// eager child cascade of [`Self::construct`], so an eager node constructs
    /// its children again (spec/18 §3, #1853).
    ///
    /// # Errors
    ///
    /// The destruct's error, or [`VmxError::InvalidLifecycleTransition`] when
    /// the node is not constructed (for example, when it is disposed).
    pub fn reconstruct(&self) -> VmxResult<()> {
        let core = &self.inner.component.core;
        let admission = core.admit_reconstruct()?;
        self.destruct()?;
        // A background destruct can settle later, so the construct phase is
        // stored on the core. It holds the node weakly (#750), and a node that
        // is gone skips it.
        let inner = Arc::downgrade(&self.inner);
        core.construct_after_destruct(admission, move |core| {
            let Some(inner) = inner.upgrade() else {
                return Ok(());
            };
            let node = Self {
                inner,
                materialization_context: None,
            };
            core.transition_with(crate::LifecycleOperation::Construct, || {
                if *lock(&node.inner.eager_children) {
                    for child in node.try_children()? {
                        core.transition_child(&child, crate::LifecycleOperation::Construct)?;
                    }
                }
                Ok(())
            })
        })
    }

    /// Reports whether this node is constructed.
    pub fn is_constructed(&self) -> bool {
        self.inner.component.is_constructed()
    }

    /// Reports whether this constructed node can select itself through its
    /// composite.
    pub fn can_select(&self) -> bool {
        self.inner.component.can_select()
    }

    /// Selects this node through its owning selectable composite.
    pub fn select(&self) {
        self.inner.component.select();
    }

    /// Reports whether this node can deselect itself through its composite.
    pub fn can_deselect(&self) -> bool {
        self.inner.component.can_deselect()
    }

    /// Deselects this node through its owning selectable composite.
    pub fn deselect(&self) {
        self.inner.component.deselect();
    }

    /// Reports whether this node is current in its owning container.
    pub fn is_current(&self) -> bool {
        self.inner.component.is_current()
    }

    /// Returns the stable command that selects this node through its parent.
    pub fn select_command(&self) -> RelayCommand {
        self.commands_set().select()
    }

    /// Returns the stable command that deselects this node through its parent.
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

    /// Returns the stable command that destructs and reconstructs this node,
    /// with the eager child cascade (#1853).
    pub fn reconstruct_command(&self) -> RelayCommand {
        self.commands_set().reconstruct()
    }

    /// Detaches materialized children so the factory runs on the next read.
    ///
    /// A disposed node returns without a change (spec/18 §7.1).
    pub fn invalidate_children(&self) {
        mutation_or("HierarchicalVm::invalidate_children()", (), || {
            self.invalidate_children_now();
        });
    }

    fn invalidate_children_now(&self) {
        if self.reject_structural_reentry().is_err() || self.reject_if_disposed().is_err() {
            return;
        }
        let discarded = {
            let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
            let discarded = lock(&self.inner.children).take();
            if let Some(children) = &discarded {
                for child in children {
                    let attached_to_self = child.parent_unlocked().as_ref() == Some(self);
                    if attached_to_self {
                        child.set_parent_state(None);
                    }
                }
            }
            discarded
        };
        // R15.2: the cache and the detached children's links commit as one
        // write before the send.
        if let Some(children) = &discarded {
            commit_structure(structure_of(self, children));
        }
        // Discarded children are dropped after the topology gate is released.
        let was_materialized = discarded.is_some();
        drop(discarded);
        if was_materialized {
            self.send_message(Message::PropertyChanged(PropertyChangedMessage {
                sender_id: self.id(),
                sender_name: self.name().into(),
                property_name: "children".into(),
            }));
        }
    }

    /// Invalidates this node and every currently materialized descendant.
    ///
    /// A disposed node returns without a change. A disposed descendant keeps
    /// its cache, and its materialized children are still invalidated
    /// (spec/18 §7.1).
    pub fn invalidate_subtree(&self) {
        mutation_or("HierarchicalVm::invalidate_subtree()", (), || {
            if self.reject_structural_reentry().is_err() || self.reject_if_disposed().is_err() {
                return;
            }
            self.invalidate_subtree_from_live_ancestor();
        });
    }

    fn invalidate_subtree_from_live_ancestor(&self) {
        // Each entry holds a node and whether its children are already done.
        // The explicit stack keeps the recursive order, in which a node's
        // children are invalidated before the node itself, and needs no call
        // frame per tree level (ADR-0247 D3).
        let mut stack = vec![(self.clone(), false)];
        while let Some((node, children_done)) = stack.pop() {
            if children_done {
                node.invalidate_children_now();
                continue;
            }
            if node.reject_structural_reentry().is_err() {
                continue;
            }
            let materialized_children = lock(&node.inner.children).clone();
            if let Some(children) = materialized_children {
                stack.push((node, true));
                stack.extend(children.into_iter().rev().map(|child| (child, false)));
            }
        }
    }

    /// Disposes this node and clears parked batch items. Children are not
    /// disposed, destructed, detached, or reparented (spec/18-hierarchical-vm.md
    /// §3).
    pub fn dispose(&self) -> VmxResult<()> {
        crate::reactive::lifecycle("dispose()", || self.dispose_now())
    }

    fn dispose_now(&self) -> VmxResult<()> {
        let result = self.inner.component.dispose();
        // Taken after the status changes, so an attach that checked it before
        // then cannot park an item that survives the dispose (spec/18 §7.1).
        let parked = std::mem::take(&mut *lock(&self.inner.parked_attach_items));
        // Parked items are dropped after the lock is released.
        drop(parked);
        // The node's own commands leave the hub with the node (#1853).
        self.inner.commands.dispose();
        result
    }

    fn materialize_children(&self) -> VmxResult<Vec<Self>> {
        if is_probing() {
            return self.probe_children();
        }
        let current = thread::current().id();
        let epoch = loop {
            let topology = lock(&HIERARCHY_TOPOLOGY_GATE);
            if let Some(children) = lock(&self.inner.children).clone() {
                return Ok(children);
            }

            let (state_lock, ready) = &*self.inner.materializing_children;
            let mut state = lock(state_lock);
            if let Some(children) = lock(&self.inner.children).clone() {
                return Ok(children);
            }
            match state.owner {
                None => {
                    state.epoch = state.epoch.wrapping_add(1).max(1);
                    let epoch = state.epoch;
                    state.owner = Some(current);
                    drop(state);
                    drop(topology);
                    break epoch;
                }
                Some(active)
                    if active == current || self.materialization_context == Some(state.epoch) =>
                {
                    state.reentered_epoch = state.epoch;
                    return Err(VmxError::InvalidArgument(
                        "children factory re-entered structural materialization".to_string(),
                    ));
                }
                Some(owner) => {
                    drop(topology);
                    // The returned guard is released here. The loop locks the
                    // state again on its next pass, so it is never read.
                    let (returned, refused) = wait_for_owner(
                        state_lock,
                        ready,
                        state,
                        ChildrenMaterializationState::waiters,
                        self.materialization_resource(),
                        owner,
                    );
                    drop(returned);
                    if refused {
                        // The wait would close a wait-for cycle, so the call
                        // takes the overlap error that a structural call takes
                        // while a materialization is active (ADR-0260).
                        return Err(VmxError::InvalidArgument(
                            MATERIALIZATION_OVERLAP.to_string(),
                        ));
                    }
                }
            }
        };

        let factory_receiver = Self {
            inner: Arc::clone(&self.inner),
            materialization_context: Some(epoch),
        };
        let generated = catch_unwind(AssertUnwindSafe(|| {
            (self.inner.children_factory)(&factory_receiver)
        }));
        let children = match generated {
            Ok(children) => children,
            Err(error) => {
                // A factory that re-entered materialization on its receiver
                // (for example through `is_leaf` or `children`) received the
                // re-entry error, and `children` turned it into a panic. Report
                // the re-entry as this call's error instead of re-raising it.
                let reentered = {
                    let state = lock(&self.inner.materializing_children.0);
                    state.epoch == epoch && state.reentered_epoch == epoch
                };
                self.finish_children_materialization(epoch);
                if reentered {
                    drop(error);
                    return Err(VmxError::InvalidArgument(
                        "children factory re-entered structural materialization".to_string(),
                    ));
                }
                resume_unwind(error);
            }
        };
        let mut owner_released = false;
        let committed = (|| -> VmxResult<Vec<Self>> {
            let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
            #[cfg(test)]
            if let Some((node, hook)) = lock(&MATERIALIZATION_VALIDATION_HOOK).as_ref() {
                if *node == self.id() {
                    hook();
                }
            }
            self.validate_children_unlocked(&children)?;
            let (materialization_state, ready) = &*self.inner.materializing_children;
            let mut materialization_state = lock(materialization_state);
            if materialization_state.epoch != epoch
                || materialization_state.owner != Some(current)
                || materialization_state.reentered_epoch == epoch
            {
                return Err(VmxError::InvalidArgument(
                    "children factory re-entered a structural operation".to_string(),
                ));
            }
            for child in &children {
                child.set_parent_state(Some(Self {
                    inner: Arc::clone(&self.inner),
                    materialization_context: None,
                }));
            }
            *lock(&self.inner.children) = Some(children.clone());
            let result = children.clone();
            materialization_state.owner = None;
            self.release_materialization_waiters(&materialization_state);
            drop(materialization_state);
            ready.notify_all();
            owner_released = true;
            Ok(result)
        })();
        if !owner_released {
            self.finish_children_materialization(epoch);
        }
        // First materialization is initial construction, not a parent *change*:
        // the children are born as this node's children. Emitting
        // PropertyChanged("parent") here would publish N spurious hub messages on
        // the first lazy children() access. The other four flavors assign the
        // parent silently on hydration (see the C# note in HierarchicalVM); real
        // reparents/detaches still emit via publish_parent_changed elsewhere.
        if let Ok(children) = &committed {
            // R15.2: the new cache and the children's links are one library
            // change. Inside a frame it is marked when the outermost
            // evaluation returns.
            library_operation(OperationKind::Mutation, || {
                commit_structure(structure_of(self, children));
            });
            // R4.2 (c): children that materialize under an activated node.
            if crate::reactive::is_activated(self.node_core()) {
                for child in children {
                    crate::reactive::activate_core(child.node_core());
                }
            }
        }
        committed
    }

    /// Checks the output of the children factory. The caller holds
    /// `HIERARCHY_TOPOLOGY_GATE`.
    fn validate_children_unlocked(&self, children: &[Self]) -> VmxResult<()> {
        let self_root = self.root_unlocked();
        let mut seen = HashSet::new();
        for child in children {
            if !seen.insert(child.id()) {
                return Err(VmxError::InvalidArgument(
                    "children factory returned duplicate child identity".to_string(),
                ));
            }
            let parented = child.parent_unlocked().is_some();
            // A parentless child is this node or an ancestor only when it is
            // this node's tree root, so the check is O(1) (ADR-0247 D2). The
            // ancestor walk runs only for a parented child, to choose between
            // the two error messages.
            let self_or_ancestor = if parented {
                self.is_self_or_ancestor_unlocked(child)
            } else {
                child.id() == self.id() || child.id() == self_root.id()
            };
            if self_or_ancestor {
                return Err(VmxError::InvalidArgument(
                    "children factory returned this node or one of its ancestors".to_string(),
                ));
            }
            if parented {
                return Err(VmxError::InvalidArgument(
                    "children factory returned an already-parented child".to_string(),
                ));
            }
            if crate::VmNode::parent_handle(child).is_some() {
                return Err(VmxError::InvalidArgument(
                    "children factory returned a child that a container holds".to_string(),
                ));
            }
            // R11.3: a hierarchy adopts no view-model that has an owner.
            let child_id = child.id();
            if crate::tree::has_member_owner(child_id) {
                return Err(crate::tree::owned_child_refusal(child_id));
            }
        }
        Ok(())
    }

    /// The children as a development check reads them (R19.1): the cache, or
    /// else children that the factory makes for the check alone. The check may
    /// run beside the threads that use the tree, so it changes none of it:
    /// the probe keeps the children, and their parent links, until it ends.
    fn probe_children(&self) -> VmxResult<Vec<Self>> {
        let topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        let cached = lock(&self.inner.children).clone();
        drop(topology);
        if let Some(children) = cached {
            return Ok(children);
        }
        if let Some(ProbedChildren::<Self>(_, children)) = probed(self.probe_key()) {
            return Ok(children);
        }
        let building = || probed(self.probe_key()).unwrap_or(Building::No);
        let reentered = || {
            Err(VmxError::InvalidArgument(
                "children factory re-entered structural materialization".to_string(),
            ))
        };
        if building() != Building::No {
            keep_probed(self.probe_key(), Building::Reentered);
            return reentered();
        }
        keep_probed(self.probe_key(), Building::Running);
        let generated = catch_unwind(AssertUnwindSafe(|| (self.inner.children_factory)(self)));
        let ended = building();
        keep_probed(self.probe_key(), Building::No);
        if ended == Building::Reentered {
            return reentered();
        }
        let children = generated.unwrap_or_else(|payload| resume_unwind(payload));
        {
            let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
            self.validate_children_unlocked(&children)?;
        }
        for child in &children {
            keep_probed(child.probe_key(), ProbedParent(self.clone()));
        }
        let kept = ProbedChildren(self.clone(), children.clone());
        keep_probed(self.probe_key(), kept);
        Ok(children)
    }

    /// The key of this node in a development check.
    fn probe_key(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    fn tree_root(&self) -> Self {
        let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        self.root_unlocked()
    }

    /// Returns this node and its materialized descendants in pre-order: a node,
    /// then each child's subtree in child order (spec 18 §4.1).
    ///
    /// Each call returns a new list. Reading it calls no children factory,
    /// constructs no node and publishes no message, and a disposed descendant
    /// stays in the list.
    pub fn materialized_subtree(&self) -> Vec<Self> {
        let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        let mut result = Vec::new();
        let mut stack = vec![self.clone()];
        while let Some(current) = stack.pop() {
            result.push(current.clone());
            if let Some(children) = lock(&current.inner.children).clone() {
                stack.extend(children.into_iter().rev());
            }
        }
        result
    }

    fn batch_parent_chain_cycles<K: Clone + Eq + Hash>(
        candidate: &BatchAttachCandidate<Self, K>,
        unresolved: &HashMap<K, Option<K>>,
    ) -> bool {
        let mut seen = HashSet::new();
        let mut current_key = candidate.key.clone();
        loop {
            if !seen.insert(current_key.clone()) {
                return true;
            }
            match unresolved.get(&current_key) {
                Some(Some(parent_key)) => current_key = parent_key.clone(),
                Some(None) | None => return false,
            }
        }
    }

    /// Detaches `child` when a failed attach left it under `parent`. A child
    /// that the attach refused keeps its links.
    fn rollback_batch_attach(parent: &Self, child: &Self) {
        let _topology = lock(&HIERARCHY_TOPOLOGY_GATE);
        if child.parent_unlocked().as_ref() != Some(parent) {
            return;
        }
        if let Some(children) = lock(&parent.inner.children).as_mut() {
            children.retain(|item| item.id() != child.id());
        }
        child.set_parent_state(None);
    }

    fn set_parent_state(&self, parent: Option<Self>) {
        // The subtree joins the parent's tree, or becomes a tree of its own
        // with this node as its root (ADR-0247 D1).
        let root = match &parent {
            Some(parent) => Arc::downgrade(&parent.root_unlocked().inner),
            None => Arc::downgrade(&self.inner),
        };
        *lock(&self.inner.parent) = parent.as_ref().map(|parent| Arc::downgrade(&parent.inner));
        self.restamp_subtree_unlocked(&root);
        self.inner
            .component
            .core
            .set_parent_id(parent.as_ref().map(|parent| parent.id()));
    }

    fn publish_parent_changed(&self) {
        self.send_message(Message::PropertyChanged(PropertyChangedMessage {
            sender_id: self.id(),
            sender_name: self.name().into(),
            property_name: "parent".into(),
        }));
    }

    /// Sends `message`, a publication of this node, after its queued
    /// announcements (R9.8, R15.2).
    fn send_message(&self, message: Message) {
        if !crate::reactive::native_tracking_enabled() {
            return self.inner.hub.send(message);
        }
        let (core, hub) = (self.node_core().clone(), self.inner.hub.clone());
        crate::reactive::send_in_order(self.node_core(), move || {
            crate::reactive::publication(&core, &[], || hub.send(message));
        });
    }

    /// Sends this node's `TreeStructureChanged` ([`Self::send_message`]).
    fn send_structure(&self, change: TreeStructureChange, affected_id: usize, index: isize) {
        self.send_message(Message::TreeStructureChanged(TreeStructureChangedMessage {
            sender_id: self.id(),
            sender_name: self.name().into(),
            change,
            affected_id,
            index,
        }));
    }

    /// Reports whether `candidate` is this node or one of its ancestors. It walks
    /// the parent links, so it costs O(depth). The caller holds
    /// `HIERARCHY_TOPOLOGY_GATE`.
    fn is_self_or_ancestor_unlocked(&self, candidate: &Self) -> bool {
        let mut current = Some(Self {
            inner: Arc::clone(&self.inner),
            materialization_context: None,
        });
        while let Some(node) = current {
            if node.id() == candidate.id() {
                return true;
            }
            current = node.parent_unlocked();
        }
        false
    }

    fn ensure_not_reparenting_cycle_unlocked(&self, child: &Self) -> VmxResult<()> {
        let cycle = || VmxError::InvalidArgument("cannot reparent self or ancestor".to_string());
        if child.id() == self.id() {
            return Err(cycle());
        }
        let self_root = self.root_unlocked();
        if child.parent_unlocked().is_none() {
            // A parentless child is an ancestor of this node only as its tree
            // root, so the check is O(1) while the stored roots are live
            // (ADR-0247 D2, ADR-0248 §2.2 (c), ADR-0249 §2.5).
            return if child.id() == self_root.id() {
                Err(cycle())
            } else {
                Ok(())
            };
        }
        // A parented child in another tree is no ancestor of this node, so only
        // a child of this tree is walked (ADR-0247 D2).
        let same_tree = child.root_unlocked().id() == self_root.id();
        if same_tree && self.is_self_or_ancestor_unlocked(child) {
            return Err(cycle());
        }
        Ok(())
    }

    /// The children materialization, as one wait-for graph resource of this
    /// node (spec/03 §4.1).
    fn materialization_resource(&self) -> Resource {
        Resource::ChildrenMaterialization(Arc::as_ptr(&self.inner.materializing_children) as usize)
    }

    /// Removes the edges of the threads that wait for the materialization that
    /// `state` ends. The owner calls it before it wakes them (spec/03 §4.1
    /// rule 4).
    fn release_materialization_waiters(&self, state: &ChildrenMaterializationState) {
        if state.waiters > 0 {
            waits().release_waiters(self.materialization_resource(), &[]);
        }
    }

    fn finish_children_materialization(&self, epoch: u64) {
        let (state, ready) = &*self.inner.materializing_children;
        let mut state = lock(state);
        if state.epoch == epoch {
            state.owner = None;
            self.release_materialization_waiters(&state);
        }
        drop(state);
        ready.notify_all();
    }

    /// Refuses a structural call on a disposed node (spec/18 §7.1).
    fn reject_if_disposed(&self) -> VmxResult<()> {
        if self.status() == ConstructionStatus::Disposed {
            return Err(VmxError::Disposed);
        }
        Ok(())
    }

    fn reject_structural_reentry(&self) -> VmxResult<()> {
        let current = thread::current().id();
        let mut state = lock(&self.inner.materializing_children.0);
        if let Some(owner) = state.owner {
            if owner == current || self.materialization_context == Some(state.epoch) {
                state.reentered_epoch = state.epoch;
                return Err(VmxError::InvalidArgument(
                    "children factory re-entered a structural operation on its receiver"
                        .to_string(),
                ));
            }
            return Err(VmxError::InvalidArgument(
                MATERIALIZATION_OVERLAP.to_string(),
            ));
        }
        Ok(())
    }
}

/// The state of one `attach_many` call. Its four phases run in order on this
/// state, and `into_result` turns it into the batch outcome.
struct BatchAttach<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static, K> {
    root: HierarchicalVm<M, N>,
    on_missing_parent: MissingParentPolicy,
    /// The parked items, until `classify` takes them.
    parked: Vec<HierarchicalVm<M, N>>,
    /// The incoming items, until `classify` takes them.
    items: Vec<HierarchicalVm<M, N>>,
    added: Vec<HierarchicalVm<M, N>>,
    duplicates: Vec<HierarchicalVm<M, N>>,
    orphans: Vec<HierarchicalVm<M, N>>,
    rejections: Vec<BatchAttachRejection<HierarchicalVm<M, N>>>,
    /// The keys of the existing tree, and of each attached candidate and its subtree.
    existing: HashMap<K, HierarchicalVm<M, N>>,
    /// The candidates that wait for a parent, set by `classify` and drained by `resolve_parents`.
    unresolved: Vec<BatchAttachCandidate<HierarchicalVm<M, N>, K>>,
}

impl<
        M: Clone + PartialEq + Send + Sync + 'static,
        N: Send + Sync + 'static,
        K: Clone + Eq + Hash,
    > BatchAttach<M, N, K>
{
    /// Takes the parked items from the root and starts an empty batch.
    fn new(
        root: HierarchicalVm<M, N>,
        items: Vec<HierarchicalVm<M, N>>,
        on_missing_parent: MissingParentPolicy,
    ) -> Self {
        let parked = std::mem::take(&mut *lock(&root.inner.parked_attach_items));
        Self {
            root,
            on_missing_parent,
            parked,
            items,
            added: Vec::new(),
            duplicates: Vec::new(),
            orphans: Vec::new(),
            rejections: Vec::new(),
            existing: HashMap::new(),
            unresolved: Vec::new(),
        }
    }

    /// Phase 1: indexes the keys of the existing tree. When a key selector fails,
    /// it rejects every parked and incoming item and returns false.
    fn index_existing<FKey>(&mut self, key_of: &FKey) -> bool
    where
        FKey: Fn(&HierarchicalVm<M, N>) -> VmxResult<K>,
    {
        for materialized in self.root.materialized_subtree() {
            let key = match key_of(&materialized) {
                Ok(key) => key,
                Err(error) => {
                    let parked = std::mem::take(&mut self.parked);
                    // A parked instance and a repeated incoming instance are
                    // each rejected once (HIER-029, ADR-0281 rule 2).
                    let mut seen: HashSet<usize> = parked.iter().map(HierarchicalVm::id).collect();
                    for item in parked {
                        self.rejections.push(HierarchicalVm::selector_rejection(
                            &self.root,
                            item,
                            true,
                            Some(error.to_string()),
                        ));
                    }
                    let items = std::mem::take(&mut self.items);
                    self.rejections.extend(
                        items
                            .into_iter()
                            .filter(|item| seen.insert(item.id()))
                            .map(|item| BatchAttachRejection {
                                item,
                                reason: BatchAttachRejectionReason::SelectorFailed,
                                detail: Some(error.to_string()),
                            }),
                    );
                    return false;
                }
            };
            self.existing.entry(key).or_insert(materialized);
        }
        true
    }

    /// Phase 2: classifies each parked and incoming candidate, and claims the keys
    /// of its materialized subtree.
    fn classify<FKey, FParent>(&mut self, key_of: &FKey, parent_key_of: &FParent)
    where
        FKey: Fn(&HierarchicalVm<M, N>) -> VmxResult<K>,
        FParent: Fn(&HierarchicalVm<M, N>) -> VmxResult<Option<K>>,
    {
        let parked = std::mem::take(&mut self.parked);
        let items = std::mem::take(&mut self.items);
        let mut candidates = Vec::<BatchAttachCandidate<HierarchicalVm<M, N>, K>>::new();
        let mut candidate_keys = HashSet::<K>::new();
        // Each accepted candidate's own key, by key (HIER-048). The subtree claims
        // stay in candidate_keys only.
        let mut candidate_own_keys = HashMap::<K, HierarchicalVm<M, N>>::new();
        // The descendant claims of accepted candidates, by key (ADR-0212).
        let mut descendant_claims = HashMap::<K, HierarchicalVm<M, N>>::new();
        let active = parked
            .into_iter()
            .map(|item| (item, true))
            .chain(items.into_iter().map(|item| (item, false)));
        let mut seen = HashSet::<usize>::new();
        for (item, was_parked) in active {
            // A later copy of an instance this batch already classified gets no
            // report; the first copy keeps its outcome (HIER-029, ADR-0281).
            if !seen.insert(item.id()) {
                continue;
            }
            let key = match key_of(&item) {
                Ok(key) => key,
                Err(error) => {
                    self.rejections.push(HierarchicalVm::selector_rejection(
                        &self.root,
                        item,
                        was_parked,
                        Some(error.to_string()),
                    ));
                    continue;
                }
            };
            let parent_key = match parent_key_of(&item) {
                Ok(parent_key) => parent_key,
                Err(error) => {
                    self.rejections.push(HierarchicalVm::selector_rejection(
                        &self.root,
                        item,
                        was_parked,
                        Some(error.to_string()),
                    ));
                    continue;
                }
            };

            if self.existing.contains_key(&key) {
                self.duplicates.push(item.clone());
                self.rejections.push(BatchAttachRejection {
                    item,
                    reason: BatchAttachRejectionReason::DuplicateExistingKey,
                    detail: None,
                });
                continue;
            }
            if descendant_claims.get(&key) == Some(&item) {
                // The item is a descendant of an earlier candidate, so it is
                // attached outside the indexed tree (spec/18 §6, ADR-0212).
                self.rejections.push(BatchAttachRejection {
                    item,
                    reason: BatchAttachRejectionReason::AlreadyAttached,
                    detail: None,
                });
                continue;
            }
            if candidate_own_keys
                .get(&key)
                .is_some_and(|holder| holder.id() == item.id())
            {
                // HIER-048: the same instance as the candidate that holds its key is
                // one entry, so a parked item sent again is neither reported nor attached twice.
                continue;
            }
            if candidate_keys.contains(&key) {
                self.duplicates.push(item.clone());
                self.rejections.push(BatchAttachRejection {
                    item,
                    reason: BatchAttachRejectionReason::DuplicateBatchKey,
                    detail: None,
                });
                continue;
            }
            if item.parent().is_some() {
                self.rejections.push(BatchAttachRejection {
                    item,
                    reason: BatchAttachRejectionReason::AlreadyAttached,
                    detail: None,
                });
                continue;
            }
            // The candidate also claims every key of its materialized subtree
            // (spec/18 §6, ADR-0212); the first claim of a key stays
            // authoritative.
            let mut subtree = Vec::new();
            let mut claimed = HashSet::from([key.clone()]);
            let mut subtree_rejection = None;
            for descendant in item.materialized_subtree().into_iter().skip(1) {
                let descendant_key = match key_of(&descendant) {
                    Ok(descendant_key) => descendant_key,
                    Err(error) => {
                        subtree_rejection = Some((
                            BatchAttachRejectionReason::SelectorFailed,
                            Some(error.to_string()),
                        ));
                        break;
                    }
                };
                if self.existing.contains_key(&descendant_key) {
                    subtree_rejection =
                        Some((BatchAttachRejectionReason::DuplicateExistingKey, None));
                    break;
                }
                if candidate_keys.contains(&descendant_key)
                    || !claimed.insert(descendant_key.clone())
                {
                    subtree_rejection = Some((BatchAttachRejectionReason::DuplicateBatchKey, None));
                    break;
                }
                subtree.push((descendant_key, descendant));
            }
            match subtree_rejection {
                Some((BatchAttachRejectionReason::SelectorFailed, detail)) => {
                    self.rejections.push(HierarchicalVm::selector_rejection(
                        &self.root, item, was_parked, detail,
                    ));
                    continue;
                }
                Some((reason, detail)) => {
                    self.duplicates.push(item.clone());
                    self.rejections.push(BatchAttachRejection {
                        item,
                        reason,
                        detail,
                    });
                    continue;
                }
                None => {}
            }

            candidate_keys.extend(claimed);
            candidate_own_keys.insert(key.clone(), item.clone());
            descendant_claims.extend(subtree.iter().cloned());
            candidates.push(BatchAttachCandidate {
                item,
                key,
                parent_key,
                retain_if_missing: was_parked
                    || self.on_missing_parent == MissingParentPolicy::Park,
                subtree,
            });
        }
        self.unresolved = candidates;
    }

    /// Phase 3: attaches the candidates in rounds, each under its parent, until a
    /// round makes no progress. Then drops the parked copies of the items it attached.
    fn resolve_parents(&mut self) {
        let mut unresolved = std::mem::take(&mut self.unresolved);
        loop {
            if unresolved.is_empty() {
                break;
            }
            let mut next = Vec::new();
            let mut progressed = false;
            for candidate in unresolved {
                let parent = candidate
                    .parent_key
                    .as_ref()
                    .and_then(|key| self.existing.get(key).cloned())
                    .or_else(|| candidate.parent_key.is_none().then(|| self.root.clone()));
                let Some(parent) = parent else {
                    next.push(candidate);
                    continue;
                };
                // HIER-047: the candidate's parked items, read before its attach.
                let carried = lock(&candidate.item.inner.parked_attach_items).clone();
                if let Err(error) = parent.add_child(candidate.item.clone()) {
                    HierarchicalVm::rollback_batch_attach(&parent, &candidate.item);
                    if !carried.is_empty() {
                        // A rolled-back attach returns the moved items to the candidate.
                        lock(&self.root.inner.parked_attach_items).retain(|pending| {
                            !carried.iter().any(|item| item.id() == pending.id())
                        });
                        *lock(&candidate.item.inner.parked_attach_items) = carried;
                    }
                    self.rejections.push(BatchAttachRejection {
                        item: candidate.item,
                        reason: BatchAttachRejectionReason::AttachmentFailed,
                        detail: Some(error.to_string()),
                    });
                    continue;
                }
                self.existing.insert(candidate.key, candidate.item.clone());
                self.existing.extend(candidate.subtree);
                self.added.push(candidate.item);
                progressed = true;
            }
            unresolved = next;
            if !progressed {
                break;
            }
        }

        // An item this batch attached is in the tree now, so an earlier move of its parked
        // copy onto the root's list is stale and is dropped (ADR-0281).
        lock(&self.root.inner.parked_attach_items).retain(|pending| {
            !self
                .added
                .iter()
                .any(|attached| attached.id() == pending.id())
        });
        self.unresolved = unresolved;
    }

    /// Phase 4: classifies each candidate that found no parent as a cycle, an
    /// orphan, or a parked item.
    fn classify_unresolved(&mut self) {
        let unresolved = std::mem::take(&mut self.unresolved);
        // A subtree key leads to the candidate that claims it, so a parent key
        // that names the candidate's own descendant is a cycle (ADR-0212).
        let mut unresolved_by_key = HashMap::new();
        for candidate in &unresolved {
            unresolved_by_key.insert(candidate.key.clone(), candidate.parent_key.clone());
            for (subtree_key, _) in &candidate.subtree {
                unresolved_by_key.insert(subtree_key.clone(), Some(candidate.key.clone()));
            }
        }
        for candidate in unresolved {
            let is_cycle =
                HierarchicalVm::batch_parent_chain_cycles(&candidate, &unresolved_by_key);
            if is_cycle {
                self.rejections.push(BatchAttachRejection {
                    item: candidate.item,
                    reason: BatchAttachRejectionReason::Cycle,
                    detail: None,
                });
                continue;
            }
            if candidate.retain_if_missing
                && !HierarchicalVm::keep_pending(&self.root, &candidate.item)
            {
                self.rejections.push(BatchAttachRejection {
                    item: candidate.item,
                    reason: BatchAttachRejectionReason::AttachmentFailed,
                    detail: Some(VmxError::Disposed.to_string()),
                });
                continue;
            }
            self.orphans.push(candidate.item.clone());
            self.rejections.push(BatchAttachRejection {
                item: candidate.item,
                reason: BatchAttachRejectionReason::MissingParent,
                detail: None,
            });
        }
    }

    fn into_result(self) -> BatchAttachResult<HierarchicalVm<M, N>> {
        BatchAttachResult {
            added: self.added,
            duplicates: self.duplicates,
            orphans: self.orphans,
            rejections: self.rejections,
        }
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> Clone
    for HierarchicalVm<M, N>
{
    fn clone(&self) -> Self {
        let current = thread::current().id();
        let state = lock(&self.inner.materializing_children.0);
        let materialization_context = match state.owner {
            Some(owner) if owner == current => Some(state.epoch),
            _ => self.materialization_context,
        };
        drop(state);
        Self {
            inner: Arc::clone(&self.inner),
            materialization_context,
        }
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> PartialEq
    for HierarchicalVm<M, N>
{
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> Eq
    for HierarchicalVm<M, N>
{
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> HierarchicalVm<M, N> {
    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore {
        self.inner.component.node_core()
    }
}

impl_component_family!({ M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static } HierarchicalVm<M, N>);

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static> TreeNode
    for HierarchicalVm<M, N>
{
    /// Returns [`HierarchicalVm::try_children`], which [`walk`],
    /// [`walk_expanded`] and [`find`] use. Invalid factory output returns the
    /// error and leaves this node unmaterialized and retryable (ADR-0170).
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(self
            .try_children()?
            .into_iter()
            .map(TreeNodeRef::new)
            .collect())
    }

    /// Returns the composed [`ExpandableState`], when present, so
    /// [`walk_expanded`] stops at a collapsed node.
    fn expandable(&self) -> Option<&dyn Expandable> {
        self.inner
            .expansion
            .get()
            .map(|expansion| expansion as &dyn Expandable)
    }
}

#[derive(Clone)]
/// Immutable builder for [`HierarchicalVm`].
///
/// [`new`](Self::new) builds a node without data (`N = ()`), and
/// [`with_node_data`](Self::with_node_data) builds a root that carries
/// consumer node data (ADR-0202).
pub struct HierarchicalVmBuilder<
    M: Clone + PartialEq + Send + Sync + 'static,
    N: Send + Sync + 'static = (),
> {
    model: Option<M>,
    node_data: N,
    children_factory: Option<HierChildrenFactory<M, N>>,
    hub: Option<MessageHub>,
    hint: Option<String>,
    name: Option<String>,
    eager_children: bool,
}

impl<M: Clone + PartialEq + Send + Sync + 'static> Default for HierarchicalVmBuilder<M> {
    fn default() -> Self {
        Self::with_node_data(())
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static> HierarchicalVmBuilder<M> {
    /// Creates an empty builder with lazy children.
    pub fn new() -> Self {
        Self::default()
    }
}

impl<M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static>
    HierarchicalVmBuilder<M, N>
{
    /// Creates an empty builder with lazy children for a root that carries
    /// `node_data`.
    pub fn with_node_data(node_data: N) -> Self {
        Self {
            model: None,
            node_data,
            children_factory: None,
            hub: None,
            hint: Some(String::new()),
            name: None,
            eager_children: false,
        }
    }

    /// Sets the required root model.
    pub fn model(mut self, model: M) -> Self {
        self.model = Some(model);
        self
    }

    /// Sets the recursive children factory.
    pub fn children_factory<F>(mut self, factory: F) -> Self
    where
        F: Fn(&HierarchicalVm<M, N>) -> Vec<HierarchicalVm<M, N>> + Send + Sync + 'static,
    {
        self.children_factory = Some(Arc::new(factory));
        self
    }

    /// Sets the required hub and dispatcher services.
    ///
    /// It accepts any [`Dispatcher`], as the other builders do. The built
    /// hierarchy keeps only the hub: it runs no dispatched work and has no
    /// background option, so this method drops `dispatcher`, and every node
    /// uses a [`NullDispatcher`] (ADR-0009, ADR-0206).
    pub fn services<D: Dispatcher>(mut self, hub: MessageHub, dispatcher: D) -> Self {
        drop(dispatcher);
        self.hub = Some(hub);
        self
    }

    /// Sets the optional hierarchy hint.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Sets the optional name of the root node. The default is `"HierarchicalVm"`.
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Controls whether construction eagerly materializes and constructs this
    /// node's children.
    ///
    /// The option applies to this node's children only. It continues deeper
    /// only through children that are eager themselves.
    pub fn eager_children(mut self, eager: bool) -> Self {
        self.eager_children = eager;
        self
    }

    /// Validates required fields and builds a hierarchy root.
    pub fn build(self) -> VmxResult<HierarchicalVm<M, N>> {
        let model = self
            .model
            .ok_or_else(|| VmxError::BuilderValidation("model is required".to_string()))?;
        let factory = self.children_factory.ok_or_else(|| {
            VmxError::BuilderValidation("children_factory is required".to_string())
        })?;
        let hub = self
            .hub
            .ok_or_else(|| VmxError::BuilderValidation("services are required".to_string()))?;
        let node_data = self.node_data;
        let node = HierarchicalVm::with_node_data(
            self.name.unwrap_or_else(|| "HierarchicalVm".to_string()),
            model,
            node_data,
            move |parent| factory(parent),
            self.eager_children,
            hub,
        );
        if let Some(hint) = self.hint {
            node.inner.component.core.set_hint(hint);
        }
        Ok(node)
    }
}

/// Returns a depth-first pre-order snapshot rooted at `root`.
///
/// The walk yields `root`, then descends through each node's
/// [`TreeNode::try_children_nodes`]: the children of a `CompositeVm` or
/// `GroupVm`, the present components of an aggregate in `component_1`,
/// `component_2`, … order, and the children of a `HierarchicalVm` (spec/13
/// §2, ADR-0207). A leaf yields only itself.
///
/// ```
/// use vmx::{walk, ComponentVm, CompositeVm};
///
/// let root = CompositeVm::new("root");
/// root.add(ComponentVm::<()>::new("a")).unwrap();
/// root.add(ComponentVm::<()>::new("b")).unwrap();
/// assert_eq!(walk(&root).unwrap().len(), 3);
/// ```
///
/// # Errors
///
/// Returns the error of [`TreeNode::try_children_nodes`], such as
/// [`VmxError::InvalidArgument`] for a [`HierarchicalVm`] whose lazy children
/// factory returns structurally invalid output (spec/13 §6.1, ADR-0170). That
/// node stays unmaterialized, and a later walk retries the factory.
pub fn walk<T: TreeNode>(root: &T) -> VmxResult<Vec<TreeNodeRef>> {
    let mut nodes = Vec::new();
    walk_into(TreeNodeRef::new(root.clone()), false, &mut nodes)?;
    Ok(nodes)
}

/// Returns the first depth-first node matching `predicate`.
///
/// The search visits nodes in [`walk`] order, calls `predicate` at most once
/// per visited node, and stops at the first match.
///
/// # Errors
///
/// Returns the error of [`TreeNode::try_children_nodes`], as [`walk`] does,
/// when the search reaches a node whose children fail to load before it finds
/// a match.
pub fn find<T: TreeNode, F>(root: &T, predicate: F) -> VmxResult<Option<TreeNodeRef>>
where
    F: Fn(&TreeNodeRef) -> bool,
{
    find_inner(TreeNodeRef::new(root.clone()), &predicate)
}

fn find_inner<F>(root: TreeNodeRef, predicate: &F) -> VmxResult<Option<TreeNodeRef>>
where
    F: Fn(&TreeNodeRef) -> bool,
{
    // Each frame holds the children of one open node and the next child to visit.
    let mut frames: Vec<(Vec<TreeNodeRef>, usize)> = vec![(vec![root], 0)];
    while let Some(top) = frames.last_mut() {
        if top.1 == top.0.len() {
            frames.pop();
            continue;
        }
        let node = top.0[top.1].clone();
        top.1 += 1;
        if predicate(&node) {
            return Ok(Some(node));
        }
        let children = node.try_children_nodes()?;
        if !children.is_empty() {
            frames.push((children, 0));
        }
    }
    Ok(None)
}

/// Returns a depth-first snapshot while skipping collapsed descendants.
///
/// It descends as [`walk`] does, but a node whose
/// [`TreeNode::expandable`] capability reports collapsed contributes only
/// itself (spec/13 §5). A node without the capability counts as expanded.
///
/// # Errors
///
/// Returns the error of [`TreeNode::try_children_nodes`], as [`walk`] does,
/// for a descended node whose children fail to load. A collapsed node's
/// children are not read.
pub fn walk_expanded<T: TreeNode>(root: &T) -> VmxResult<Vec<TreeNodeRef>> {
    let mut nodes = Vec::new();
    walk_into(TreeNodeRef::new(root.clone()), true, &mut nodes)?;
    Ok(nodes)
}

fn walk_into(
    root: TreeNodeRef,
    expanded_only: bool,
    nodes: &mut Vec<TreeNodeRef>,
) -> VmxResult<()> {
    // Each frame holds the children of one open node and the next child to visit.
    let mut frames: Vec<(Vec<TreeNodeRef>, usize)> = vec![(vec![root], 0)];
    while let Some(top) = frames.last_mut() {
        if top.1 == top.0.len() {
            frames.pop();
            continue;
        }
        let node = top.0[top.1].clone();
        top.1 += 1;
        let descend = !expanded_only || node.expandable().is_none_or(Expandable::is_expanded);
        if descend {
            let children = node.try_children_nodes()?;
            if !children.is_empty() {
                frames.push((children, 0));
            }
        }
        nodes.push(node);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    /// RS-10 (#2328): a node builds one command set. Its inner component's
    /// commands are unreachable, so they add no hub subscriber. The node's own
    /// commands refresh from the component's status trigger, not the hub
    /// (#1608), so the node adds no hub subscriber either.
    #[test]
    fn a_node_adds_no_hub_subscriber_for_its_commands() {
        let hub = MessageHub::new();
        let before = hub.subscriber_count();
        let node = HierarchicalVm::with_node_data(
            "node",
            (),
            (),
            |_: &HierarchicalVm<()>| Vec::new(),
            false,
            hub.clone(),
        );
        let _ = node.select_command();
        assert_eq!(hub.subscriber_count() - before, 0);
    }

    #[test]
    fn late_contextual_reentry_is_rejected_at_the_commit_boundary() {
        let hub = MessageHub::new();
        let messages = Arc::new(Mutex::new(Vec::<Message>::new()));
        let captured_messages = Arc::clone(&messages);
        let _subscription = hub.subscribe(move |message| {
            captured_messages.lock().unwrap().push(message.clone());
        });
        let retry_child = HierarchicalVm::new("retry-child", "retry-child".to_string());
        let captured_retry_child = retry_child.clone();
        let late_child = HierarchicalVm::new("late-child", "late-child".to_string());
        let captured_late_child = late_child.clone();
        let attempts = Arc::new(AtomicUsize::new(0));
        let captured_attempts = Arc::clone(&attempts);
        let (release_worker_tx, release_worker_rx) = mpsc::channel();
        let release_worker_rx = Arc::new(Mutex::new(release_worker_rx));
        let captured_release_worker = Arc::clone(&release_worker_rx);
        let (worker_result_tx, worker_result_rx) = mpsc::channel();
        let root = HierarchicalVm::with_children_factory(
            "root",
            "root".to_string(),
            move |parent| {
                if captured_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    let delegated_parent: HierarchicalVm<String> = (*parent).clone();
                    let delegated_child = captured_late_child.clone();
                    let worker_release = Arc::clone(&captured_release_worker);
                    let result_tx = worker_result_tx.clone();
                    std::thread::spawn(move || {
                        worker_release.lock().unwrap().recv().unwrap();
                        result_tx
                            .send(delegated_parent.add_child(delegated_child))
                            .unwrap();
                    });
                    vec![HierarchicalVm::new(
                        "first-attempt",
                        "first-attempt".to_string(),
                    )]
                } else {
                    vec![captured_retry_child.clone()]
                }
            },
            false,
            hub,
        );

        let (at_boundary_tx, at_boundary_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let resume_rx = Arc::new(Mutex::new(resume_rx));
        let captured_resume = Arc::clone(&resume_rx);
        *lock(&MATERIALIZATION_VALIDATION_HOOK) = Some((
            root.id(),
            Box::new(move || {
                at_boundary_tx.send(()).unwrap();
                captured_resume.lock().unwrap().recv().unwrap();
            }),
        ));

        let (hydration_tx, hydration_rx) = mpsc::channel();
        let first_root = root.clone();
        std::thread::spawn(move || {
            hydration_tx.send(first_root.try_children()).unwrap();
        });
        at_boundary_rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap();
        release_worker_tx.send(()).unwrap();
        assert!(matches!(
            worker_result_rx
                .recv_timeout(Duration::from_millis(500))
                .unwrap(),
            Err(VmxError::InvalidArgument(message)) if message.contains("factory re-entered")
        ));
        resume_tx.send(()).unwrap();
        assert!(hydration_rx
            .recv_timeout(Duration::from_millis(500))
            .unwrap()
            .is_err());
        *lock(&MATERIALIZATION_VALIDATION_HOOK) = None;

        assert!(late_child.parent().is_none());
        assert!(messages.lock().unwrap().is_empty());
        assert!(root.try_children().unwrap() == vec![retry_child.clone()]);
        assert!(retry_child.parent().as_ref() == Some(&root));
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(messages.lock().unwrap().is_empty());
    }

    #[test]
    fn a_detached_subtree_takes_its_own_root_for_the_cycle_check() {
        // After the detach, `root` is a tree of its own. The stamp on `leaf` must
        // not still name `root` as its root, or `root` would look like an ancestor.
        let root = HierarchicalVm::new("root", "root".to_string());
        let middle = HierarchicalVm::new("middle", "middle".to_string());
        let leaf = HierarchicalVm::new("leaf", "leaf".to_string());
        root.add_child(middle.clone()).unwrap();
        middle.add_child(leaf.clone()).unwrap();

        root.remove_child(&middle).unwrap();

        assert!(middle.parent().is_none());
        assert!(leaf.add_child(root.clone()).is_ok());
        assert!(leaf.add_child(middle.clone()).is_err());
    }

    #[test]
    fn a_node_whose_root_was_dropped_finds_the_top_through_its_parents() {
        // The root is dropped while its middle and leaf survive. The middle node
        // is then the top of its tree, and the stamp on `leaf` no longer upgrades,
        // so the top is found through the parent links (ADR-0249 §2.1).
        let root = HierarchicalVm::new("root", "root".to_string());
        let middle = HierarchicalVm::new("middle", "middle".to_string());
        let leaf = HierarchicalVm::new("leaf", "leaf".to_string());
        root.add_child(middle.clone()).unwrap();
        middle.add_child(leaf.clone()).unwrap();
        drop(root);

        assert!(leaf.parent().is_some_and(|parent| parent == middle));
        // The batch attach indexes the tree of `leaf`, whose top is `middle`, so
        // an item keyed by `middle` is a duplicate. This check fails without a
        // cycle, so it cannot hang when the top is missed.
        let result = leaf.attach_many(
            vec![HierarchicalVm::new("duplicate", "middle".to_string())],
            |node| Ok(node.model()),
            |_| Ok(None),
            MissingParentPolicy::Reject,
        );
        assert!(result.added.is_empty());
        assert!(result.rejections.iter().any(|rejection| {
            rejection.reason == BatchAttachRejectionReason::DuplicateExistingKey
        }));
        // The cycle check finds the same top: `middle` is an ancestor of `leaf`.
        assert!(leaf.add_child(middle.clone()).is_err());
    }

    #[test]
    fn a_released_stored_root_is_found_through_the_parent_links_without_a_restamp() {
        // ADR-0249 §2.1: once the stored root is released, a lookup walks the
        // parent links to the top of the surviving chain, and it restamps no
        // node. The chain has four levels, so a walk that stops one hop early
        // returns `middle` where the top is `top`.
        let root = HierarchicalVm::new("root", "root".to_string());
        let top = HierarchicalVm::new("top", "top".to_string());
        let middle = HierarchicalVm::new("middle", "middle".to_string());
        let leaf = HierarchicalVm::new("leaf", "leaf".to_string());
        root.add_child(top.clone()).unwrap();
        top.add_child(middle.clone()).unwrap();
        middle.add_child(leaf.clone()).unwrap();
        drop(root);

        assert!(leaf.tree_root() == top);
        assert!(
            lock(&leaf.inner.root).upgrade().is_none(),
            "the lookup restamps no node, so the stored root stays released"
        );
        assert!(middle.tree_root() == top);
        assert!(top.tree_root() == top);

        // Once the top is released too, `middle` is the top of the surviving chain.
        drop(top);
        assert!(leaf.tree_root() == middle);
        assert!(middle.tree_root() == middle);
    }
}
