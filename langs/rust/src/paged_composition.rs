//! Index-based paging over an in-memory composition.
//!
//! Spec: `spec/21-collections.md` §5; ADR-0168, ADR-0208 and ADR-0308.

use super::{
    lock, next_id, Arc, AtomicBool, CompositeVm, Dispatcher, FilteredCompositeVm, Message,
    MessageHub, Mutex, Ordering, Pageable, PropertyChangedMessage, RelayCommand, Subscription,
    ValueSubscription, VmNode, Weak,
};
use crate::clone_locked;
use crate::collections::{store_value, take_value, StoredValue};
use crate::reactive::{mutation_or, Natives, ReadSource};
use crate::VmxResult;

const PAGE_SIZE: &str = "page_size";
const IS_PAGING_ENABLED: &str = "is_paging_enabled";
const PAGE_COUNT: &str = "page_count";
const CURRENT_PAGE_INDEX: &str = "current_page_index";
const ITEMS: &str = "items";
/// The native nodes (R15.1): the published names. `PagedComposition` has no
/// `count` getter.
const NATIVES: &[&str] = &[
    PAGE_SIZE,
    IS_PAGING_ENABLED,
    PAGE_COUNT,
    CURRENT_PAGE_INDEX,
    ITEMS,
];

/// Wraps each item in its own handle. It runs before any lock is taken.
fn store_all<T>(items: Vec<T>) -> Vec<StoredValue<T>> {
    items.into_iter().map(store_value).collect()
}

struct PagerState<T> {
    /// Each item behind its own handle. A read copies the handles of its page
    /// under the state lock and clones the items after that lock is released
    /// (#1925).
    source: Vec<StoredValue<T>>,
    page_size: usize,
    current_page_index: usize,
    /// Counts the source replacements, so a stale copy never overwrites a
    /// newer one.
    source_generation: u64,
}

impl<T> PagerState<T> {
    /// Pass-through mode (`page_size == 0`) always has exactly one page,
    /// even for an empty source (spec/21 §5.3). When paging is enabled, an
    /// empty source has zero pages (§5.4).
    fn page_count(&self) -> usize {
        if self.page_size == 0 {
            1
        } else {
            self.source.len().div_ceil(self.page_size)
        }
    }

    fn max_index(&self) -> usize {
        self.page_count().saturating_sub(1)
    }

    /// Clamps the current page to the available range and reports whether
    /// it moved.
    fn clamp(&mut self) -> bool {
        let clamped = self.current_page_index.min(self.max_index());
        let moved = clamped != self.current_page_index;
        self.current_page_index = clamped;
        moved
    }

    /// Moves to `index` and reports whether the index changed.
    fn move_to(&mut self, index: usize) -> bool {
        let index = index.min(self.max_index());
        let moved = index != self.current_page_index;
        self.current_page_index = index;
        moved
    }
}

/// The four page commands, each built on its first read (ADR-0159, ADR-0308).
/// The cache lives beside the core, not inside it, so a cached command's
/// closures never keep the cache alive.
#[derive(Default)]
struct PageCommands {
    move_to_first: Option<RelayCommand>,
    move_to_previous: Option<RelayCommand>,
    move_to_next: Option<RelayCommand>,
    move_to_last: Option<RelayCommand>,
}

struct PagerCore<T> {
    state: Mutex<PagerState<T>>,
    hub: MessageHub,
    /// Receives only the `current_page_index` and `page_count` notifications.
    /// The page commands use it as their trigger, so the caller's hub never
    /// reaches them (ADR-0308).
    page_changes: MessageHub,
    id: usize,
    disposed: AtomicBool,
    natives: Natives,
}

