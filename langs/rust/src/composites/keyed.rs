//! A composite that opens one child per key.
//!
//! Spec: `spec/06-composite-vm.md` §10 (ADR-0452).

use std::any::Any;
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash};
use std::slice;
use std::thread::{self, ThreadId};

use super::{
    lock, Arc, ChildOrder, CompositeVm, ConstructionStatus, Dispatcher, LeftKey, MemberObserver,
    MessageHub, MessageStream, Mutex, NullDispatcher, RelayCommand, SelectableVmCollection,
    TreeNode, TreeNodeRef, ViewModelType, VmCollection, VmNode, VmxError, VmxResult, MEMBERSHIP,
};
use crate::reactive::{lifecycle, mutation, track_native};
use crate::reconcile::retire;
use crate::{finish_with_first_failure, retain_first_failure, FirstFailure};

/// What [`KeyedCompositeVm::open`] does with the child that was active before
/// it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KeyedRetention {
    /// The previous keyed child leaves: it is removed, destructed when it is
    /// Constructed, and disposed.
    #[default]
    DisposeInactive,
    /// The previous child stays a member and keeps its key.
    RetainAll,
}

/// A composite that opens one child per key: a tab, a mode or a selected kind.
///
/// [`open`](Self::open) selects the child of a key, or creates, adds, constructs
/// and selects a new one. The retention policy says what happens to the child
/// that was active before. The composite always constructs an added child while
/// it is Constructed, and `open` selects synchronously.
///
/// The other operations of a [`CompositeVm`] stay available. A child that they
/// add has no key, and a keyed child that they take out loses its key and is not
/// disposed. [`set_current`](Self::set_current) disposes nothing.
///
/// Clones share the children and the keys. A key must keep a stable equality and
/// hash (spec/06 §10).
///
/// # Examples
///
/// ```
/// use vmx::{ComponentVm, ConstructionStatus, KeyedCompositeVm, KeyedRetention, MessageHub, NullDispatcher};
///
/// # fn main() -> vmx::VmxResult<()> {
/// let inspector = KeyedCompositeVm::new(
///     "inspector",
///     MessageHub::new(),
///     NullDispatcher::new(),
///     KeyedRetention::DisposeInactive,
/// );
/// inspector.construct()?;
/// let show = |kind: &str| inspector.open(kind.to_string(), |kind| Ok(ComponentVm::new(kind.clone())));
///
/// let tank = show("tank")?;
/// assert_eq!(show("tank")?, tank);
/// let harvester = show("harvester")?;
///
/// assert_eq!(inspector.current(), Some(harvester));
/// assert_eq!(inspector.active_key(), Some("harvester".to_string()));
/// assert_eq!(inspector.len(), 1);
/// assert_eq!(tank.status(), ConstructionStatus::Disposed);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct KeyedCompositeVm<
    K: Eq + Hash + Clone + Send + Sync + 'static,
    T: VmNode,
    D: Dispatcher = NullDispatcher,
> {
    inner: CompositeVm<T, D>,
    keys: Arc<Keys<K>>,
    retention: KeyedRetention,
}

/// The keys of the children, by child id. The state is a leaf lock, which the
/// member calls take under the membership gate.
///
/// No code of the key or of a child runs under those locks: the state holds no
/// child, `hash` and `eq` run on shared handles outside, `clone` too, and a key
/// that leaves is handed out and dropped after the gate is released.
struct Keys<K> {
    hasher: RandomState,
    state: Mutex<KeysState<K>>,
}

struct KeysState<K> {
    keys: HashMap<usize, HashedKey<K>>,
    running: Option<Running<K>>,
    /// The keyed child that a reconstruct selects again (rule 8).
    last_active: Option<usize>,
}

/// A key and its hash, so that a lookup compares only the keys with that hash.
struct HashedKey<K> {
    hash: u64,
    key: Arc<K>,
}

/// A running `open` or `close`, and what the member calls told it. They run on
/// the thread that changes the members, which can be another one.
struct Running<K> {
    thread: ThreadId,
    /// The child that was active when the call started.
    previous: Option<usize>,
    /// The child that `open` selects.
    child: Option<usize>,
    /// The key of the new child that `open` adds now, until the add admits it.
    adding: Option<HashedKey<K>>,
    admitted: bool,
    selected: bool,
}

