//! Accumulating forward-only token paging.
//!
//! Spec: `spec/21-collections.md`; ADR-0033.

use super::{
    clone_locked, compensate_auto_start, lock, next_id, rollback_error, Arc, AsyncRelayCommand,
    CollectionChangeAction, CollectionChangedMessage, ConstructionStatus, Message, MessageHub,
    Mutex, MutexGuard, PropertyChangedMessage, VmNode, VmxResult,
};
use crate::commands::can_execute_changed_message;
use crate::reactive::{mutation, mutation_or, Natives, ReadSource};
use crate::sync_support::wait_for_owner;
use crate::wait_for_graph::{waits, Resource};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Condvar,
    },
    thread::{self, ThreadId},
};

struct TokenPagerLifecycleState {
    active_owner: Option<ThreadId>,
    active_depth: usize,
    dispose_requested: bool,
    cancel_active: bool,
    disposed: bool,
    /// The threads that wait for the commit or dispose state to change.
    waiters: usize,
    /// The thread of each `restore` or `reset` commit that joined another
    /// thread's active commit (ADR-0454).
    guests: Vec<ThreadId>,
}

impl TokenPagerLifecycleState {
    fn waiters(&mut self) -> &mut usize {
        &mut self.waiters
    }

    /// Whether `thread` runs a commit now, as the owner or as a guest.
    fn commits_on(&self, thread: ThreadId) -> bool {
        self.active_owner == Some(thread) || self.guests.contains(&thread)
    }
}

struct TokenPagerLifecycle {
    sender_id: usize,
    hub: MessageHub,
    state: Mutex<TokenPagerLifecycleState>,
    ready: Condvar,
}

impl TokenPagerLifecycle {
    fn new(sender_id: usize, hub: MessageHub) -> Self {
        Self {
            sender_id,
            hub,
            state: Mutex::new(TokenPagerLifecycleState {
                active_owner: None,
                active_depth: 0,
                dispose_requested: false,
                cancel_active: false,
                disposed: false,
                waiters: 0,
                guests: Vec::new(),
            }),
            ready: Condvar::new(),
        }
    }

    /// The commit and dispose lifecycle, as one wait-for graph resource
    /// (spec/03 §4.1).
    fn resource(&self) -> Resource {
        Resource::PagerLifecycle(std::ptr::from_ref(self) as usize)
    }

    /// Ends the outermost commit or the disposal, which the waiting threads
    /// observe. The edges of those threads are removed before they wake
    /// (spec/03 §4.1 rule 4).
    fn release(&self, state: &mut TokenPagerLifecycleState) {
        if state.waiters > 0 {
            waits().release_waiters(self.resource(), &[]);
        }
        self.ready.notify_all();
    }

    fn is_terminal(&self) -> bool {
        let state = lock(&self.state);
        state.dispose_requested || state.disposed
    }

    fn is_disposed(&self) -> bool {
        lock(&self.state).disposed
    }

    /// Begins the commit of a load or refresh. Its page is discarded when the
    /// wait for another thread's commit is refused (ADR-0260).
    fn begin_commit(self: &Arc<Self>) -> Option<TokenPagerCommit> {
        self.begin(false)
    }

    /// Begins the commit of a `restore` or `reset`. Its caller gets no result
    /// and does not call again, so the call must not be lost: when the wait for
    /// another thread's commit is refused, it joins that commit (ADR-0454).
    fn begin_replacement(self: &Arc<Self>) -> Option<TokenPagerCommit> {
        self.begin(true)
    }

    fn begin(self: &Arc<Self>, joins: bool) -> Option<TokenPagerCommit> {
        let current = thread::current().id();
        let mut state = lock(&self.state);
        while let Some(owner) = state.active_owner.filter(|owner| *owner != current) {
            let refused;
            (state, refused) = wait_for_owner(
                &self.state,
                &self.ready,
                state,
                TokenPagerLifecycleState::waiters,
                self.resource(),
                owner,
            );
            if refused {
                // The wait would close a wait-for cycle.
                if !joins || state.dispose_requested {
                    return None;
                }
                state.guests.push(current);
                return Some(TokenPagerCommit {
                    lifecycle: self.clone(),
                });
            }
        }
        if state.dispose_requested || state.disposed {
            return None;
        }
        if state.active_owner == Some(current) {
            state.active_depth += 1;
        } else {
            state.active_owner = Some(current);
            state.active_depth = 1;
        }
        Some(TokenPagerCommit {
            lifecycle: self.clone(),
        })
    }

    fn request_dispose(&self) {
        let current = thread::current().id();
        let mut state = lock(&self.state);
        if state.disposed {
            return;
        }
        if state.dispose_requested {
            if state.commits_on(current)
                || (state.active_owner.is_some() && self.hub.is_delivering_from(self.sender_id))
            {
                state.cancel_active = true;
                return;
            }
            // The first request's commit ends the pager: its finish sets
            // `disposed`. A refused wait returns and leaves that to the commit.
            while !state.disposed {
                let Some(owner) = state.active_owner else {
                    return;
                };
                let refused;
                (state, refused) = wait_for_owner(
                    &self.state,
                    &self.ready,
                    state,
                    TokenPagerLifecycleState::waiters,
                    self.resource(),
                    owner,
                );
                if refused {
                    return;
                }
            }
            return;
        }
        if state.active_owner.is_some() && self.hub.is_delivering_from(self.sender_id) {
            state.dispose_requested = true;
            state.cancel_active = true;
            return;
        }
        if state.commits_on(current) {
            state.dispose_requested = true;
            state.cancel_active = true;
            return;
        }
        state.dispose_requested = true;
        while let Some(owner) = state.active_owner {
            let refused;
            (state, refused) = wait_for_owner(
                &self.state,
                &self.ready,
                state,
                TokenPagerLifecycleState::waiters,
                self.resource(),
                owner,
            );
            if refused {
                // The wait would close a wait-for cycle. The request stands
                // and the commit stops publishing, and its finish ends the
                // pager, as the same-thread path does (ADR-0260).
                state.cancel_active = true;
                return;
            }
        }
        state.disposed = true;
        self.release(&mut state);
    }

    fn commit_allowed(&self) -> bool {
        !lock(&self.state).cancel_active
    }

    fn is_reentrant_context(&self) -> bool {
        let state = lock(&self.state);
        state.commits_on(thread::current().id())
            || (state.active_owner.is_some() && self.hub.is_delivering_from(self.sender_id))
    }

    fn finish_commit(&self) {
        let current = thread::current().id();
        let mut state = lock(&self.state);
        if state.active_owner != Some(current) {
            let guest = state.guests.iter().position(|thread| *thread == current);
            debug_assert!(guest.is_some());
            if let Some(guest) = guest {
                state.guests.swap_remove(guest);
            }
            return;
        }
        debug_assert!(state.active_depth > 0);
        state.active_depth -= 1;
        if state.active_depth > 0 {
            return;
        }
        // A guest that still commits becomes the owner, so a disposal waits for it too.
        state.active_owner = state.guests.first().copied();
        if let Some(owner) = state.active_owner {
            let guests = state.guests.len();
            state.guests.retain(|thread| *thread != owner);
            state.active_depth = guests - state.guests.len();
        } else if state.dispose_requested {
            state.disposed = true;
        }
        self.release(&mut state);
    }
}

struct TokenPagerCommit {
    lifecycle: Arc<TokenPagerLifecycle>,
}

/// The native nodes of [`TokenPagedComposition`] (R15.1).
const ITEMS: &str = "items";
const NATIVES: &[&str] = &[ITEMS, "current_token", "has_more"];

/// Publishes a committed operation. Its native nodes commit first, as
/// one write: `items` when the items changed, and the cursor (R15.2).
fn publish_pager_changes(
    natives: &Natives,
    hub: &MessageHub,
    id: usize,
    reset: bool,
    commit: &TokenPagerCommit,
) {
    let names = if reset { NATIVES } else { &NATIVES[1..] };
    natives.publish(names, || send_pager_changes(hub, id, reset, commit));
}

fn send_pager_changes(hub: &MessageHub, id: usize, reset: bool, commit: &TokenPagerCommit) {
    if reset {
        hub.send(Message::CollectionChanged(CollectionChangedMessage {
            sender_id: id,
            sender_name: "TokenPagedComposition".into(),
            property_name: "items".into(),
            action: CollectionChangeAction::Reset,
            old_index: None,
            new_index: None,
        }));
        if !commit.is_allowed() {
            return;
        }
    }
    for &property_name in NATIVES {
        hub.send(Message::PropertyChanged(PropertyChangedMessage {
            sender_id: id,
            sender_name: "TokenPagedComposition".into(),
            property_name: property_name.into(),
        }));
        if !commit.is_allowed() {
            return;
        }
    }
}