impl<T> PagerCore<T> {
    /// Publishes each name as a `PropertyChangedMessage`, unless the pager
    /// is disposed. No lock is held. The names commit first, as one write
    /// (R15.2).
    fn publish(&self, names: &[&'static str]) {
        self.natives.publish(names, || self.send(names));
    }

    fn send(&self, names: &[&'static str]) {
        for name in names {
            if self.disposed.load(Ordering::Acquire) {
                return;
            }
            let change = PropertyChangedMessage {
                sender_id: self.id,
                sender_name: "PagedComposition".into(),
                property_name: (*name).to_string().into(),
            };
            let feeds_commands = *name == CURRENT_PAGE_INDEX || *name == PAGE_COUNT;
            self.hub.send(Message::PropertyChanged(change.clone()));
            if feeds_commands && !self.disposed.load(Ordering::Acquire) {
                self.page_changes.send(Message::PropertyChanged(change));
            }
        }
    }

    /// Publishes a source change: `page_count`, then `current_page_index`
    /// when the index clamped, then `items` (spec/21 §5.2).
    fn publish_source_change(&self, clamped: bool) {
        if clamped {
            self.publish(&[PAGE_COUNT, CURRENT_PAGE_INDEX, ITEMS]);
        } else {
            self.publish(&[PAGE_COUNT, ITEMS]);
        }
    }

    /// Replaces the stored copy, clamps the index, and publishes the change.
    /// The old items drop after the lock is released.
    fn replace_source(&self, source: Vec<T>) {
        let source = store_all(source);
        let (previous, clamped) = {
            let mut state = lock(&self.state);
            if self.disposed.load(Ordering::Acquire) {
                return;
            }
            state.source_generation = state.source_generation.wrapping_add(1);
            let previous = std::mem::replace(&mut state.source, source);
            (previous, state.clamp())
        };
        drop(previous);
        self.publish_source_change(clamped);
    }

    /// Moves the current page and publishes `current_page_index` and
    /// `items` when it changed.
    fn navigate(&self, target: impl FnOnce(&PagerState<T>) -> usize) {
        let moved = {
            let mut state = lock(&self.state);
            if self.disposed.load(Ordering::Acquire) {
                return;
            }
            let index = target(&state);
            state.move_to(index)
        };
        if moved {
            self.publish(&[CURRENT_PAGE_INDEX, ITEMS]);
        }
    }

    /// Moves to the first page. The public method and its command share it.
    fn move_to_first(&self) {
        self.navigate(|_| 0);
    }

    /// Moves to the previous page, staying at the first page.
    fn move_to_previous(&self) {
        self.navigate(|state| state.current_page_index.saturating_sub(1));
    }

    /// Moves to the next page, staying at the last page.
    fn move_to_next(&self) {
        self.navigate(|state| state.current_page_index.saturating_add(1));
    }

    /// Moves to the last page, staying at zero for an empty source.
    fn move_to_last(&self) {
        self.navigate(PagerState::max_index);
    }

    /// Copies the handles of the current page under the state lock. The
    /// caller clones the items with no lock held.
    fn page_handles(&self) -> Vec<StoredValue<T>> {
        let state = lock(&self.state);
        if state.page_size == 0 {
            return state.source.clone();
        }
        let start = state.current_page_index * state.page_size;
        state
            .source
            .iter()
            .skip(start)
            .take(state.page_size)
            .cloned()
            .collect()
    }
}

/// A mutable in-memory collection exposed as fixed-size indexed pages.
///
/// The pager pages a stored copy of its source (ADR-0168). The current page
/// is clamped whenever the source or page size changes. A page size of zero
/// is the pass-through mode and exposes the complete source as one page.
///
/// Each change publishes `PropertyChangedMessage`s on [`hub`](Self::hub)
/// with the snake_case names `page_size`, `is_paging_enabled`, `page_count`,
/// `current_page_index` and `items`. A call that changes nothing publishes
/// nothing. A pager made with [`from_composite`](Self::from_composite)
/// replaces its copy with the composite's children after each composite
/// collection change. A pager made with [`from_filtered`](Self::from_filtered)
/// replaces its copy with the view's visible items after each of its
/// [`visible_changed`](FilteredCompositeVm::visible_changed) sends. After
/// [`dispose`](Self::dispose), the pager stops following its source, and its
/// paging and source calls change nothing and publish nothing (spec/21 §5.5
/// and §5.6, ADR-0208, ADR-0254, ADR-0305).
///
/// The `move_to_*_page_command` methods return relay commands that move the
/// pager and follow `current_page_index` and `page_count` (ADR-0308).
#[derive(Clone)]
pub struct PagedComposition<T: Clone + Send + 'static> {
    core: Arc<PagerCore<T>>,
    source_subscription: Arc<Mutex<Option<Subscription>>>,
    view_subscription: Arc<Mutex<Option<ValueSubscription>>>,
    commands: Arc<Mutex<PageCommands>>,
}

impl<T: Clone + Send + 'static> PagedComposition<T> {
    /// Creates a composition positioned at the first page, with a private
    /// message hub.
    pub fn new(source: Vec<T>, page_size: usize) -> Self {
        Self::with_hub(source, page_size, MessageHub::new())
    }