impl<K: Send + Sync + 'static> MemberObserver for Keys<K> {
    fn admitted(&self, id: usize) {
        let mut state = lock(&self.state);
        let Some(running) = state.running.as_mut() else {
            return;
        };
        // Only the add of the running `open` gives a key, and only once (rule 7).
        if running.child != Some(id) || running.thread != thread::current().id() {
            return;
        }
        let Some(key) = running.adding.take() else {
            return;
        };
        running.admitted = true;
        state.keys.insert(id, key);
    }

    fn left(&self, id: usize) -> LeftKey {
        let mut state = lock(&self.state);
        if state.last_active == Some(id) {
            state.last_active = None;
        }
        state
            .keys
            .remove(&id)
            .map(|HashedKey { key, .. }| key as Arc<dyn Any + Send + Sync>)
    }

    fn selected(&self, id: Option<usize>) {
        let mut state = lock(&self.state);
        state.last_active = id.filter(|id| state.keys.contains_key(id));
        if let (Some(id), Some(running)) = (id, state.running.as_mut()) {
            running.selected |= running.child == Some(id);
        }
    }
}

impl<K: Eq + Hash> Keys<K> {
    fn new() -> Self {
        Self {
            hasher: RandomState::new(),
            state: Mutex::new(KeysState {
                keys: HashMap::new(),
                running: None,
                last_active: None,
            }),
        }
    }

    /// Rule 1: one `open` or `close` at a time, on any thread.
    fn begin(&self) -> VmxResult<RunningCall<'_, K>> {
        let mut state = lock(&self.state);
        if state.running.is_some() {
            return Err(VmxError::OwnershipTransactionInProgress);
        }
        state.running = Some(Running {
            thread: thread::current().id(),
            previous: state.last_active,
            child: None,
            adding: None,
            admitted: false,
            selected: false,
        });
        Ok(RunningCall(self))
    }

    fn hash_of(&self, key: &K) -> u64 {
        self.hasher.hash_one(key)
    }

    /// The child of `key`, whose [`Self::hash_of`] is `hash`.
    fn child_of(&self, key: &K, hash: u64) -> Option<usize> {
        let candidates: Vec<(usize, Arc<K>)> = lock(&self.state)
            .keys
            .iter()
            .filter(|(_, candidate)| candidate.hash == hash)
            .map(|(id, candidate)| (*id, Arc::clone(&candidate.key)))
            .collect();
        let found = candidates.iter().find(|(_, candidate)| **candidate == *key);
        found.map(|(id, _)| *id)
    }

    fn key_of(&self, id: usize) -> Option<Arc<K>> {
        let state = lock(&self.state);
        state.keys.get(&id).map(|key| Arc::clone(&key.key))
    }

    fn has_key(&self, id: usize) -> bool {
        lock(&self.state).keys.contains_key(&id)
    }

    fn last_active(&self) -> Option<usize> {
        lock(&self.state).last_active
    }
}

/// The running call. Dropping it, also on a panic, lets the next one start.
struct RunningCall<'a, K>(&'a Keys<K>);

impl<K> RunningCall<'_, K> {
    /// The child that the call selects, and the key that its own add gives to it.
    fn expect(&self, child: usize, adding: Option<HashedKey<K>>) {
        if let Some(running) = &mut lock(&self.0.state).running {
            running.child = Some(child);
            running.adding = adding;
            running.selected = false;
        }
    }

    fn admitted(&self) -> bool {
        matches!(&lock(&self.0.state).running, Some(running) if running.admitted)
    }

    /// The child that leaves once `child` was selected or `refused`, if one does:
    /// the child that was active before a switch (rule 4), or a new child that
    /// the setter refused (rule 3).
    fn leaving(&self, child: usize, refused: bool, retention: KeyedRetention) -> Option<usize> {
        let state = lock(&self.0.state);
        let running = state.running.as_ref()?;
        let leaving = if running.selected || state.last_active == Some(child) {
            // A callback can have made the previous child active again.
            running.previous.filter(|previous| {
                retention == KeyedRetention::DisposeInactive
                    && *previous != child
                    && state.last_active != Some(*previous)
            })
        } else {
            (refused && running.admitted).then_some(child)
        };
        leaving.filter(|id| state.keys.contains_key(id))
    }
}