fn publish_command_change(command_trigger: &MessageHub, id: usize) {
    command_trigger.send(can_execute_changed_message(id, "TokenPagedComposition"));
}

/// One accumulated item, held as two copies behind their own locks (#1277).
///
/// `items()` clones the `read` copy, and a refresh clones the `compare` copy
/// for its plan comparison. No commit takes either lock: a commit moves only
/// the handles, under the items lock. So `T::clone` never runs under a lock
/// that a load or refresh waits for, and a reader's clone never blocks a
/// refresh's comparison of the same item. `Mutex<T>` is `Sync` when
/// `T: Send`, so the pager keeps its `T: Clone + PartialEq + Send` bound.
struct StoredItem<T> {
    read: Arc<Mutex<T>>,
    compare: Arc<Mutex<T>>,
}

impl<T> Clone for StoredItem<T> {
    fn clone(&self) -> Self {
        Self {
            read: Arc::clone(&self.read),
            compare: Arc::clone(&self.compare),
        }
    }
}

type StoredItems<T> = Mutex<Vec<StoredItem<T>>>;

/// Clones a loaded page for its comparison copies. It runs `T::clone`, so
/// callers run it before the commit begins and hold no pager lock.
fn compare_copies<T: Clone>(page: &[T]) -> Vec<T> {
    page.to_vec()
}

/// Stores a loaded page with its comparison copies. No user code runs.
fn store_page<T>(page: Vec<T>, compare: Vec<T>) -> Vec<StoredItem<T>> {
    debug_assert_eq!(page.len(), compare.len());
    page.into_iter()
        .zip(compare)
        .map(|(read, compare)| StoredItem {
            read: Arc::new(Mutex::new(read)),
            compare: Arc::new(Mutex::new(compare)),
        })
        .collect()
}

/// Copies one copy of every stored item. The items lock is held only to copy
/// the handles; each `T::clone` runs after it is released.
fn copy_items<T: Clone>(
    items: &StoredItems<T>,
    copy: impl Fn(&StoredItem<T>) -> &Arc<Mutex<T>>,
) -> Vec<T> {
    let stored = lock(items).clone();
    stored.iter().map(|item| clone_locked(copy(item))).collect()
}

/// How a refreshed first page is committed. `items` and the cursor must
/// describe one loaded prefix (spec 21 §6.2, ADR-0136): a matching page as
/// long as the accumulator refreshes its continuation; a shorter matching
/// non-terminal page keeps the prior one, because its token addresses items
/// the accumulator already holds; anything else replaces the accumulator.
struct RefreshPlan {
    replace_items: bool,
    adopt_token: bool,
}

impl RefreshPlan {
    fn new<T: PartialEq>(items: &[T], page: &[T], has_next: bool) -> Self {
        let head_matches = items.len() >= page.len() && items[..page.len()] == *page;
        let same_length = items.len() == page.len();
        let retain = head_matches && (same_length || (!page.is_empty() && has_next));
        Self {
            replace_items: !retain,
            adopt_token: !retain || same_length,
        }
    }

    /// Clones `page` for its comparison copies when the plan replaces the
    /// items. It runs `T::clone`, so callers run it before the commit begins.
    fn compare_copies<T: Clone>(&self, page: &[T]) -> Vec<T> {
        if self.replace_items {
            compare_copies(page)
        } else {
            Vec::new()
        }
    }

    /// Stores `page` when the plan replaces the items. Otherwise it returns
    /// no items and the unadopted page, which callers drop only after
    /// releasing the commit. No user code runs.
    fn store_page<T>(&self, page: Vec<T>, compare: Vec<T>) -> (Vec<StoredItem<T>>, Option<Vec<T>>) {
        if self.replace_items {
            (store_page(page, compare), None)
        } else {
            (Vec::new(), Some(page))
        }
    }

    /// Commits the plan's items through the held items lock and returns the
    /// displaced items, which callers drop only after releasing the commit.
    fn apply_items<T>(&self, items: &mut Vec<T>, page: Vec<T>) -> Vec<T> {
        if self.replace_items {
            std::mem::replace(items, page)
        } else {
            page
        }
    }

    /// Commits the plan's cursor and returns the displaced token, or the
    /// unadopted `next`, which callers drop only after releasing the commit.
    fn apply_token<Token>(
        &self,
        cursor: &Cursor<Token>,
        has_more: &Mutex<bool>,
        next: Option<Token>,
    ) -> CursorWrite<Token> {
        if self.adopt_token {
            write_cursor(cursor, has_more, next)
        } else {
            (None, next)
        }
    }
}

/// The stored continuation token. The lock guards only the slot, and readers
/// hold it just long enough to clone the `Arc`. `Token::clone` runs with no
/// lock held, so a clone can wait for any load, refresh or other cursor read
/// of the same pager, or read the cursor again on its own thread (#1162,
/// #1278, ADR-0202). Readers share the stored token, so the pager requires
/// `Token: Sync`.
type Cursor<Token> = Mutex<Option<Arc<Token>>>;

/// A caller's release of one item (ADR-0301). The pager passes it each unit it
/// displaces, does not commit, or holds at disposal.
type ItemCleanup<T> = Arc<dyn Fn(T) + Send + Sync + 'static>;

/// The cleanup callback of one pager and the one-time flag for its held items.
/// The callback is read at each release, so `with_cleanup_item` can set it
/// before the first load.
struct ItemRelease<T> {
    callback: Mutex<Option<ItemCleanup<T>>>,
    held_released: AtomicBool,
}

impl<T> ItemRelease<T> {
    fn new() -> Self {
        Self {
            callback: Mutex::new(None),
            held_released: AtomicBool::new(false),
        }
    }
}

/// Passes each unit to the callback once, in order. A callback that panics
/// skips no later unit (ADR-0301 rule 5). `values` runs only when the pager has
/// a callback, so a pager without one calls no caller code (rule 1). No pager
/// lock is held while the callback or a `T::clone` in `values` runs.
fn release_values<T>(release: &ItemRelease<T>, values: impl FnOnce() -> Vec<T>) {
    let callback = lock(&release.callback).clone();
    let Some(callback) = callback else {
        return;
    };
    for value in values() {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| callback(value)));
    }
}

/// Releases the units of stored items. Each value is cloned from the stored
/// read copy only when the pager has a callback.
fn release_stored<T: Clone>(release: &ItemRelease<T>, stored: Vec<StoredItem<T>>) {
    release_values(release, || {
        stored.iter().map(|item| clone_locked(&item.read)).collect()
    });
}

/// Releases the items the pager holds once its disposal has finished, once. An
/// operation creates it first, so it drops after the operation's commit guard
/// and after its own releases (ADR-0301 rule 2). Items stop changing once the
/// disposal is complete, so the copy taken here is the held set.
struct HeldItems<T: Clone> {
    items: Arc<StoredItems<T>>,
    lifecycle: Arc<TokenPagerLifecycle>,
    release: Arc<ItemRelease<T>>,
}

impl<T: Clone> Drop for HeldItems<T> {
    fn drop(&mut self) {
        if !self.lifecycle.is_disposed() || self.release.held_released.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let stored = lock(&self.items).clone();
        release_stored(&self.release, stored);
    }
}

/// Clones the stored token with no pager lock held while `Token::clone` runs.
///
/// The reader's `Arc` drops after the clone, also with no lock held, so a
/// last-reference `Token::drop` runs outside every pager lock.
fn read_cursor<Token: Clone>(cursor: &Cursor<Token>) -> Option<Token> {
    let stored = lock(cursor).clone();
    stored.map(|token| Token::clone(&token))
}

/// The values a cursor write displaced: the stored token it replaced, and a
/// token it did not adopt. Callers drop them only after they release the
/// commit, so `Token::drop` runs outside every pager lock.
type CursorWrite<Token> = (Option<Arc<Token>>, Option<Token>);

/// Stores the `next` token of a page and its `has_more`, and returns the
/// displaced token.
fn write_cursor<Token>(
    cursor: &Cursor<Token>,
    has_more: &Mutex<bool>,
    next: Option<Token>,
) -> CursorWrite<Token> {
    let more = next.is_some();
    store_cursor(cursor, has_more, next, more)
}