    /// Creates a composition positioned at the first page that publishes its
    /// property changes to `hub`.
    pub fn with_hub(source: Vec<T>, page_size: usize, hub: MessageHub) -> Self {
        Self {
            core: Arc::new(PagerCore {
                state: Mutex::new(PagerState {
                    source: store_all(source),
                    page_size,
                    current_page_index: 0,
                    source_generation: 0,
                }),
                hub,
                page_changes: MessageHub::new(),
                id: next_id(),
                disposed: AtomicBool::new(false),
                natives: Natives::default(),
            }),
            source_subscription: Arc::new(Mutex::new(None)),
            view_subscription: Arc::new(Mutex::new(None)),
            commands: Arc::new(Mutex::new(PageCommands::default())),
        }
    }

    /// Returns the identity that this pager's messages carry.
    pub fn id(&self) -> usize {
        self.core.id
    }

    /// Returns the hub that receives this pager's property changes.
    pub fn hub(&self) -> MessageHub {
        self.core.hub.clone()
    }

    /// Stops following a composite or filtered source and stops all
    /// publication. After the call, paging and source calls change no state
    /// and publish nothing, and reads keep the last values (spec/21 §5.6,
    /// ADR-0214, ADR-0254). It also disposes the page commands that were
    /// read, so each one is inert. Repeated calls are inert.
    pub fn dispose(&self) {
        mutation_or("PagedComposition::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        {
            // Set under the state lock, so a mutator that takes the lock after
            // this call returns sees the flag, and one that held it finished
            // its change before this call returned.
            let _state = lock(&self.core.state);
            self.core.disposed.store(true, Ordering::Release);
        }
        self.core.natives.release();
        let subscription = lock(&self.source_subscription).take();
        drop(subscription);
        let view_subscription = lock(&self.view_subscription).take();
        drop(view_subscription);
        // The flag is set before the cache is read, so a command read after
        // this point is built inert. The cache stays, so a later read returns
        // the same inert command.
        let commands = {
            let commands = lock(&self.commands);
            [
                commands.move_to_first.clone(),
                commands.move_to_previous.clone(),
                commands.move_to_next.clone(),
                commands.move_to_last.clone(),
            ]
        };
        for command in commands.into_iter().flatten() {
            command.dispose();
        }
        self.core.page_changes.dispose();
    }

    /// Returns the maximum number of items exposed by a page.
    pub fn page_size(&self) -> usize {
        self.core.natives.track(PAGE_SIZE);
        lock(&self.core.state).page_size
    }

    /// Changes the page size and clamps the current page to the new range.
    ///
    /// A new value publishes `page_size`, `is_paging_enabled`, `page_count`,
    /// `current_page_index` and `items`. The same value publishes nothing.
    pub fn set_page_size(&self, page_size: usize) {
        mutation_or("PagedComposition::set_page_size", (), || {
            {
                let mut state = lock(&self.core.state);
                if self.core.disposed.load(Ordering::Acquire) || state.page_size == page_size {
                    return;
                }
                state.page_size = page_size;
                state.clamp();
            }
            self.core.publish(NATIVES);
        });
    }

    /// Replaces the complete source and clamps the current page.
    pub fn set_source(&self, source: Vec<T>) {
        mutation_or("PagedComposition::set_source", (), || {
            self.core.replace_source(source);
        });
    }

    /// Appends an item to the source.
    pub fn push(&self, item: T) {
        mutation_or("PagedComposition::push", (), || {
            let item = store_value(item);
            let clamped = {
                let mut state = lock(&self.core.state);
                if self.core.disposed.load(Ordering::Acquire) {
                    return;
                }
                state.source.push(item);
                state.clamp()
            };
            self.core.publish_source_change(clamped);
        });
    }