impl<K> Drop for RunningCall<'_, K> {
    fn drop(&mut self) {
        // The key of a failed add drops after the lock is released.
        let ended = lock(&self.0.state).running.take();
        drop(ended);
    }
}

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    KeyedCompositeVm<K, T, D>
{
    /// Creates an empty keyed composite.
    pub fn new(
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
        retention: KeyedRetention,
    ) -> Self {
        let keys = Arc::new(Keys::new());
        let inner = CompositeVm::with_observer(
            name,
            hub,
            dispatcher,
            ChildOrder::Insertion,
            Some(Arc::clone(&keys) as Arc<dyn MemberObserver>),
        );
        crate::reactive::set_class(&inner.core, "KeyedCompositeVm");
        inner.set_auto_construct_on_add(true);
        let remembered = Arc::clone(&keys);
        inner.set_current_selector(move |children: Vec<T>| {
            let last = remembered.last_active()?;
            children.into_iter().find(|child| child.id() == last)
        });
        Self {
            inner,
            keys,
            retention,
        }
    }

    // The keys change only with the members, and the active key changes only
    // with `current`, so the reads below track those native nodes (R15.1).

    /// Returns the key of [`current`](Self::current), or `None` when nothing or
    /// a child without a key is current.
    pub fn active_key(&self) -> Option<K> {
        let current = self.inner.current()?;
        if self.is_disposed() {
            return None;
        }
        self.keys.key_of(current.id()).map(|key| (*key).clone())
    }

    /// Returns the child of `key`, or `None`.
    ///
    /// [`get`](Self::get) reads by index, as for every container.
    pub fn get_by_key(&self, key: &K) -> Option<T> {
        self.find(key, self.keys.hash_of(key))
    }

    fn find(&self, key: &K, hash: u64) -> Option<T> {
        track_native(&self.inner.core, MEMBERSHIP);
        if self.is_disposed() {
            return None;
        }
        self.child(self.keys.child_of(key, hash)?)
    }

    fn child(&self, id: usize) -> Option<T> {
        self.inner.items.find_where(|child| child.id() == id)
    }

    /// Makes the child of `key` current and returns it.
    ///
    /// A key without a child gets the one that `create` returns: it is added,
    /// constructed while this composite is Constructed, and then selected. With
    /// [`KeyedRetention::DisposeInactive`], the child that was active before then
    /// leaves.
    ///
    /// The new child is constructed before the previous one leaves. When
    /// `create`, the add or the construct fails, the previous child stays
    /// current, a new child that nobody owns is disposed, and the failure is
    /// returned. A failure after the selection, such as a failing destruct of
    /// the previous child, is returned when the switch is complete. A panic
    /// resumes after the same steps.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipTransactionInProgress`] while another `open` or
    /// `close` of this composite runs, and then nothing changes; the error of
    /// `create`, of the add, of the selection or of the leave.
    pub fn open(&self, key: K, create: impl FnOnce(&K) -> VmxResult<T>) -> VmxResult<T> {
        // R5.7: refused inside an evaluation frame, else untracked. Each change
        // inside is a library mutation (R15.2).
        lifecycle("KeyedCompositeVm::open()", || self.open_now(key, create))
    }

    fn open_now(&self, key: K, create: impl FnOnce(&K) -> VmxResult<T>) -> VmxResult<T> {
        let running = self.keys.begin()?;
        let (mut first, mut refused) = (None, None);
        // The key is hashed once, so none of its code can fail after `create`.
        let hash = self.keys.hash_of(&key);
        let existing = self.find(&key, hash).filter(|child| {
            running.expect(child.id(), None);
            let mut kept = true;
            let still = || {
                kept = self.keys.has_key(child.id());
                kept
            };
            retain_first_failure(&mut refused, || self.select_now(child, still));
            // Without its key, it changed nothing, and the key has no child (rule 2).
            kept
        });
        let child = if let Some(child) = existing {
            child
        } else {
            let candidate = create(&key)?;
            let key = Arc::new(key);
            running.expect(candidate.id(), Some(HashedKey { hash, key }));
            retain_first_failure(&mut first, || self.inner.add(candidate.clone()));
            if !running.admitted() {
                self.inner
                    .dispose_refused_candidates(slice::from_ref(&candidate));
                return finish_with_first_failure(first).map(|()| candidate);
            }
            retain_first_failure(&mut refused, || self.select_now(&candidate, || true));
            candidate
        };
        let leaving = running.leaving(child.id(), refused.is_some(), self.retention);
        first = first.or(refused);
        if let Some(leaving) = leaving.and_then(|id| self.child(id)) {
            self.leave(&leaving, &mut first);
        }
        finish_with_first_failure(first).map(|()| child)
    }

    /// Selects `child` synchronously, unless `still` is `false` under the gate.
    fn select_now(&self, child: &T, still: impl FnOnce() -> bool) -> VmxResult<()> {
        mutation("CompositeVm::set_current()", || {
            self.inner.selection.request_now(
                &self.inner.core,
                Some(child.clone()),
                false,
                None,
                still,
            )
        })
    }

    /// Ends the child of `key`, under either retention policy: it leaves this
    /// composite, is destructed when it is Constructed, and is disposed. Returns
    /// `false` when the key has no child.
    ///
    /// # Errors
    ///
    /// [`VmxError::OwnershipTransactionInProgress`] while another `open` or
    /// `close` of this composite runs, and then nothing changes; the error of
    /// the removal, of the destruct or of the dispose.
    pub fn close(&self, key: &K) -> VmxResult<bool> {
        lifecycle("KeyedCompositeVm::close()", || {
            let _running = self.keys.begin()?;
            let Some(child) = self.get_by_key(key) else {
                return Ok(false);
            };
            let mut first = None;
            let left = self.leave(&child, &mut first);
            finish_with_first_failure(first).map(|()| left)
        })
    }

    /// Removes `child` and ends its life. Returns `false` when this call did not
    /// remove it, also when the child has lost its key by then.
    fn leave(&self, child: &T, first: &mut Option<FirstFailure>) -> bool {
        let mut left = false;
        let still = || self.keys.has_key(child.id());
        retain_first_failure(first, || {
            self.inner.remove_reporting(child, still, &mut left)
        });
        // A failing callback of the removal fails it after the child has left.
        if left {
            retire(child, first);
        }
        left
    }

    fn is_disposed(&self) -> bool {
        self.inner.status() == ConstructionStatus::Disposed
    }

    /// Borrows the composite that holds the children. Clone it to build a filter
    /// or a forwarding decorator; a clone shares the same children.
    ///
    /// The keys follow every change that is made through it. This type fixes the
    /// selector, the selection mode and the construction of added children, so do
    /// not change those settings there.
    pub fn as_composite(&self) -> &CompositeVm<T, D> {
        &self.inner
    }

    /// Makes the children equal a snapshot, matched by a key of its own; see
    /// [`CompositeVm::reconcile`]. The children that it creates have no key here.
    pub fn reconcile<I, J>(
        &self,
        items: &[I],
        item_key: impl Fn(&I) -> J,
        child_key: impl Fn(&T) -> J,
        create: impl FnMut(&I) -> VmxResult<T>,
        update: impl FnMut(&T, &I) -> VmxResult<()>,
    ) -> VmxResult<()>
    where
        J: Eq + Hash,
    {
        self.inner
            .reconcile(items, item_key, child_key, create, update)
    }

    /// Coalesces notifications; see [`CompositeVm::batch_update`].
    pub fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        self.inner.batch_update(action);
    }

    /// Replaces the construct hook; see [`CompositeVm::on_construct`].
    pub fn on_construct<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.on_construct(hook);
    }

    /// Replaces the destruct hook; see [`CompositeVm::on_destruct`].
    pub fn on_destruct<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.on_destruct(hook);
    }

    /// Replaces the dispose hook; see [`CompositeVm::on_dispose`].
    pub fn on_dispose<F>(&self, hook: F)
    where
        F: FnMut() -> VmxResult<()> + Send + 'static,
    {
        self.inner.on_dispose(hook);
    }

    /// Sets the callback of `current`; see [`CompositeVm::on_current_changed`].
    pub fn on_current_changed<F>(&self, callback: F)
    where
        F: Fn(Option<T>) + Send + Sync + 'static,
    {
        self.inner.on_current_changed(callback);
    }

    /// The component core that the baseline members and the `VmNode` impl forward to.
    pub(crate) fn node_core(&self) -> &crate::component_core::ComponentCore<D> {
        self.inner.node_core()
    }
}