/// Stores `next` and `more`, and returns the displaced token. No user code runs
/// here: the slot swap moves an `Arc` and allocates a new one.
fn store_cursor<Token>(
    cursor: &Cursor<Token>,
    has_more: &Mutex<bool>,
    next: Option<Token>,
    more: bool,
) -> CursorWrite<Token> {
    let stored = next.map(Arc::new);
    let displaced = std::mem::replace(&mut *lock(cursor), stored);
    *lock(has_more) = more;
    (displaced, None)
}

/// Starts a load or refresh; a later start makes every earlier one stale.
///
/// The start takes `gate`, which a commit holds from its final check until it
/// has written the items and the cursor. A start therefore lands before that
/// check, which makes the commit stale, or after the writes (#1045). No user
/// code runs under `gate`. A commit holds it while it takes the cursor slot
/// lock, but a reader holds that lock only to clone the stored `Arc`, never
/// while `Token::clone` runs (#1162, #1278).
fn begin_operation(gate: &Mutex<()>, generation: &AtomicUsize) -> usize {
    let _start = lock(gate);
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

/// Starts a command load, or returns `None` when the cursor is terminal.
///
/// A refresh or another load can commit a terminal token after the load
/// command admitted this run. Such a load is not an operation start: it
/// fetches nothing and supersedes nothing (spec 21 §6.2, ADR-0169). The check
/// and the start share `gate`, and a commit writes `has_more` under `gate`, so
/// no terminal commit lands between them. The lock order is `gate`, then
/// `has_more`, which matches the commit order.
fn begin_load(gate: &Mutex<()>, generation: &AtomicUsize, has_more: &Mutex<bool>) -> Option<usize> {
    let _start = lock(gate);
    if !*lock(has_more) {
        return None;
    }
    Some(generation.fetch_add(1, Ordering::SeqCst) + 1)
}

/// The locks a current commit writes under: the items, and the operation gate,
/// which keeps every start out until the cursor is written too.
struct CurrentCommit<'a, T> {
    items: MutexGuard<'a, Vec<T>>,
    gate: MutexGuard<'a, ()>,
}

impl<T> CurrentCommit<'_, T> {
    /// Runs `write_items` on the held items, releases them, then runs
    /// `write_cursor`, and releases the gate only after both writes. Returns
    /// both results, which hold the displaced values.
    fn write<I, C>(
        self,
        write_items: impl FnOnce(&mut Vec<T>) -> I,
        write_cursor: impl FnOnce() -> C,
    ) -> (I, C) {
        let Self { mut items, gate } = self;
        let displaced_items = write_items(&mut items);
        drop(items);
        let displaced_cursor = write_cursor();
        #[cfg(test)]
        operation_start_tests::pause_before_gate_release();
        drop(gate);
        (displaced_items, displaced_cursor)
    }
}

/// Takes the items lock, then `gate`, and returns both when `operation` is
/// still current and `commit` is allowed (spec 21 §6.2, #1045). The items lock
/// comes first, so a start does not wait while this commit waits for it.
fn lock_current<'a, T>(
    items: &'a Mutex<Vec<T>>,
    gate: &'a Mutex<()>,
    generation: &AtomicUsize,
    operation: usize,
    commit: &TokenPagerCommit,
) -> Option<CurrentCommit<'a, T>> {
    let items = lock(items);
    let gate = lock(gate);
    (commit.is_allowed() && is_current_operation(generation, operation))
        .then_some(CurrentCommit { items, gate })
}

/// Starts a `restore` or `reset` and takes its commit locks in one step, when
/// `commit` is allowed. The call has its values before it starts, so no other
/// operation can start between its start and its writes and make it stale
/// (ADR-0454). The lock order is that of [`lock_current`].
fn lock_started<'a, T>(
    items: &'a Mutex<Vec<T>>,
    gate: &'a Mutex<()>,
    generation: &AtomicUsize,
    commit: &TokenPagerCommit,
) -> Option<CurrentCommit<'a, T>> {
    let items = lock(items);
    let gate = lock(gate);
    if !commit.is_allowed() {
        return None;
    }
    generation.fetch_add(1, Ordering::SeqCst);
    Some(CurrentCommit { items, gate })
}

fn is_current_operation(generation: &AtomicUsize, operation: usize) -> bool {
    generation.load(Ordering::SeqCst) == operation
}

/// Constructs `page` item by item while `operation` is current and `commit`
/// is allowed. A construct hook can start a newer load or refresh or dispose
/// the pager; the stale operation then constructs nothing more and returns
/// `Ok(false)`, so it commits nothing (spec 21 §6.2). An item that was already
/// `Constructed` is not recorded, so the rollback never destructs it. When an
/// item's construct fails, each item this call constructed is destructed back
/// to `Destructed`, last first, and the failure is returned. A failed destruct
/// makes the returned error the rollback failure, which keeps both (spec 21
/// §6.2, ADR-0261, ADR-0123).
fn construct_while_current<T: VmNode>(
    page: &[T],
    generation: &AtomicUsize,
    operation: usize,
    commit: &TokenPagerCommit,
) -> VmxResult<bool> {
    let current = || commit.is_allowed() && is_current_operation(generation, operation);
    let mut constructed: Vec<(&T, ConstructionStatus)> = Vec::new();
    for item in page {
        if !current() {
            return Ok(false);
        }
        let original_status = item.status();
        if let Err(error) = item.construct() {
            let mut compensation_error = None;
            for (constructed_item, original) in constructed.iter().rev() {
                compensation_error =
                    compensation_error.or(compensate_auto_start(*constructed_item, *original));
            }
            return Err(rollback_error(error, compensation_error));
        }
        if original_status != ConstructionStatus::Constructed {
            constructed.push((item, original_status));
        }
    }
    Ok(current())
}

/// The construct step of a pager, run on a loaded page before it is stored.
/// It returns `Ok(false)` when the operation went stale.
type ConstructStep<T> = fn(&[T], &AtomicUsize, usize, &TokenPagerCommit) -> VmxResult<bool>;

/// Runs the construct step of a pager that has one. A pager without a step
/// always proceeds.
fn run_construct_step<T>(
    construct: Option<ConstructStep<T>>,
    page: &[T],
    generation: &AtomicUsize,
    operation: usize,
    commit: &TokenPagerCommit,
) -> VmxResult<bool> {
    match construct {
        Some(construct) => construct(page, generation, operation, commit),
        None => Ok(true),
    }
}

impl TokenPagerCommit {
    fn is_allowed(&self) -> bool {
        self.lifecycle.commit_allowed()
    }
}

impl Drop for TokenPagerCommit {
    fn drop(&mut self) {
        self.lifecycle.finish_commit();
    }
}

#[derive(Clone)]
/// An accumulated, forward-only page sequence driven by continuation tokens.
///
/// The token type is `Clone + Send + Sync + 'static`. Readers share one stored
/// token and clone it with no pager lock held (spec/21 §6.1, ADR-0202). A
/// `Send`-only token, such as one that holds a `Cell`, does not compile; keep
/// its state in a `Mutex` or an atomic instead:
///
/// ```compile_fail
/// use vmx::TokenPagedComposition;
///
/// let _pages = TokenPagedComposition::<i32, std::cell::Cell<u8>>::new(None);
/// ```
///
/// The caller owns the items: the composition never disposes an item (spec 21 §6.2, ADR-0273).
pub struct TokenPagedComposition<
    T: Clone + PartialEq + Send + 'static,
    Token: Clone + Send + Sync + 'static,
> {
    id: usize,
    items: Arc<StoredItems<T>>,
    next_token: Arc<Cursor<Token>>,
    has_more: Arc<Mutex<bool>>,
    hub: MessageHub,
    command_change_trigger: MessageHub,
    load_more_command: AsyncRelayCommand,
    refresh_command: AsyncRelayCommand,
    lifecycle: Arc<TokenPagerLifecycle>,
    operation_generation: Arc<AtomicUsize>,
    operation_gate: Arc<Mutex<()>>,
    item_release: Arc<ItemRelease<T>>,
    natives: Natives,
}