    /// Removes and returns the item at `index`, or returns `None` when absent.
    ///
    /// A removal clamps the current page and publishes the source change. A
    /// missing index changes and publishes nothing. After `dispose`, the call
    /// removes nothing and returns `None`. The item leaves the source under the
    /// pager lock, and the change is published before the value is taken.
    ///
    /// The value is taken with no pager lock held. When a page read still holds
    /// the item, the value is copied with `T::clone` while the item's own lock is
    /// held. That copy runs after the publication, so a panic from it reaches the
    /// caller after the removal is published. A removal waits for a clone of the
    /// item that is still running, and it waits for no other item. A `Clone` of
    /// the removed item that calls [`current_page`](Self::current_page) on this
    /// pager returns, because the item has left the source and the page read
    /// does not copy it. The removal then returns after that clone. A `Clone`
    /// that removes its own item while a page read holds it deadlocks, because
    /// the removal copies the item under the item lock that the clone already
    /// holds. That deadlock claim is derived from the code and was not probed.
    /// The wait is the cost of keeping `Send` and `Sync` for a `Send`-only item,
    /// which needs one lock per item (#1925).
    pub fn remove_at(&self, index: usize) -> Option<T> {
        let removed = mutation_or("PagedComposition::remove_at", None, || {
            let (removed, clamped) = {
                let mut state = lock(&self.core.state);
                if self.core.disposed.load(Ordering::Acquire) || index >= state.source.len() {
                    return None;
                }
                let removed = state.source.remove(index);
                (removed, state.clamp())
            };
            self.core.publish_source_change(clamped);
            Some(removed)
        });
        removed.map(take_value)
    }

    /// Returns the number of available pages.
    ///
    /// Pass-through mode (`page_size == 0`) always has exactly one page, even for
    /// an empty source (spec/21-collections.md §5.3). When paging is enabled an
    /// empty source has zero pages (§5.4).
    pub fn page_count(&self) -> usize {
        self.core.natives.track(PAGE_COUNT);
        lock(&self.core.state).page_count()
    }

    /// Returns the zero-based index of the current page.
    pub fn current_page_index(&self) -> usize {
        self.core.natives.track(CURRENT_PAGE_INDEX);
        lock(&self.core.state).current_page_index
    }

    /// Selects a page index, clamped to the available range.
    pub fn set_current_page_index(&self, index: usize) {
        mutation_or("PagedComposition::set_current_page_index", (), || {
            self.core.navigate(|_| index);
        });
    }

    /// Reports whether finite paging is enabled.
    pub fn is_paging_enabled(&self) -> bool {
        self.core.natives.track(IS_PAGING_ENABLED);
        lock(&self.core.state).page_size > 0
    }

    /// Returns a snapshot of the items in the current page.
    ///
    /// The items are cloned after the pager lock is released, so an item's
    /// `Clone` does not run under the pager lock. Each item's own lock is held
    /// while that item is cloned, which gives two limits:
    ///
    /// - A `Clone` must not read the page that holds its own item, and it must
    ///   not remove its own item (see [`remove_at`](Self::remove_at)). On the
    ///   same thread, either call waits for the item lock that the clone already
    ///   holds, and it does not return.
    /// - A `Clone` of an item can delay a [`remove_at`](Self::remove_at) of that
    ///   same item on another thread until the clone returns. A removal of a
    ///   different item does not wait for it. The wait is the cost of keeping
    ///   `Send` and `Sync` for a `Send`-only item, which needs one lock per item
    ///   (#1925).
    pub fn current_page(&self) -> Vec<T> {
        self.core.natives.track(ITEMS);
        let handles = self.core.page_handles();
        handles.iter().map(|handle| clone_locked(handle)).collect()
    }

    /// Advances one page, remaining at the final page when already there.
    pub fn next_page(&self) {
        mutation_or("PagedComposition::next_page", (), || {
            self.core.move_to_next();
        });
    }

    /// Moves back one page, remaining at the first page when already there.
    pub fn previous_page(&self) {
        mutation_or("PagedComposition::previous_page", (), || {
            self.core.move_to_previous();
        });
    }

    /// Moves to the first page, remaining there when already at the bound.
    pub fn move_to_first_page(&self) {
        mutation_or("PagedComposition::move_to_first_page", (), || {
            self.core.move_to_first();
        });
    }

    /// Moves to the previous page, remaining there when already at the bound.
    pub fn move_to_previous_page(&self) {
        mutation_or("PagedComposition::move_to_previous_page", (), || {
            self.core.move_to_previous();
        });
    }

    /// Moves to the next page, remaining there when already at the bound.
    pub fn move_to_next_page(&self) {
        mutation_or("PagedComposition::move_to_next_page", (), || {
            self.core.move_to_next();
        });
    }