/// Members that only forward to the wrapped composite, which documents them.
macro_rules! forward_to_composite {
    ($($name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)*) => {
        impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher>
            KeyedCompositeVm<K, T, D>
        {
            $(
                #[doc = concat!("See [`CompositeVm::", stringify!($name), "`].")]
                pub fn $name(&self $(, $arg: $ty)*) $(-> $ret)? {
                    self.inner.$name($($arg),*)
                }
            )*
        }
    };
}

forward_to_composite! {
    id() -> usize;
    name() -> String;
    hint() -> String;
    view_model_type() -> ViewModelType;
    status() -> ConstructionStatus;
    is_constructed() -> bool;
    construct() -> VmxResult<()>;
    destruct() -> VmxResult<()>;
    reconstruct() -> VmxResult<()>;
    dispose() -> VmxResult<()>;
    parent_id() -> Option<usize>;
    items() -> Vec<T>;
    get(index: usize) -> Option<T>;
    len() -> usize;
    is_empty() -> bool;
    add(item: T) -> VmxResult<()>;
    insert(index: usize, item: T) -> VmxResult<()>;
    remove(item: &T) -> VmxResult<()>;
    remove_at(index: usize) -> VmxResult<T>;
    replace(index: usize, item: T) -> VmxResult<T>;
    clear() -> VmxResult<()>;
    move_item(from_index: usize, to_index: usize) -> VmxResult<()>;
    collection_changed() -> MessageStream;
    current() -> Option<T>;
    set_current(item: Option<T>) -> VmxResult<()>;
    select_component(item: &T) -> VmxResult<()>;
    deselect_component(item: &T) -> VmxResult<()>;
    can_select_component(item: &T) -> bool;
    can_select() -> bool;
    select();
    can_deselect() -> bool;
    deselect();
    is_current() -> bool;
    expand();
    collapse();
    toggle_expansion();
    is_expanded() -> bool;
    select_command() -> RelayCommand;
    deselect_command() -> RelayCommand;
    select_next_command() -> RelayCommand;
    select_previous_command() -> RelayCommand;
    reconstruct_command() -> RelayCommand;
}