impl<T: Clone + PartialEq + Send + 'static, Token: Clone + Send + Sync + 'static>
    TokenPagedComposition<T, Token>
{
    /// Creates an empty pager whose default loader immediately reaches the end.
    ///
    /// The token argument is retained for source compatibility and ignored;
    /// token paging always starts and refreshes from `None`.
    pub fn new(_initial_token: Option<Token>) -> Self {
        Self::with_loader(None, |_token| Ok((Vec::new(), None)))
    }

    /// Creates a pager with a private message hub and the supplied loader.
    ///
    /// The token argument is retained for source compatibility and ignored.
    ///
    /// The loader returns `Err` when the fetch fails, and a failed fetch changes
    /// no state. The failure takes the route of [`refresh()`](Self::refresh)
    /// and [`load_next()`](Self::load_next) (spec 21 §6.2).
    pub fn with_loader<F>(_initial_token: Option<Token>, loader: F) -> Self
    where
        F: Fn(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)> + Send + Sync + 'static,
    {
        Self::build(None, loader, MessageHub::new(), None)
    }

    /// Creates a pager that publishes collection resets to `hub`.
    ///
    /// The token argument is retained for source compatibility and ignored.
    /// The loader's failure route is the same as [`with_loader`](Self::with_loader).
    pub fn with_loader_and_hub<F>(_initial_token: Option<Token>, loader: F, hub: MessageHub) -> Self
    where
        F: Fn(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)> + Send + Sync + 'static,
    {
        Self::build(None, loader, hub, None)
    }

    /// Builds the pager for every constructor. `construct`, when present, runs
    /// on each loaded page before it is stored, and on a refresh only when the
    /// refresh replaces the items.
    fn build<F>(
        _initial_token: Option<Token>,
        loader: F,
        hub: MessageHub,
        construct: Option<ConstructStep<T>>,
    ) -> Self
    where
        F: Fn(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)> + Send + Sync + 'static,
    {
        let id = next_id();
        let items = Arc::new(Mutex::new(Vec::new()));
        let next_token = Arc::new(Mutex::new(None));
        let has_more = Arc::new(Mutex::new(true));
        let loader = Arc::new(loader);
        let lifecycle = Arc::new(TokenPagerLifecycle::new(id, hub.clone()));
        let command_change_trigger = MessageHub::new();
        let operation_generation = Arc::new(AtomicUsize::new(0));
        let operation_gate = Arc::new(Mutex::new(()));
        let item_release = Arc::new(ItemRelease::new());
        let natives = Natives::default();

        let load_more_natives = natives.clone();
        let load_more_items = items.clone();
        let load_more_token = next_token.clone();
        let load_more_has_more = has_more.clone();
        let load_more_loader = loader.clone();
        let load_more_hub = hub.clone();
        let load_more_lifecycle = lifecycle.clone();
        let load_more_trigger = command_change_trigger.clone();
        let load_more_generation = operation_generation.clone();
        let load_more_gate = operation_gate.clone();
        let load_more_release = item_release.clone();
        let load_more_construct = construct;
        let load_more_command = AsyncRelayCommand::builder()
            .task(move |_cancellation| {
                let _held = HeldItems {
                    items: load_more_items.clone(),
                    lifecycle: load_more_lifecycle.clone(),
                    release: load_more_release.clone(),
                };
                if load_more_lifecycle.is_terminal() {
                    return Ok(());
                }
                let Some(operation) =
                    begin_load(&load_more_gate, &load_more_generation, &load_more_has_more)
                else {
                    return Ok(());
                };
                let token = read_cursor(&load_more_token);
                if load_more_lifecycle.is_terminal() {
                    return Ok(());
                }
                let (page, next) = load_more_loader(token)?;
                let compare = compare_copies(&page);
                let Some(commit) = load_more_lifecycle.begin_commit() else {
                    release_values(&load_more_release, || page);
                    return Ok(());
                };
                match run_construct_step(
                    load_more_construct,
                    &page,
                    &load_more_generation,
                    operation,
                    &commit,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        drop(commit);
                        release_values(&load_more_release, || page);
                        return Ok(());
                    }
                    Err(error) => {
                        drop(commit);
                        release_values(&load_more_release, || page);
                        return Err(error);
                    }
                }
                let page = store_page(page, compare);
                let Some(current) = lock_current(
                    &load_more_items,
                    &load_more_gate,
                    &load_more_generation,
                    operation,
                    &commit,
                ) else {
                    drop(commit);
                    release_stored(&load_more_release, page);
                    return Ok(());
                };
                let changed = !page.is_empty();
                let ((), previous_token) = current.write(
                    |items| items.extend(page),
                    || write_cursor(&load_more_token, &load_more_has_more, next),
                );
                publish_pager_changes(&load_more_natives, &load_more_hub, id, changed, &commit);
                let publish_command = commit.is_allowed();
                drop(commit);
                if publish_command {
                    publish_command_change(&load_more_trigger, id);
                }
                drop(previous_token);
                Ok(())
            })
            .predicate({
                let has_more = has_more.clone();
                move || *lock(&has_more)
            })
            .trigger(command_change_trigger.clone())
            // A library command: its predicate runs untracked (R10.10).
            .untracked_predicate()
            .build();

        let refresh_natives = natives.clone();
        let refresh_items = items.clone();
        let refresh_next_token = next_token.clone();
        let refresh_has_more = has_more.clone();
        let refresh_loader = loader.clone();
        let refresh_hub = hub.clone();
        let refresh_lifecycle = lifecycle.clone();
        let refresh_trigger = command_change_trigger.clone();
        let refresh_generation = operation_generation.clone();
        let refresh_gate = operation_gate.clone();
        let refresh_release = item_release.clone();
        let refresh_construct = construct;
        let refresh_command = AsyncRelayCommand::builder()
            .task(move |_cancellation| {
                let _held = HeldItems {
                    items: refresh_items.clone(),
                    lifecycle: refresh_lifecycle.clone(),
                    release: refresh_release.clone(),
                };
                if refresh_lifecycle.is_terminal() {
                    return Ok(());
                }
                let operation = begin_operation(&refresh_gate, &refresh_generation);
                let (page, next) = refresh_loader(None)?;
                // Compare before the commit begins, on a copy, so no pager
                // lock is held and no other commit waits while `T::clone` and
                // `PartialEq` run: they may wait for another load or refresh
                // (#1277). Items change only in a commit of a current
                // operation, and every operation that starts after this one
                // makes it stale, so a change after the comparison is
                // rejected by the operation check in `lock_current`.
                let current = copy_items(&refresh_items, |item| &item.compare);
                let plan = RefreshPlan::new(&current, &page, next.is_some());
                drop(current);
                let compare = plan.compare_copies(&page);
                let Some(commit) = refresh_lifecycle.begin_commit() else {
                    release_values(&refresh_release, || page);
                    return Ok(());
                };
                if !commit.is_allowed() || !is_current_operation(&refresh_generation, operation) {
                    drop(commit);
                    release_values(&refresh_release, || page);
                    return Ok(());
                }
                let constructed = if plan.replace_items {
                    run_construct_step(
                        refresh_construct,
                        &page,
                        &refresh_generation,
                        operation,
                        &commit,
                    )
                } else {
                    Ok(true)
                };
                match constructed {
                    Ok(true) => {}
                    Ok(false) => {
                        drop(commit);
                        release_values(&refresh_release, || page);
                        return Ok(());
                    }
                    Err(error) => {
                        drop(commit);
                        release_values(&refresh_release, || page);
                        return Err(error);
                    }
                }
                let (page, unadopted) = plan.store_page(page, compare);
                let Some(current) = lock_current(
                    &refresh_items,
                    &refresh_gate,
                    &refresh_generation,
                    operation,
                    &commit,
                ) else {
                    drop(commit);
                    release_stored(&refresh_release, page);
                    release_values(&refresh_release, || unadopted.unwrap_or_default());
                    return Ok(());
                };
                let (displaced, displaced_token) = current.write(
                    |items| plan.apply_items(items, page),
                    || plan.apply_token(&refresh_next_token, &refresh_has_more, next),
                );
                publish_pager_changes(
                    &refresh_natives,
                    &refresh_hub,
                    id,
                    plan.replace_items,
                    &commit,
                );
                let publish_command = commit.is_allowed();
                drop(commit);
                if publish_command {
                    publish_command_change(&refresh_trigger, id);
                }
                release_stored(&refresh_release, displaced);
                drop(displaced_token);
                release_values(&refresh_release, || unadopted.unwrap_or_default());
                Ok(())
            })
            .trigger(command_change_trigger.clone())
            // A library command: its predicate runs untracked (R10.10).
            .untracked_predicate()
            .build();

        Self {
            id,
            items,
            next_token,
            has_more,
            hub,
            command_change_trigger,
            load_more_command,
            refresh_command,
            lifecycle,
            operation_generation,
            operation_gate,
            item_release,
            natives,
        }
    }

    /// Returns this pager's stable sender identity.
    pub fn id(&self) -> usize {
        self.id
    }

    /// Sets the callback that releases each item the pager displaces, does not
    /// commit, or holds at disposal, once each (ADR-0301). Call it before the
    /// first load. Without a callback the pager calls no caller code for release.
    pub fn with_cleanup_item<F>(self, cleanup: F) -> Self
    where
        F: Fn(T) + Send + Sync + 'static,
    {
        let callback: ItemCleanup<T> = Arc::new(cleanup);
        *lock(&self.item_release.callback) = Some(callback);
        self
    }

    fn held_items(&self) -> HeldItems<T> {
        HeldItems {
            items: self.items.clone(),
            lifecycle: self.lifecycle.clone(),
            release: self.item_release.clone(),
        }
    }

    /// Returns a snapshot of all items accumulated so far.
    ///
    /// The pager runs `T::clone` here with no pager lock held (#1277). A
    /// clone can therefore wait for another thread to start or commit a load
    /// or refresh of this pager, including a refresh that compares the same
    /// item. Each loaded item is cloned once more when its page is stored,
    /// for the refresh comparison. Two limits remain, because every
    /// `items()` clone of one stored item runs under that item's own lock:
    ///
    /// - Clones of the same stored item take turns. A `T::clone` must not
    ///   wait for another thread's `items()` call.
    /// - The lock is not re-entrant. A `T::clone` must not call `items()`
    ///   again on its own thread. That call blocks forever.
    pub fn items(&self) -> Vec<T> {
        self.natives.track(ITEMS);
        copy_items(&self.items, |item| &item.read)
    }

    /// Returns the continuation token for the next page.
    ///
    /// The pager runs `Token::clone` here, and in each load's cursor read,
    /// with no pager lock held (#1162, #1278, ADR-0202). A clone can
    /// therefore wait for another thread to start or commit a load or
    /// refresh of this pager. Clones of one stored token can run at once,
    /// because `Token: Sync`. A clone can also read the cursor again on its
    /// own thread, for example through `current_token()`.
    pub fn current_token(&self) -> Option<Token> {
        self.natives.track("current_token");
        read_cursor(&self.next_token)
    }

    /// Reports whether the loader supplied another continuation token.
    pub fn has_more(&self) -> bool {
        self.natives.track("has_more");
        *lock(&self.has_more)
    }

    /// Reports whether another page can currently be loaded.
    pub fn can_load_more(&self) -> bool {
        self.load_more_command.can_execute()
    }

    /// Returns the command that appends the next page.
    pub fn load_more_command(&self) -> AsyncRelayCommand {
        self.load_more_command.clone()
    }

    /// Returns the command that reloads from the initial token.
    pub fn refresh_command(&self) -> AsyncRelayCommand {
        self.refresh_command.clone()
    }

    /// Returns the hub used for collection reset messages.
    pub fn hub(&self) -> MessageHub {
        self.hub.clone()
    }

    /// Executes the configured refresh command.
    ///
    /// The refresh clones each item's comparison copy with no pager lock
    /// held, so that `T::clone` may wait for a load or another operation of
    /// this pager (#1277). Comparison clones of one stored item take turns,
    /// so such a clone must not wait for another thread's refresh.
    ///
    /// Outside a reentrant context, this call waits for the command and returns
    /// its result: a loader error, or an item whose construct fails under
    /// `with_auto_construct_loader` (ADR-0261), returns `Err`, and a loader
    /// panic resumes on this thread. Inside a reentrant context, the call uses
    /// `execute()`, which sends the failure to `refresh_command().error_stream()`,
    /// and returns `Ok(())`. When the wait-for graph refuses the join (ADR-0260),
    /// the call returns `Ok(())` and the command finishes on its worker.
    pub fn refresh(&self) -> VmxResult<()> {
        // R5.7, R16.7: inside an evaluation frame it returns the write error.
        mutation("TokenPagedComposition::refresh", || self.refresh_now())
    }

    fn refresh_now(&self) -> VmxResult<()> {
        if self.lifecycle.is_terminal() {
            return Ok(());
        }
        if self.lifecycle.is_reentrant_context() {
            self.refresh_command.execute();
            return Ok(());
        }
        match self.refresh_command.execute_and_join() {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Appends one page from an ad hoc loader and updates continuation state.
    ///
    /// This call does not check [`has_more()`](Self::has_more). The caller
    /// supplies the loader, so the call calls it with the current
    /// continuation token also when `has_more()` is false, and appends the
    /// page that it returns (ADR-0169). The gated path is
    /// [`load_more_command()`](Self::load_more_command) and
    /// [`load_next()`](Self::load_next): a run of that command checks
    /// `has_more()` when its load starts, and a run that finds a terminal
    /// token fetches nothing and supersedes nothing.
    ///
    /// Each call starts a new operation. That operation supersedes every load
    /// and refresh that started before it and is still in flight: their
    /// results are discarded and do not commit. A load or refresh that starts
    /// after this call supersedes it in the same way.
    ///
    /// When the loader returns `Err`, the call changes no state and publishes
    /// nothing, and returns that error. A loader panic unwinds into the caller.
    ///
    /// After [`dispose()`](Self::dispose), the call does nothing and returns `Ok(())`.
    pub fn load_more<F>(&self, loader: F) -> VmxResult<()>
    where
        F: FnOnce(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)>,
    {
        mutation("TokenPagedComposition::load_more", || {
            self.load_more_now(loader)
        })
    }

    fn load_more_now<F>(&self, loader: F) -> VmxResult<()>
    where
        F: FnOnce(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)>,
    {
        if self.lifecycle.is_terminal() {
            return Ok(());
        }
        let _held = self.held_items();
        let operation = begin_operation(&self.operation_gate, &self.operation_generation);
        let token = read_cursor(&self.next_token);
        if self.lifecycle.is_terminal() {
            return Ok(());
        }
        let (page, next_token) = loader(token)?;
        let compare = compare_copies(&page);
        let Some(commit) = self.lifecycle.begin_commit() else {
            release_values(&self.item_release, || page);
            return Ok(());
        };
        let page = store_page(page, compare);
        let Some(current) = lock_current(
            &self.items,
            &self.operation_gate,
            &self.operation_generation,
            operation,
            &commit,
        ) else {
            drop(commit);
            release_stored(&self.item_release, page);
            return Ok(());
        };
        let changed = !page.is_empty();
        let ((), previous_token) = current.write(
            |items| items.extend(page),
            || write_cursor(&self.next_token, &self.has_more, next_token),
        );
        publish_pager_changes(&self.natives, &self.hub, self.id, changed, &commit);
        let publish_command = commit.is_allowed();
        drop(commit);
        if publish_command {
            publish_command_change(&self.command_change_trigger, self.id);
        }
        drop(previous_token);
        Ok(())
    }

    /// Replaces the items with `items` and the continuation token with
    /// `next_token`, without a call to the loader.
    ///
    /// The pager then counts as loaded, so [`has_more()`](Self::has_more) tells
    /// whether `next_token` is a token. A load or refresh in flight is
    /// superseded: its page is not committed. The items are not constructed.
    /// With [`with_cleanup_item`](Self::with_cleanup_item), the pager owns each
    /// given item as it owns a loaded one.
    ///
    /// The call clones each item once, for the refresh comparison, and holds no
    /// pager lock then. It waits for another thread's commit to finish its
    /// notifications. When the wait-for graph refuses that wait, the call
    /// commits and publishes at once (spec 21 §6.2, ADR-0454).
    ///
    /// After [`dispose()`](Self::dispose), nothing changes, and the given items
    /// are only released. Inside an evaluation frame, the call is refused and
    /// the given items are dropped.
    pub fn restore(&self, items: Vec<T>, next_token: Option<Token>) {
        mutation_or("TokenPagedComposition::restore", (), || {
            let more = next_token.is_some();
            self.replace_now(items, next_token, more);
        });
    }

    /// Returns to the never-loaded state: no items, no token, and
    /// [`has_more()`](Self::has_more) is true.
    ///
    /// It makes no call to the loader. It supersedes a load or refresh in
    /// flight, and it waits for another thread's commit, as
    /// [`restore`](Self::restore) does. After [`dispose()`](Self::dispose) it
    /// does nothing (spec 21 §6.2, ADR-0454).
    pub fn reset(&self) {
        mutation_or("TokenPagedComposition::reset", (), || {
            self.replace_now(Vec::new(), None, true);
        });
    }

    /// The commit of `restore` and `reset`.
    fn replace_now(&self, items: Vec<T>, next_token: Option<Token>, more: bool) {
        let _held = self.held_items();
        if self.lifecycle.is_terminal() {
            release_values(&self.item_release, || items);
            return;
        }
        let compare = compare_copies(&items);
        let Some(commit) = self.lifecycle.begin_replacement() else {
            release_values(&self.item_release, || items);
            return;
        };
        let page = store_page(items, compare);
        let filled = !page.is_empty();
        let Some(current) = lock_started(
            &self.items,
            &self.operation_gate,
            &self.operation_generation,
            &commit,
        ) else {
            drop(commit);
            release_stored(&self.item_release, page);
            return;
        };
        let (displaced, previous_token) = current.write(
            |stored| std::mem::replace(stored, page),
            || store_cursor(&self.next_token, &self.has_more, next_token, more),
        );
        // Items that were empty and stay empty are not mutated (ADR-0287).
        let changed = filled || !displaced.is_empty();
        publish_pager_changes(&self.natives, &self.hub, self.id, changed, &commit);
        let publish_command = commit.is_allowed();
        drop(commit);
        if publish_command {
            publish_command_change(&self.command_change_trigger, self.id);
        }
        release_stored(&self.item_release, displaced);
        drop(previous_token);
    }

    /// Executes the configured next-page command.
    ///
    /// Outside a reentrant context, this call waits for the command and returns
    /// its result: a loader error, or an item whose construct fails under
    /// `with_auto_construct_loader` (ADR-0261), returns `Err`, and a loader
    /// panic resumes on this thread. Inside a reentrant context, the call uses
    /// `execute()`, which sends the failure to `load_more_command().error_stream()`,
    /// and returns `Ok(())`. When the wait-for graph refuses the join (ADR-0260),
    /// the call returns `Ok(())` and the command finishes on its worker.
    pub fn load_next(&self) -> VmxResult<()> {
        mutation("TokenPagedComposition::load_next", || self.load_next_now())
    }

    fn load_next_now(&self) -> VmxResult<()> {
        if self.lifecycle.is_terminal() {
            return Ok(());
        }
        if self.lifecycle.is_reentrant_context() {
            self.load_more_command.execute();
            return Ok(());
        }
        match self.load_more_command.execute_and_join() {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    }

    /// Makes loading and refreshing terminally inert and disposes both commands.
    pub fn dispose(&self) {
        mutation_or("TokenPagedComposition::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        let _held = self.held_items();
        self.lifecycle.request_dispose();
        self.natives.release();
        self.load_more_command.dispose();
        self.refresh_command.dispose();
        self.command_change_trigger.dispose();
    }
}

impl<T: Clone + PartialEq + Send + 'static, Token: Clone + Send + Sync + 'static> ReadSource
    for TokenPagedComposition<T, Token>
{
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.natives
            .track_read("TokenPagedComposition", NATIVES, name)
    }
}

impl<T: VmNode, Token: Clone + Send + Sync + 'static> TokenPagedComposition<T, Token> {
    /// Creates a pager that constructs each loaded VM before publishing its reset.
    ///
    /// A construct that fails fails the load or refresh: the VMs this operation
    /// constructed are destructed again, and nothing is committed (spec 21 §6.2,
    /// ADR-0261).
    ///
    /// The token argument is retained for source compatibility and ignored.
    pub fn with_auto_construct_loader<F>(_initial_token: Option<Token>, loader: F) -> Self
    where
        F: Fn(Option<Token>) -> VmxResult<(Vec<T>, Option<Token>)> + Send + Sync + 'static,
    {
        let hub = MessageHub::new();
        let construct: ConstructStep<T> = construct_while_current::<T>;
        Self::build(None, loader, hub, Some(construct))
    }
}

#[cfg(test)]
mod lifecycle_tests {
    use super::{waits, MessageHub, Resource, TokenPagedComposition, TokenPagerLifecycle};
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc, Arc, Mutex,
        },
        thread,
        time::Duration,
    };

    struct ReentrantItem {
        pager: Arc<Mutex<Option<TokenPagedComposition<ReentrantItem, usize>>>>,
    }

    impl Clone for ReentrantItem {
        fn clone(&self) -> Self {
            Self {
                pager: self.pager.clone(),
            }
        }
    }

    impl PartialEq for ReentrantItem {
        fn eq(&self, _other: &Self) -> bool {
            if let Some(pager) = self.pager.lock().expect("item pager").clone() {
                pager.dispose();
            }
            true
        }
    }

    #[test]
    fn nested_commits_keep_foreign_disposers_waiting_for_the_outer_guard() {
        let lifecycle = Arc::new(TokenPagerLifecycle::new(1, MessageHub::new()));
        let outer = lifecycle.begin_commit().expect("outer commit");
        let inner = lifecycle.begin_commit().expect("nested commit");
        drop(inner);

        let (started_tx, started_rx) = mpsc::channel();
        let (finished_tx, finished_rx) = mpsc::channel();
        let first_disposer = {
            let lifecycle = lifecycle.clone();
            let started_tx = started_tx.clone();
            let finished_tx = finished_tx.clone();
            thread::spawn(move || {
                started_tx.send(()).expect("signal start");
                lifecycle.request_dispose();
                finished_tx.send(()).expect("signal finish");
            })
        };
        let second_disposer = {
            let lifecycle = lifecycle.clone();
            thread::spawn(move || {
                started_tx.send(()).expect("signal start");
                lifecycle.request_dispose();
                finished_tx.send(()).expect("signal finish");
            })
        };

        started_rx.recv().expect("disposer started");
        started_rx.recv().expect("second disposer started");
        assert!(finished_rx.recv_timeout(Duration::from_millis(50)).is_err());
        drop(outer);
        finished_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("first disposer finished after outer guard");
        finished_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("second disposer finished after outer guard");
        first_disposer.join().expect("first disposer thread");
        second_disposer.join().expect("second disposer thread");
        assert!(lifecycle.is_terminal());
    }

    /// ADR-0454 — a `restore` or `reset` whose wait for another thread's commit
    /// is refused joins that commit. A disposal waits for both commits, also
    /// when the commit that was joined ends first.
    #[test]
    fn a_disposer_waits_for_a_commit_that_joined_the_active_one() {
        let lifecycle = Arc::new(TokenPagerLifecycle::new(1, MessageHub::new()));
        let owner = lifecycle.begin_commit().expect("active commit");
        let (joined_tx, joined_rx) = mpsc::channel();
        let (end_tx, end_rx) = mpsc::channel::<()>();
        let (disposed_tx, disposed_rx) = mpsc::channel();
        let guest = {
            let lifecycle = lifecycle.clone();
            let owner_thread = thread::current().id();
            thread::spawn(move || {
                // The owner waits for this thread, so a wait for the owner closes a cycle.
                assert!(waits().try_begin_wait_for(
                    Resource::CommandExecution(1),
                    thread::current().id(),
                    owner_thread,
                ));
                assert!(lifecycle.begin_commit().is_none(), "a load is discarded");
                let commit = lifecycle.begin_replacement().expect("joined commit");
                let nested = lifecycle.begin_replacement().expect("nested joined commit");
                assert!(lifecycle.is_reentrant_context());
                waits().end_wait(owner_thread);
                joined_tx.send(()).expect("signal joined");
                end_rx.recv().expect("end the joined commit");
                assert!(commit.is_allowed() && nested.is_allowed());
                drop(nested);
                assert!(!lifecycle.is_disposed());
                drop(commit);
            })
        };
        joined_rx.recv().expect("the guest joined");
        drop(owner);
        let disposer = {
            let lifecycle = lifecycle.clone();
            thread::spawn(move || {
                lifecycle.request_dispose();
                disposed_tx.send(()).expect("signal disposed");
            })
        };
        assert!(disposed_rx.recv_timeout(Duration::from_millis(50)).is_err());
        end_tx.send(()).expect("end the guest");
        disposed_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("the disposal ends after the joined commit");
        guest.join().expect("guest thread");
        disposer.join().expect("disposer thread");
        assert!(lifecycle.is_disposed());
        assert!(lifecycle.begin_replacement().is_none());
    }

    #[test]
    fn reentrant_disposal_cancels_the_active_commit() {
        let lifecycle = Arc::new(TokenPagerLifecycle::new(1, MessageHub::new()));
        let commit = lifecycle.begin_commit().expect("active commit");

        lifecycle.request_dispose();

        assert!(!commit.is_allowed());
        drop(commit);
        assert!(lifecycle.is_terminal());
    }

    #[test]
    fn equality_reentry_cannot_advance_refresh_state_after_disposal() {
        let holder = Arc::new(Mutex::new(None));
        let loaded = ReentrantItem {
            pager: holder.clone(),
        };
        let calls = Arc::new(AtomicUsize::new(0));
        let pages = TokenPagedComposition::with_loader(None, {
            let calls = calls.clone();
            move |_| {
                let call = calls.fetch_add(1, Ordering::SeqCst);
                Ok((vec![loaded.clone()], Some(call + 1)))
            }
        });
        *holder.lock().expect("item holder") = Some(pages.clone());

        pages.load_next().unwrap();
        pages.refresh().unwrap();

        assert_eq!(pages.current_token(), Some(1));
        assert!(pages.has_more());
    }
}