    /// Moves to the last page, remaining at zero for an empty source.
    pub fn move_to_last_page(&self) {
        mutation_or("PagedComposition::move_to_last_page", (), || {
            self.core.move_to_last();
        });
    }

    /// Returns the command that moves to the first page when
    /// `current_page_index > 0`.
    ///
    /// Every call returns a clone of the same command, built on the first
    /// read. Its eligibility follows each `current_page_index` and
    /// `page_count` change. The pager owns the command:
    /// [`dispose`](Self::dispose) disposes it, and callers must not (ADR-0308).
    pub fn move_to_first_page_command(&self) -> RelayCommand {
        self.page_command(
            |commands| &mut commands.move_to_first,
            |state| state.current_page_index > 0,
            PagerCore::move_to_first,
        )
    }

    /// Returns the command that moves to the previous page when
    /// `current_page_index > 0`. It follows the same caching and disposal
    /// rules as [`move_to_first_page_command`](Self::move_to_first_page_command).
    pub fn move_to_previous_page_command(&self) -> RelayCommand {
        self.page_command(
            |commands| &mut commands.move_to_previous,
            |state| state.current_page_index > 0,
            PagerCore::move_to_previous,
        )
    }

    /// Returns the command that moves to the next page when
    /// `current_page_index < page_count - 1`. It follows the same caching and
    /// disposal rules as
    /// [`move_to_first_page_command`](Self::move_to_first_page_command).
    pub fn move_to_next_page_command(&self) -> RelayCommand {
        self.page_command(
            |commands| &mut commands.move_to_next,
            |state| state.current_page_index.saturating_add(1) < state.page_count(),
            PagerCore::move_to_next,
        )
    }

    /// Returns the command that moves to the last page when
    /// `current_page_index < page_count - 1`. It follows the same caching and
    /// disposal rules as
    /// [`move_to_first_page_command`](Self::move_to_first_page_command).
    pub fn move_to_last_page_command(&self) -> RelayCommand {
        self.page_command(
            |commands| &mut commands.move_to_last,
            |state| state.current_page_index.saturating_add(1) < state.page_count(),
            PagerCore::move_to_last,
        )
    }

    /// Builds the command in `slot` on its first read. The cache lock orders
    /// the build against [`dispose`](Self::dispose), which sets the flag before
    /// it reads the cache. A command built after that is disposed at once, and
    /// one built before is in the cache when `dispose` reads it.
    fn page_command(
        &self,
        slot: fn(&mut PageCommands) -> &mut Option<RelayCommand>,
        predicate: fn(&PagerState<T>) -> bool,
        task: fn(&PagerCore<T>),
    ) -> RelayCommand {
        let mut commands = lock(&self.commands);
        let slot = slot(&mut commands);
        if let Some(command) = slot {
            return command.clone();
        }
        let disposed = self.core.disposed.load(Ordering::Acquire);
        let predicate_core = Arc::clone(&self.core);
        let task_core = Arc::clone(&self.core);
        // A library command: its predicate runs untracked (R10.10).
        let mut builder = RelayCommand::builder()
            .shared_action(move || task(&task_core))
            .can_execute(move || predicate(&lock(&predicate_core.state)))
            .untracked_predicate();
        if !disposed {
            builder = builder.trigger(self.core.page_changes.clone());
        }
        let command = builder.build();
        if disposed {
            // The getter may run inside an evaluation frame (R5.7).
            command.dispose_now();
        }
        *slot = Some(command.clone());
        command
    }
}

impl<T: VmNode> PagedComposition<T> {
    /// Creates a composition over the children of `source`, with a private
    /// message hub.
    ///
    /// The pager pages a copy of the children. After each local collection
    /// change of `source` it replaces the copy with the current children and
    /// publishes the source change (spec/21 §5.5). The pager does not keep
    /// `source` alive.
    pub fn from_composite<D: Dispatcher>(source: &CompositeVm<T, D>, page_size: usize) -> Self {
        Self::from_composite_with_hub(source, page_size, MessageHub::new())
    }