impl_component_family!(
    { K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher } KeyedCompositeVm<K, T, D>,
    wrapped,
    publication
);

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher> PartialEq
    for KeyedCompositeVm<K, T, D>
{
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher> Eq
    for KeyedCompositeVm<K, T, D>
{
}

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: TreeNode, D: Dispatcher> TreeNode
    for KeyedCompositeVm<K, T, D>
{
    /// Returns the children in order (spec/13 §2).
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(self.items().into_iter().map(TreeNodeRef::new).collect())
    }
}

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher> VmCollection<T>
    for KeyedCompositeVm<K, T, D>
{
    fn items(&self) -> Vec<T> {
        self.inner.items()
    }
    fn get(&self, index: usize) -> Option<T> {
        self.inner.get(index)
    }
    fn len(&self) -> usize {
        self.inner.len()
    }
    fn is_empty(&self) -> bool {
        self.inner.is_empty()
    }
    fn add(&self, item: T) -> VmxResult<()> {
        self.inner.add(item)
    }
    fn insert(&self, index: usize, item: T) -> VmxResult<()> {
        self.inner.insert(index, item)
    }
    fn remove(&self, item: &T) -> VmxResult<()> {
        self.inner.remove(item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<T> {
        self.inner.remove_at(index)
    }
    fn replace(&self, index: usize, item: T) -> VmxResult<T> {
        self.inner.replace(index, item)
    }
    fn clear(&self) -> VmxResult<()> {
        self.inner.clear()
    }
    fn move_item(&self, from_index: usize, to_index: usize) -> VmxResult<()> {
        self.inner.move_item(from_index, to_index)
    }
    fn batch_update<F>(&self, action: F)
    where
        F: FnOnce(),
    {
        self.inner.batch_update(action);
    }
}

impl<K: Eq + Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher>
    SelectableVmCollection<T> for KeyedCompositeVm<K, T, D>
{
    fn current(&self) -> Option<T> {
        self.inner.current()
    }
    fn set_current(&self, item: Option<T>) -> VmxResult<()> {
        self.inner.set_current(item)
    }
    fn select_component(&self, item: &T) -> VmxResult<()> {
        self.inner.select_component(item)
    }
    fn deselect_component(&self, item: &T) -> VmxResult<()> {
        self.inner.deselect_component(item)
    }
    fn can_select_component(&self, item: &T) -> bool {
        self.inner.can_select_component(item)
    }
}