#[cfg(test)]
mod controlled_interleaving_tests {
    use super::*;
    use crate::commands::test_execution::Registration;
    use std::{
        panic::{catch_unwind, AssertUnwindSafe},
        sync::mpsc,
        time::Duration,
    };

    #[test]
    fn token_cross_thread_hub_drainer_allows_reentrant_refresh_and_disposal() {
        let hub = MessageHub::new();
        let recorder = hub.record(64);
        let observation = hub.observe_owner_wait();
        let trace = Arc::new(Mutex::new(Vec::new()));
        let callback_failures = Arc::new(Mutex::new(Vec::new()));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Mutex::new(release_rx);
        let _blocker = hub.subscribe({
            let trace = trace.clone();
            let failures = callback_failures.clone();
            move |message| {
                if matches!(message, Message::Custom { name, .. } if name == "block-drain") {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        lock(&trace).push("blocker entered");
                        entered_tx
                            .send(thread::current().id())
                            .expect("blocker acknowledgment");
                        lock(&release_rx).recv().expect("release blocker");
                    }));
                    if result.is_err() {
                        lock(&failures).push("blocker panicked");
                    }
                }
            }
        });
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let pages = TokenPagedComposition::with_loader_and_hub(
            None,
            {
                let calls = calls.clone();
                move |_| match calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
                    0 => Ok((vec![1], Some(1))),
                    _ => Ok((vec![2], Some(2))),
                }
            },
            hub.clone(),
        );
        let refresh_workers = Registration::new(pages.refresh_command());
        let callback_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (disposed_tx, disposed_rx) = mpsc::channel();
        let nested_hub = MessageHub::new();
        let _nested_subscription = nested_hub.subscribe({
            let pages = pages.clone();
            let count = callback_count.clone();
            let trace = trace.clone();
            let failures = callback_failures.clone();
            move |_| {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                        lock(&trace).push("nested refresh");
                        pages.refresh().unwrap();
                    } else {
                        lock(&trace).push("nested disposal");
                        pages.dispose();
                        lock(&trace).push("disposed");
                        disposed_tx.send(()).expect("disposal acknowledgment");
                    }
                }));
                if result.is_err() {
                    lock(&failures).push("nested callback panicked");
                }
            }
        });
        let _subscription = hub.subscribe({
            let trace = trace.clone();
            let failures = callback_failures.clone();
            move |message| {
                if matches!(message, Message::CollectionChanged(_)) {
                    let result = catch_unwind(AssertUnwindSafe(|| {
                        lock(&trace).push("collection callback");
                        nested_hub.send(Message::Custom {
                            sender_id: 777,
                            sender_name: "nested-test".into(),
                            name: "nested-callback".into(),
                        });
                    }));
                    if result.is_err() {
                        lock(&failures).push("collection callback panicked");
                    }
                }
            }
        });
        let drainer = thread::spawn({
            let hub = hub.clone();
            move || {
                hub.send(Message::Custom {
                    sender_id: 0,
                    sender_name: "test".into(),
                    name: "block-drain".into(),
                })
            }
        });
        let mut loader = None;
        let checks = catch_unwind(AssertUnwindSafe(|| {
            let drainer_id = entered_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("blocker entered");
            loader = Some(thread::spawn({
                let pages = pages.clone();
                move || {
                    pages
                        .load_more_command()
                        .execute_async()
                        .join()
                        .expect("load action panicked")
                }
            }));
            let loading_id = observation
                .entered
                .recv_timeout(Duration::from_secs(2))
                .expect("foreign collection sender entered this hub's owner wait before enqueue");
            lock(&trace).push("foreign owner wait");
            assert_eq!(lock(&pages.lifecycle.state).active_owner, Some(loading_id));
            assert_eq!(hub.test_draining_owner(), Some(drainer_id));
            assert_ne!(loading_id, drainer_id);
            assert_eq!(callback_count.load(std::sync::atomic::Ordering::SeqCst), 0);
            assert!(!recorder
                .messages()
                .iter()
                .any(|message| matches!(message, Message::CollectionChanged(_))));
            // The foreign drainer exits before this sender enqueues. Its later
            // callbacks exercise current-commit-owner reentrancy, not foreign
            // callback delivery merely because the earlier drainer was foreign.
            lock(&trace).push("blocker released");
            release_tx.send(()).expect("release blocked drainer");
            disposed_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("nested disposal completed");
            refresh_workers
                .registered
                .recv_timeout(Duration::from_secs(2))
                .expect("real fire-and-forget refresh handle registered");
        }));
        // Release before joining, including on failed assertions. Production
        // deadlock mutants need a process watchdog: JoinHandle has no timeout.
        let _ = release_tx.send(());
        let mut failures = Vec::new();
        if let Some(loader) = loader {
            match loader.join() {
                Ok(Ok(())) => {}
                Ok(Err(error)) => failures.push(format!("load error: {error:?}")),
                Err(_) => failures.push("load worker panicked".into()),
            }
        }
        if drainer.join().is_err() {
            failures.push("drainer panicked".into());
        }
        let (refresh_count, raw_results, refresh_failures) = refresh_workers.join_all();
        failures.extend(refresh_failures);
        failures.extend(
            lock(&callback_failures)
                .iter()
                .map(|message| (*message).to_string()),
        );
        if let Err(error) = checks {
            eprintln!(
                "cleanup worker/subscriber failures: {failures:?}; raw results: {raw_results:?}"
            );
            std::panic::resume_unwind(error);
        }
        assert!(
            failures.is_empty(),
            "worker/subscriber failures: {failures:?}"
        );
        assert_eq!(raw_results, vec![Ok(())], "raw refresh action result");
        assert_eq!(refresh_count, 1);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(callback_count.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(
            *lock(&trace),
            vec![
                "blocker entered",
                "foreign owner wait",
                "blocker released",
                "collection callback",
                "nested refresh",
                "collection callback",
                "nested disposal",
                "disposed",
            ]
        );
        assert_eq!(pages.items(), vec![2]);
        assert!(!pages.load_more_command().can_execute());
    }
}