    /// Creates a composition over the children of `source` that publishes
    /// its property changes to `hub` (see
    /// [`from_composite`](Self::from_composite)).
    pub fn from_composite_with_hub<D: Dispatcher>(
        source: &CompositeVm<T, D>,
        page_size: usize,
        hub: MessageHub,
    ) -> Self {
        let pager = Self::with_hub(source.items(), page_size, hub);
        let core: Weak<PagerCore<T>> = Arc::downgrade(&pager.core);
        let children = source.children_reader();
        let subscription = source.collection_changed().subscribe(move |_| {
            if let Some(core) = core.upgrade() {
                if !core.disposed.load(Ordering::Acquire) {
                    core.replace_source(children());
                }
            }
        });
        *lock(&pager.source_subscription) = Some(subscription);
        // A change between the first read and the subscription is read here,
        // before any caller can observe the pager. A change after the
        // subscription runs the callback, which reads the children after the
        // change. If a callback replaced the copy after this read began, its
        // copy is kept, so an older read never overwrites it.
        let generation = lock(&pager.core.state).source_generation;
        pager.install_initial_copy(generation, source.children_reader()());
        pager
    }

    /// Creates a composition over the visible items of `view`, with a private
    /// message hub.
    ///
    /// The pager pages a copy of `view.visible()`. After each send of the
    /// view's [`visible_changed`](FilteredCompositeVm::visible_changed) stream
    /// it replaces the copy with the current visible items and publishes the
    /// source change (spec/21 §5.5, ADR-0305). The pager never reads or
    /// changes the current item of the view or of the source composite. After
    /// the view is disposed, the pager keeps its last visible items. The pager
    /// does not keep `view` alive.
    pub fn from_filtered<D: Dispatcher>(
        view: &FilteredCompositeVm<T, D>,
        page_size: usize,
    ) -> Self {
        Self::from_filtered_with_hub(view, page_size, MessageHub::new())
    }

    /// Creates a composition over the visible items of `view` that publishes
    /// its property changes to `hub` (see
    /// [`from_filtered`](Self::from_filtered)).
    pub fn from_filtered_with_hub<D: Dispatcher>(
        view: &FilteredCompositeVm<T, D>,
        page_size: usize,
        hub: MessageHub,
    ) -> Self {
        let pager = Self::with_hub(view.visible(), page_size, hub);
        let core: Weak<PagerCore<T>> = Arc::downgrade(&pager.core);
        let read = view.visible_reader();
        let subscription = view.visible_changed().subscribe(move |()| {
            if let Some(core) = core.upgrade() {
                if !core.disposed.load(Ordering::Acquire) {
                    // The view is read before the pager lock is taken.
                    if let Some(items) = read() {
                        core.replace_source(items);
                    }
                }
            }
        });
        *lock(&pager.view_subscription) = Some(subscription);
        // The same re-read as from_composite_with_hub, for the visible items.
        let generation = lock(&pager.core.state).source_generation;
        pager.install_initial_copy(generation, view.visible());
        pager
    }

    /// Installs `items` as the stored copy and clamps the current page, unless
    /// a replacement landed after `generation` was read. An older read never
    /// overwrites a newer copy.
    fn install_initial_copy(&self, generation: u64, items: Vec<T>) {
        let current = store_all(items);
        let previous = {
            let mut state = lock(&self.core.state);
            if state.source_generation == generation {
                let previous = std::mem::replace(&mut state.source, current);
                state.clamp();
                previous
            } else {
                current
            }
        };
        drop(previous);
    }
}

impl<T: Clone + Send + 'static> ReadSource for PagedComposition<T> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.core
            .natives
            .track_read("PagedComposition", NATIVES, name)
    }
}

impl<T: Clone + Send + 'static> Pageable for PagedComposition<T> {
    fn page_size(&self) -> usize {
        PagedComposition::page_size(self)
    }

    fn set_page_size(&self, page_size: usize) {
        PagedComposition::set_page_size(self, page_size);
    }

    fn current_page_index(&self) -> usize {
        PagedComposition::current_page_index(self)
    }

    fn set_current_page_index(&self, index: usize) {
        PagedComposition::set_current_page_index(self, index);
    }

    fn page_count(&self) -> usize {
        PagedComposition::page_count(self)
    }

    fn is_paging_enabled(&self) -> bool {
        PagedComposition::is_paging_enabled(self)
    }

    fn move_to_first_page(&self) {
        PagedComposition::move_to_first_page(self);
    }

    fn move_to_previous_page(&self) {
        PagedComposition::move_to_previous_page(self);
    }

    fn move_to_next_page(&self) {
        PagedComposition::move_to_next_page(self);
    }

    fn move_to_last_page(&self) {
        PagedComposition::move_to_last_page(self);
    }
}