/// #1045 — an operation that starts while an earlier one commits either makes
/// that commit stale or starts after it. A refresh or ad hoc load that passed
/// its checks waits for the items lock here, and a load starts meanwhile. The
/// earlier operation then commits nothing, and the load appends to the prefix
/// it fetched for.
#[cfg(test)]
mod operation_start_tests {
    use super::TokenPagedComposition;
    use crate::{ConstructionStatus, VmNode, VmxResult};
    use std::{
        sync::{mpsc, Arc, Condvar, Mutex},
        thread,
        time::Duration,
    };

    const BOUND: Duration = Duration::from_secs(5);

    thread_local! {
        /// A pause that a commit on this thread runs while it holds the
        /// operation gate. It runs after the cursor write, just before the
        /// gate is released.
        static BEFORE_GATE_RELEASE: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(super) fn pause_before_gate_release() {
        let pause = BEFORE_GATE_RELEASE.with(|hook| hook.borrow_mut().take());
        if let Some(mut pause) = pause {
            pause();
        }
    }

    /// Pauses the first comparison after it is armed: it reports `reached`
    /// and waits for `release`. A dropped sender also releases it.
    #[derive(Default)]
    struct EqGate {
        armed: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    }

    impl EqGate {
        fn arm(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
            let (reached, reached_rx) = mpsc::channel();
            let (release, release_rx) = mpsc::channel();
            *self.armed.lock().unwrap() = Some((reached, release_rx));
            (reached_rx, release)
        }

        fn pass(&self) {
            let armed = self.armed.lock().unwrap().take();
            if let Some((reached, release)) = armed {
                reached.send(()).unwrap();
                let _ = release.recv_timeout(BOUND);
            }
        }
    }

    /// A page item whose `PartialEq` passes the shared [`EqGate`].
    #[derive(Clone)]
    struct Item {
        value: i32,
        gate: Arc<EqGate>,
    }

    impl PartialEq for Item {
        fn eq(&self, other: &Self) -> bool {
            self.gate.pass();
            self.value == other.value
        }
    }

    impl VmNode for Item {
        fn id(&self) -> usize {
            self.value as usize
        }
        fn construct(&self) -> VmxResult<()> {
            Ok(())
        }
        fn destruct(&self) -> VmxResult<()> {
            Ok(())
        }
        fn dispose(&self) -> VmxResult<()> {
            Ok(())
        }
        fn status(&self) -> ConstructionStatus {
            ConstructionStatus::Constructed
        }
        fn set_parent_id(&self, _parent_id: Option<usize>) {}
        fn parent_id(&self) -> Option<usize> {
            None
        }
    }

    type Pager = TokenPagedComposition<Item, u32>;

    /// A pager over `None -> first`, `1 -> [101]`, `2 -> [102]`,
    /// `3 -> [103]`, loaded to `[1, 101]` with token `2`. Every loader call is
    /// counted.
    struct Rig {
        pages: Pager,
        first_page: Arc<Mutex<Vec<i32>>>,
        gate: Arc<EqGate>,
        fetches: Arc<(Mutex<usize>, Condvar)>,
    }

    impl Rig {
        fn new(auto_construct: bool) -> Self {
            let first_page = Arc::new(Mutex::new(vec![1]));
            let gate = Arc::new(EqGate::default());
            let fetches = Arc::new((Mutex::new(0usize), Condvar::new()));
            let loader = {
                let (first_page, gate, fetches) =
                    (first_page.clone(), gate.clone(), fetches.clone());
                move |token: Option<u32>| {
                    let (values, next) = match token {
                        None => (first_page.lock().unwrap().clone(), Some(1)),
                        Some(1) => (vec![101], Some(2)),
                        Some(2) => (vec![102], Some(3)),
                        Some(3) => (vec![103], Some(4)),
                        Some(other) => panic!("unexpected token {other}"),
                    };
                    let (count, fetched) = &*fetches;
                    *count.lock().unwrap() += 1;
                    fetched.notify_all();
                    let page = values
                        .into_iter()
                        .map(|value| Item {
                            value,
                            gate: gate.clone(),
                        })
                        .collect();
                    Ok((page, next))
                }
            };
            let pages = if auto_construct {
                TokenPagedComposition::with_auto_construct_loader(None, loader)
            } else {
                TokenPagedComposition::with_loader(None, loader)
            };
            pages.load_next().unwrap();
            pages.load_next().unwrap();
            let rig = Self {
                pages,
                first_page,
                gate,
                fetches,
            };
            assert_eq!(rig.values(), vec![1, 101]);
            assert_eq!(rig.pages.current_token(), Some(2));
            rig
        }

        fn values(&self) -> Vec<i32> {
            self.pages.items().iter().map(|item| item.value).collect()
        }

        fn fetch_count(&self) -> usize {
            *self.fetches.0.lock().unwrap()
        }

        /// Starts `load_next` on another thread and waits, with a bound, until
        /// it has fetched its page.
        fn start_load_and_wait_for_its_fetch(&self) -> thread::JoinHandle<()> {
            let before = self.fetch_count();
            let load = thread::spawn({
                let pages = self.pages.clone();
                move || pages.load_next().unwrap()
            });
            let (count, fetched) = &*self.fetches;
            let (_count, timeout) = fetched
                .wait_timeout_while(count.lock().unwrap(), BOUND, |count| *count == before)
                .unwrap();
            assert!(!timeout.timed_out(), "the load never fetched");
            load
        }
    }

    /// The refresh replaces the first page with `[900]`. It pauses in its
    /// plan comparison while the test takes the items lock, then waits for
    /// that lock to commit. A load starts and fetches for token `2`.
    fn refresh_waiting_for_the_items_lock_is_superseded(auto_construct: bool) {
        let rig = Rig::new(auto_construct);
        *rig.first_page.lock().unwrap() = vec![900];
        let (reached, release) = rig.gate.arm();
        let refresh = thread::spawn({
            let pages = rig.pages.clone();
            move || pages.refresh().unwrap()
        });
        reached
            .recv_timeout(BOUND)
            .expect("the refresh compared its page");
        let items = rig.pages.items.lock().unwrap();
        release.send(()).unwrap();
        // Let the refresh pass its checks and reach the items lock.
        thread::sleep(Duration::from_millis(100));
        let load = rig.start_load_and_wait_for_its_fetch();
        drop(items);
        refresh.join().unwrap();
        load.join().unwrap();

        assert_eq!(rig.values(), vec![1, 101, 102]);
        assert_eq!(rig.pages.current_token(), Some(3));
    }

    #[test]
    fn a_refresh_superseded_while_it_commits_commits_nothing() {
        refresh_waiting_for_the_items_lock_is_superseded(false);
    }

    #[test]
    fn an_auto_construct_refresh_superseded_while_it_commits_commits_nothing() {
        refresh_waiting_for_the_items_lock_is_superseded(true);
    }

    /// The same with an ad hoc `load_more` in place of the refresh. It pauses
    /// in its loader while the test takes the items lock.
    #[test]
    fn an_ad_hoc_load_superseded_while_it_commits_commits_nothing() {
        let rig = Rig::new(false);
        let (reached, reached_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let ad_hoc = thread::spawn({
            let (pages, gate) = (rig.pages.clone(), rig.gate.clone());
            move || {
                pages
                    .load_more(move |token| {
                        assert_eq!(token, Some(2));
                        reached.send(()).unwrap();
                        let _ = release_rx.recv_timeout(BOUND);
                        Ok((vec![Item { value: 555, gate }], Some(9)))
                    })
                    .unwrap();
            }
        });
        reached_rx
            .recv_timeout(BOUND)
            .expect("the ad hoc load fetched");
        let items = rig.pages.items.lock().unwrap();
        release.send(()).unwrap();
        // Let the ad hoc load pass its checks and reach the items lock.
        thread::sleep(Duration::from_millis(100));
        let load = rig.start_load_and_wait_for_its_fetch();
        drop(items);
        ad_hoc.join().unwrap();
        load.join().unwrap();

        assert_eq!(rig.values(), vec![1, 101, 102]);
        assert_eq!(rig.pages.current_token(), Some(3));
    }

    /// A load that starts while a commit holds the operation gate waits for
    /// the commit to write its cursor, then fetches from that cursor. Here an
    /// ad hoc load pauses inside its commit, after it wrote the cursor and
    /// before it releases the gate.
    #[test]
    fn a_load_started_inside_a_commit_waits_for_its_cursor() {
        let rig = Rig::new(false);
        let (inside, inside_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let ad_hoc = thread::spawn({
            let (pages, gate) = (rig.pages.clone(), rig.gate.clone());
            move || {
                BEFORE_GATE_RELEASE.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        inside.send(()).unwrap();
                        let _ = release_rx.recv_timeout(BOUND);
                    }));
                });
                pages
                    .load_more(move |token| {
                        assert_eq!(token, Some(2));
                        Ok((vec![Item { value: 555, gate }], Some(3)))
                    })
                    .unwrap();
            }
        });
        inside_rx
            .recv_timeout(BOUND)
            .expect("the ad hoc load is inside its commit");
        let fetches_before = rig.fetch_count();
        let load = thread::spawn({
            let pages = rig.pages.clone();
            move || pages.load_next().unwrap()
        });
        // Give a start that ignored the gate the time to fetch for token 2.
        thread::sleep(Duration::from_millis(100));
        assert_eq!(
            rig.fetch_count(),
            fetches_before,
            "the load started inside the commit"
        );
        release.send(()).unwrap();
        ad_hoc.join().unwrap();
        load.join().unwrap();

        assert_eq!(rig.values(), vec![1, 101, 555, 103]);
        assert_eq!(rig.pages.current_token(), Some(4));
    }
}
