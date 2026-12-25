//! Messages and the message hub.
//!
//! Spec: `spec/03-messages.md`.

use std::borrow::Cow;

use super::{
    catch_unwind, thread, Arc, AssertUnwindSafe, AtomicBool, AtomicUsize, BTreeMap, Condvar,
    HashMap, HashSet, Mutex, MutexGuard, Ordering, ThreadId, VecDeque, Weak,
};
use crate::lifecycle::ConstructionStatus;
#[cfg(test)]
use crate::sync_support::wait_observation;
use crate::sync_support::{lock, wait_for_owner};
use crate::wait_for_graph::{waits, Resource};

thread_local! {
    static MESSAGE_HUB_DELIVERY_SENDERS: std::cell::RefCell<Vec<(usize, usize)>> = const { std::cell::RefCell::new(Vec::new()) };
}

struct MessageHubDeliveryGuard;

impl MessageHubDeliveryGuard {
    fn enter(hub_id: usize, sender_id: usize) -> Self {
        MESSAGE_HUB_DELIVERY_SENDERS.with(|senders| {
            senders.borrow_mut().push((hub_id, sender_id));
        });
        Self
    }
}

impl Drop for MessageHubDeliveryGuard {
    fn drop(&mut self) {
        MESSAGE_HUB_DELIVERY_SENDERS.with(|senders| {
            senders.borrow_mut().pop();
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Mutation kinds carried by collection-change messages.
pub enum CollectionChangeAction {
    /// An item was added.
    Add,
    /// An item was removed.
    Remove,
    /// An item was replaced.
    Replace,
    /// An item moved between indices.
    Move,
    /// The collection projection was reset.
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Describes an observable collection mutation.
pub struct CollectionChangedMessage {
    /// Identity of the publishing owner.
    pub sender_id: usize,
    /// Human-readable identity of the publishing owner. A `CompositeVm` or
    /// `GroupVm` message carries the container's `name()`. A plain collection
    /// or dictionary message carries its type name (ADR-0194).
    pub sender_name: Arc<str>,
    /// Logical collection property name.
    pub property_name: Cow<'static, str>,
    /// Kind of mutation.
    pub action: CollectionChangeAction,
    /// Previous index when relevant to the mutation.
    pub old_index: Option<usize>,
    /// New index when relevant to the mutation.
    pub new_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Describes a named property change.
pub struct PropertyChangedMessage {
    /// Identity of the publishing owner.
    pub sender_id: usize,
    /// Human-readable identity of the publishing owner.
    pub sender_name: Arc<str>,
    /// Flavor-idiomatic property name.
    pub property_name: Cow<'static, str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Describes a lifecycle-status change.
pub struct ConstructionStatusChangedMessage {
    /// Identity of the publishing view model.
    pub sender_id: usize,
    /// Human-readable identity of the publishing view model.
    pub sender_name: Arc<str>,
    /// Newly observable lifecycle status.
    pub status: ConstructionStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Kind of mutation described by [`TreeStructureChangedMessage`].
pub enum TreeStructureChange {
    /// A previously detached child was appended.
    Added,
    /// An existing child was removed.
    Removed,
    /// A child moved atomically from another parent.
    Reparented,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Announces a structural change in a view-model tree.
pub struct TreeStructureChangedMessage {
    /// Identity of the publishing tree node.
    pub sender_id: usize,
    /// Human-readable identity of the publishing tree node.
    pub sender_name: Arc<str>,
    /// Kind of structural mutation.
    pub change: TreeStructureChange,
    /// Identity of the child that was added, removed, or reparented.
    pub affected_id: usize,
    /// Child index for add/remove, or `-1` when reparenting.
    pub index: isize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Announces that a form reverted to its saved snapshot.
pub struct FormRevertedMessage {
    /// Identity of the publishing form.
    pub sender_id: usize,
    /// Human-readable identity of the publishing form.
    pub sender_name: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Language-neutral messages published through [`MessageHub`].
pub enum Message {
    /// A named property changed.
    PropertyChanged(PropertyChangedMessage),
    /// A lifecycle status changed.
    ConstructionStatusChanged(ConstructionStatusChangedMessage),
    /// A collection membership or order changed.
    CollectionChanged(CollectionChangedMessage),
    /// A tree's structure changed.
    TreeStructureChanged(TreeStructureChangedMessage),
    /// A form reverted its model.
    FormReverted(FormRevertedMessage),
    /// An application-defined named message.
    Custom {
        /// Identity of the publishing owner.
        sender_id: usize,
        /// Human-readable identity of the publishing owner.
        sender_name: Arc<str>,
        /// Application-defined message name.
        name: String,
    },
}

impl Message {
    /// Returns the identity of the message sender.
    pub fn sender_id(&self) -> usize {
        match self {
            Self::PropertyChanged(message) => message.sender_id,
            Self::ConstructionStatusChanged(message) => message.sender_id,
            Self::CollectionChanged(message) => message.sender_id,
            Self::TreeStructureChanged(message) => message.sender_id,
            Self::FormReverted(message) => message.sender_id,
            Self::Custom { sender_id, .. } => *sender_id,
        }
    }

    /// Returns the human-readable identity of the message sender.
    pub fn sender_name(&self) -> &str {
        match self {
            Self::PropertyChanged(message) => &message.sender_name,
            Self::ConstructionStatusChanged(message) => &message.sender_name,
            Self::CollectionChanged(message) => &message.sender_name,
            Self::TreeStructureChanged(message) => &message.sender_name,
            Self::FormReverted(message) => &message.sender_name,
            Self::Custom { sender_name, .. } => sender_name,
        }
    }

    fn type_name(&self) -> &'static str {
        match self {
            Self::PropertyChanged(_) => "PropertyChangedMessage",
            Self::ConstructionStatusChanged(_) => "ConstructionStatusChangedMessage",
            Self::CollectionChanged(_) => "CollectionChangedMessage",
            Self::TreeStructureChanged(_) => "TreeStructureChangedMessage",
            Self::FormReverted(_) => "FormRevertedMessage",
            Self::Custom { .. } => "CustomMessage",
        }
    }
}

/// One hub subscriber: its handler and the flag that admits it to delivery.
///
/// The flag is cleared, under the hub's state lock, on every path that
/// removes the subscriber from the hub, so a drain that copied the subscriber
/// list skips a subscriber detached earlier in the same delivery with one
/// atomic load instead of a lock and lookup per handler (#766).
struct SubscriberSlot<F> {
    active: AtomicBool,
    handler: F,
}

trait HubSubscriber: Send + Sync {
    /// Runs the handler unless the subscriber was removed from the hub.
    fn deliver(&self, message: &Message);

    /// Callers hold the hub's state lock.
    fn deactivate(&self);

    fn is_active(&self) -> bool;
}

impl<F> HubSubscriber for SubscriberSlot<F>
where
    F: Fn(&Message) + Send + Sync,
{
    fn deliver(&self, message: &Message) {
        if self.active.load(Ordering::Acquire) {
            (self.handler)(message);
        }
    }

    fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

type Subscriber = Arc<dyn HubSubscriber + 'static>;

/// The keyed subscribers of each sender identity, by subscription id (spec/03
/// §3.7). A keyed subscriber is in this map and in no other.
type KeyedSubscribers = HashMap<usize, BTreeMap<usize, Subscriber>>;

fn subscriber<F>(handler: F) -> Subscriber
where
    F: Fn(&Message) + Send + Sync + 'static,
{
    Arc::new(SubscriberSlot {
        active: AtomicBool::new(true),
        handler,
    })
}

/// The placeholder that a drain puts in its snapshot where a detached handler
/// was, once that handler's turn is over, so the handler drops at that point.
fn inert_subscriber() -> Subscriber {
    Arc::new(SubscriberSlot {
        active: AtomicBool::new(false),
        handler: |_: &Message| {},
    })
}

/// Delivers `message` to one snapshot of subscribers, in order, inside the
/// delivery guard of the message's sender. A subscriber that raises stays
/// attached, and the rest still run. A subscriber detached during its own turn
/// is skipped by `deliver`. A turn that detaches any subscriber of the hub
/// replaces the inactive slots up to and including its own with inert
/// subscribers, when the snapshot is not shared. So a handler detached by its
/// own turn or by a later one drops before the next subscriber runs, and a
/// subscription it owns is skipped for that message (#766, #2738). A shared
/// snapshot keeps the handler until the snapshot drops.
fn deliver_snapshot(
    hub_id: usize,
    mut subscribers: Arc<[Subscriber]>,
    message: &Message,
    detached: &AtomicUsize,
) {
    let sender_id = message.sender_id();
    let mut delivery = Some(MessageHubDeliveryGuard::enter(hub_id, sender_id));
    for index in 0..subscribers.len() {
        let before = detached.load(Ordering::Acquire);
        let _ = catch_unwind(AssertUnwindSafe(|| subscribers[index].deliver(message)));
        if !subscribers[index].is_active() || detached.load(Ordering::Acquire) != before {
            drop(delivery.take());
            if let Some(slots) = Arc::get_mut(&mut subscribers) {
                for slot in &mut slots[..=index] {
                    if !slot.is_active() {
                        *slot = inert_subscriber();
                    }
                }
            }
            delivery = Some(MessageHubDeliveryGuard::enter(hub_id, sender_id));
        }
    }
    drop(delivery);
}

type MessageHubCompletion = Arc<dyn Fn() + Send + Sync + 'static>;

/// A subscribe-only view of a [`MessageHub`] that a type owns.
///
/// Getters of private change channels return this handle, so a caller can
/// observe or record the channel but cannot send on it or dispose it (#1846,
/// ADR-0399). A `hub()` getter is different: it returns the shared
/// application hub as a [`MessageHub`]. A [`MessageHub`] converts into this
/// handle with [`From`], so an input that takes `impl Into<MessageStream>`
/// accepts either.
///
/// A returned handle has no `send`:
///
/// ```compile_fail
/// use vmx::{Message, RelayCommand};
///
/// RelayCommand::new(|| {}).can_execute_changed().send(Message::Custom {
///     sender_id: 0,
///     sender_name: "caller".into(),
///     name: "forged".into(),
/// });
/// ```
///
/// and no `dispose`:
///
/// ```compile_fail
/// use vmx::RelayCommand;
///
/// RelayCommand::new(|| {}).can_execute_changed().dispose();
/// ```
///
/// Another command's eligibility channel can still drive a trigger:
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::RelayCommand;
///
/// let source = RelayCommand::new(|| {});
/// let dependent = RelayCommand::builder()
///     .action(|| {})
///     .trigger(source.can_execute_changed())
///     .build();
/// let seen = Arc::new(Mutex::new(0));
/// let sink = Arc::clone(&seen);
/// let _subscription = dependent
///     .can_execute_changed()
///     .subscribe(move |_| *sink.lock().unwrap() += 1);
///
/// source.raise_can_execute_changed();
/// assert_eq!(*seen.lock().unwrap(), 1);
/// ```
#[derive(Clone)]
pub struct MessageStream {
    hub: MessageHub,
}

impl MessageStream {
    /// Subscribes to messages published after this call.
    pub fn subscribe<F>(&self, handler: F) -> Subscription
    where
        F: Fn(&Message) + Send + Sync + 'static,
    {
        self.hub.subscribe(handler)
    }

    /// Subscribes and receives one callback when the owner disposes the channel.
    pub fn subscribe_with_completion<F, C>(&self, handler: F, completion: C) -> Subscription
    where
        F: Fn(&Message) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        self.hub.subscribe_with_completion(handler, completion)
    }

    /// Attaches a bounded recorder to the channel (ADR-0141).
    pub fn record(&self, capacity: usize) -> MessageRecorder {
        self.hub.record(capacity)
    }

    pub(crate) fn hub(&self) -> &MessageHub {
        &self.hub
    }
}

impl From<MessageHub> for MessageStream {
    fn from(hub: MessageHub) -> Self {
        Self { hub }
    }
}

#[derive(Clone, Default)]
/// A hot synchronous message stream with FIFO, batching, and resilient delivery.
///
/// Re-entrant sends join the active FIFO drain, subscriber panics are
/// isolated, and disposal makes the hub inert. A hub retains no message after
/// delivering it; attach a bounded [`MessageRecorder`] with
/// [`record`](Self::record) to keep accepted messages (ADR-0141).
pub struct MessageHub {
    inner: Arc<MessageHubShared>,
}

struct MessageHubShared {
    state: Mutex<MessageHubInner>,
    ready: Condvar,
    /// Whether a drain applies the development drain bound (spec/03 §3.3).
    development_diagnostics: bool,
    /// Counts the subscribers detached so far. A delivery that sees it change
    /// drops the handlers that its turn detached (#2738).
    detached: AtomicUsize,
}

impl Default for MessageHubShared {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            ready: Condvar::default(),
            development_diagnostics: cfg!(debug_assertions),
            detached: AtomicUsize::new(0),
        }
    }
}

/// Hub state taken out under the lock by disposal, released after it.
#[derive(Default)]
struct HubTeardown {
    completions: Vec<MessageHubCompletion>,
    released: Option<(
        BTreeMap<usize, Subscriber>,
        KeyedSubscribers,
        VecDeque<Message>,
    )>,
    /// The drain snapshot taken out with the subscribers; released with them.
    snapshot: Option<Arc<[Subscriber]>>,
}

#[derive(Default)]
struct MessageHubInner {
    next_subscription_id: usize,
    subscribers: BTreeMap<usize, Subscriber>,
    /// The keyed subscribers, which `subscribers` does not hold (spec/03 §3.7).
    /// An entry is removed with its last subscriber, and disposal releases the
    /// map with `subscribers`.
    keyed: KeyedSubscribers,
    /// The subscribers in `subscribers` order, shared by drains. It is rebuilt
    /// on the next drain after any change to `subscribers`, and every path that
    /// changes `subscribers` takes it out under the lock. The taken value is
    /// released after the lock, because it may hold the last reference to a
    /// handler.
    snapshot: Option<Arc<[Subscriber]>>,
    completion_subscribers: BTreeMap<usize, MessageHubCompletion>,
    recorders: BTreeMap<usize, Weak<Mutex<RecorderState>>>,
    pending: VecDeque<Message>,
    batch_owner: Option<ThreadId>,
    batch_depth: usize,
    /// Each thread with an open borrowed batch scope and its nesting depth
    /// (spec/03 §4.2). A borrower is a wait-for owner of the hub.
    borrowers: Vec<(ThreadId, usize)>,
    draining_owner: Option<ThreadId>,
    dispose_requested: bool,
    disposed: bool,
    /// Threads blocked in a recorded wait on this hub.
    waiters: usize,
}

impl MessageHubInner {
    /// Returns the shared subscriber list for a drain, or `None` when no
    /// subscriber is attached. It is built only after `subscribers` changed.
    fn subscriber_snapshot(&mut self) -> Option<Arc<[Subscriber]>> {
        if self.subscribers.is_empty() {
            return None;
        }
        let subscribers = &self.subscribers;
        let snapshot = self
            .snapshot
            .get_or_insert_with(|| subscribers.values().map(Arc::clone).collect());
        Some(Arc::clone(snapshot))
    }

    /// Copies the keyed subscribers of `sender_id` for one delivery, or returns
    /// `None` when the sender has none (spec/03 §3.7). The copy is taken under
    /// the lock, so a delivery reaches only the subscribers attached when its
    /// message left the queue.
    fn keyed_snapshot(&self, sender_id: usize) -> Option<Arc<[Subscriber]>> {
        self.keyed
            .get(&sender_id)
            .map(|subscribers| subscribers.values().map(Arc::clone).collect())
    }

    /// Removes keyed subscriber `id` of `sender_id`. The sender's entry goes
    /// with its last subscriber (spec/03 §3.7 rule 5).
    fn remove_keyed(&mut self, sender_id: usize, id: usize) -> Option<Subscriber> {
        let subscribers = self.keyed.get_mut(&sender_id)?;
        let removed = subscribers.remove(&id);
        if subscribers.is_empty() {
            self.keyed.remove(&sender_id);
        }
        removed
    }

    /// The number of live subscribers, keyed ones included.
    #[cfg(any(test, feature = "test-seams"))]
    fn subscriber_total(&self) -> usize {
        self.subscribers.len() + self.keyed.values().map(BTreeMap::len).sum::<usize>()
    }

    fn is_borrower(&self, thread: ThreadId) -> bool {
        self.borrowers
            .iter()
            .any(|(borrower, _)| *borrower == thread)
    }

    fn has_borrowers(&self) -> bool {
        !self.borrowers.is_empty()
    }

    /// The one owner that a `send`, `batch` or `dispose` by `current` waits
    /// for: the batch owner, then the drainer, then a borrower other than
    /// `current` (spec/03 §4.1 rule 2). `None` once the hub is disposed or its
    /// disposal is requested: such a call is a no-op, or runs without a
    /// scope, so it never waits (spec/03 §3.3, #1224).
    fn foreign_owner(&self, current: ThreadId) -> Option<ThreadId> {
        if self.disposed || self.dispose_requested {
            return None;
        }
        self.batch_owner
            .filter(|owner| *owner != current)
            .or_else(|| self.draining_owner.filter(|owner| *owner != current))
            .or_else(|| self.foreign_borrower(current))
    }

    fn foreign_borrower(&self, current: ThreadId) -> Option<ThreadId> {
        self.borrowers
            .iter()
            .map(|(borrower, _)| *borrower)
            .find(|borrower| *borrower != current)
    }

    fn waiters(&mut self) -> &mut usize {
        &mut self.waiters
    }

    /// Opens one more borrowed scope for `current`.
    fn enter_borrow(&mut self, current: ThreadId) {
        match self
            .borrowers
            .iter_mut()
            .find(|(borrower, _)| *borrower == current)
        {
            Some((_, depth)) => *depth += 1,
            None => self.borrowers.push((current, 1)),
        }
    }

    /// Closes one borrowed scope of `current`. Returns whether `current`
    /// left its last borrowed scope.
    fn exit_borrow(&mut self, current: ThreadId) -> bool {
        let index = self
            .borrowers
            .iter()
            .position(|(borrower, _)| *borrower == current)
            .expect("a borrowed scope exits on the thread that opened it");
        self.borrowers[index].1 -= 1;
        if self.borrowers[index].1 > 0 {
            return false;
        }
        self.borrowers.swap_remove(index);
        true
    }
}

type ValueEquality<T> = Arc<dyn Fn(&T, &T) -> bool + Send + Sync>;

/// Options for projecting property messages into distinct typed values.
pub struct SubscribeValueOptions<T> {
    /// Whether subscription immediately reports the initial value pair.
    pub fire_immediately: bool,
    equality: ValueEquality<T>,
}

impl<T: PartialEq> Default for SubscribeValueOptions<T> {
    fn default() -> Self {
        Self::with_equality(|current, next| current == next)
    }
}

impl<T> SubscribeValueOptions<T> {
    /// Creates options with a caller-supplied equality comparison.
    pub fn with_equality<F>(equality: F) -> Self
    where
        F: Fn(&T, &T) -> bool + Send + Sync + 'static,
    {
        Self {
            fire_immediately: false,
            equality: Arc::new(equality),
        }
    }

    /// Configures immediate initial callback delivery.
    pub fn fire_immediately(mut self, value: bool) -> Self {
        self.fire_immediately = value;
        self
    }
}

impl MessageHub {
    /// Creates an active hub with no subscribers or recorders.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an active hub that applies the development drain bound when
    /// `enabled` is true and never applies it when `enabled` is false, in any
    /// build (spec/03 §3.3).
    ///
    /// [`new`](Self::new) applies the bound only in a build with
    /// `debug_assertions`. With the bound on, a drain that has delivered
    /// 10,000 messages and still has messages queued drops the queue and
    /// panics with the message types. Turn it off for a hub that carries a
    /// long finite batch, such as a map load, in a debug build.
    pub fn with_development_diagnostics(enabled: bool) -> Self {
        Self {
            inner: Arc::new(MessageHubShared {
                development_diagnostics: enabled,
                ..MessageHubShared::default()
            }),
        }
    }

    /// Whether this hub applies the development drain bound. The reactive
    /// nodes of a view-model follow its hub's switch (R19.11).
    pub(crate) fn development_diagnostics(&self) -> bool {
        self.inner.development_diagnostics
    }

    /// Starts recording the messages this hub accepts, keeping the newest
    /// `capacity` of them.
    ///
    /// A message is recorded when the hub accepts it, before delivery, so a
    /// recorder holds messages in acceptance order: messages queued in a
    /// [`batch`](Self::batch) and re-entrant sends accepted during delivery
    /// appear in the order the hub will deliver them. Recording runs no
    /// callback and cannot change delivery. When the recorder is full, the
    /// oldest message is evicted and counted by
    /// [`dropped`](MessageRecorder::dropped). A recorder made on a disposed hub
    /// is inactive and records nothing.
    ///
    /// ```
    /// use vmx::{Message, MessageHub};
    ///
    /// let hub = MessageHub::new();
    /// let recorder = hub.record(2);
    /// for name in ["first", "second", "third"] {
    ///     hub.send(Message::Custom {
    ///         sender_id: 1,
    ///         sender_name: "demo".into(),
    ///         name: name.into(),
    ///     });
    /// }
    ///
    /// let names: Vec<String> = recorder
    ///     .messages()
    ///     .into_iter()
    ///     .map(|message| match message {
    ///         Message::Custom { name, .. } => name,
    ///         _ => unreachable!(),
    ///     })
    ///     .collect();
    /// assert_eq!(names, ["second", "third"]);
    /// assert_eq!(recorder.dropped(), 1);
    /// ```
    pub fn record(&self, capacity: usize) -> MessageRecorder {
        let state = Arc::new(Mutex::new(RecorderState {
            capacity,
            messages: VecDeque::new(),
            dropped: 0,
            active: false,
        }));
        let mut inner = lock(&self.inner.state);
        if inner.disposed || inner.dispose_requested {
            return MessageRecorder {
                id: 0,
                state,
                hub: Weak::new(),
            };
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        lock(&state).active = true;
        inner.recorders.insert(id, Arc::downgrade(&state));
        MessageRecorder {
            id,
            state,
            hub: Arc::downgrade(&self.inner),
        }
    }

    fn accept(inner: &mut MessageHubInner, message: Message) {
        if !inner.recorders.is_empty() {
            inner
                .recorders
                .retain(|_, recorder| match recorder.upgrade() {
                    Some(recorder) => {
                        lock(&recorder).push(&message);
                        true
                    }
                    None => false,
                });
        }
        inner.pending.push_back(message);
    }

    /// Identity of this hub's shared state. It stays unique while any handle
    /// or subscription keeps that state allocated.
    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    /// Reports whether a `ConstructionStatusChanged` message of `sender_id`
    /// with `status` is queued for delivery on this hub.
    pub(crate) fn has_pending_status(&self, sender_id: usize, status: ConstructionStatus) -> bool {
        lock(&self.inner.state).pending.iter().any(|message| {
            matches!(
                message,
                Message::ConstructionStatusChanged(change)
                    if change.sender_id == sender_id && change.status == status
            )
        })
    }

    pub(crate) fn is_delivering_from(&self, sender_id: usize) -> bool {
        let hub_id = self.identity();
        MESSAGE_HUB_DELIVERY_SENDERS.with(|senders| senders.borrow().contains(&(hub_id, sender_id)))
    }

    /// Returns the number of live subscribers, keyed ones included. Unit-test
    /// instrumentation only.
    #[cfg(test)]
    pub(crate) fn subscriber_count(&self) -> usize {
        lock(&self.inner.state).subscriber_total()
    }

    /// Returns the number of live hub subscribers, keyed ones included, so a
    /// test can check that a view-model adds no hub subscriber (#1608).
    ///
    /// Production code never calls it. Only the non-default `test-seams`
    /// feature exports it.
    #[cfg(feature = "test-seams")]
    #[doc(hidden)]
    pub fn subscriber_count_for_testing(&self) -> usize {
        lock(&self.inner.state).subscriber_total()
    }

    /// Returns the number of senders with at least one live keyed subscriber
    /// (spec/03 §3.7), so a test can check the sender-keyed route.
    ///
    /// Production code never calls it. Only the non-default `test-seams`
    /// feature exports it.
    #[cfg(feature = "test-seams")]
    #[doc(hidden)]
    pub fn keyed_sender_count_for_testing(&self) -> usize {
        lock(&self.inner.state).keyed.len()
    }

    /// Subscribes to messages published after this call.
    pub fn subscribe<F>(&self, handler: F) -> Subscription
    where
        F: Fn(&Message) + Send + Sync + 'static,
    {
        let mut inner = lock(&self.inner.state);
        if inner.disposed || inner.dispose_requested {
            return Subscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner.subscribers.insert(id, subscriber(handler));
        let stale = inner.snapshot.take();
        drop(inner);
        drop(stale);
        Subscription {
            id,
            hub: Arc::downgrade(&self.inner),
            sender_key: None,
        }
    }

    /// Subscribes to the messages of one sender, identified by `sender_id`,
    /// published after this call (spec/03 §3.7). The handler runs once for each
    /// message whose sender is `sender_id`, in the hub's delivery order, and for
    /// no other sender's message. A subscription to a disposed hub is inert, as
    /// [`subscribe`](Self::subscribe) is.
    pub fn subscribe_sender<F>(&self, sender_id: usize, handler: F) -> Subscription
    where
        F: Fn(&Message) + Send + Sync + 'static,
    {
        let mut inner = lock(&self.inner.state);
        if inner.disposed || inner.dispose_requested {
            return Subscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner
            .keyed
            .entry(sender_id)
            .or_default()
            .insert(id, subscriber(handler));
        drop(inner);
        Subscription {
            id,
            hub: Arc::downgrade(&self.inner),
            sender_key: Some(sender_id),
        }
    }

    /// Subscribes to messages and receives one callback when the hub is disposed.
    ///
    /// Subscribing to an already-disposed hub invokes `completion` immediately
    /// and never invokes `handler`.
    pub fn subscribe_with_completion<F, C>(&self, handler: F, completion: C) -> Subscription
    where
        F: Fn(&Message) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        let completion: MessageHubCompletion = Arc::new(completion);
        let mut inner = lock(&self.inner.state);
        if inner.disposed || inner.dispose_requested {
            drop(inner);
            let _ = catch_unwind(AssertUnwindSafe(|| completion()));
            return Subscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner.subscribers.insert(id, subscriber(handler));
        inner.completion_subscribers.insert(id, completion);
        let stale = inner.snapshot.take();
        drop(inner);
        drop(stale);
        Subscription {
            id,
            hub: Arc::downgrade(&self.inner),
            sender_key: None,
        }
    }

    /// Observes distinct selector values after property changes from `sender_id`.
    pub fn subscribe_value<T, S, C>(
        &self,
        sender_id: usize,
        selector: S,
        callback: C,
        options: SubscribeValueOptions<T>,
    ) -> Subscription
    where
        T: Clone + Send + 'static,
        S: Fn() -> T + Send + Sync + 'static,
        C: Fn(T, T) + Send + Sync + 'static,
    {
        let initial = selector();
        if options.fire_immediately {
            callback(initial.clone(), initial.clone());
        }

        let current = Arc::new(Mutex::new(initial));
        let equality = options.equality;
        self.subscribe_sender(sender_id, move |message| {
            if !matches!(message, Message::PropertyChanged(_)) {
                return;
            }

            let next = selector();
            let previous = {
                let mut current = lock(&current);
                if equality(&current, &next) {
                    return;
                }
                let previous = current.clone();
                *current = next.clone();
                previous
            };
            callback(next, previous);
        })
    }

    /// Publishes `message` synchronously in FIFO order.
    pub fn send(&self, message: Message) {
        let current = thread::current().id();
        let mut inner = self.wait_to_publish(current);
        if inner.disposed || inner.dispose_requested {
            return;
        }
        Self::accept(&mut inner, message);
        if inner.batch_owner.is_some() || inner.has_borrowers() || inner.draining_owner.is_some() {
            return;
        }
        inner.draining_owner = Some(current);
        drop(inner);
        self.drain(current);
    }

    /// Waits until `current` may publish: no other thread holds the hub's
    /// batch, drain or a borrowed scope. A borrower's own send does not wait,
    /// and it enqueues for the drain at the last borrowed scope's exit. A wait
    /// that would close a wait-for cycle is refused, and the send enqueues for
    /// the active owner (spec/03 §4, §4.2, ADR-0119, ADR-0172). A send to a
    /// disposed hub, or to one whose disposal is requested, is a no-op, so it
    /// never waits (spec/03 §3.3, #1224).
    fn wait_to_publish(&self, current: ThreadId) -> MutexGuard<'_, MessageHubInner> {
        let mut inner = lock(&self.inner.state);
        if inner.is_borrower(current) {
            return inner;
        }
        while let Some(owner) = inner.foreign_owner(current) {
            let refused;
            (inner, refused) = self.wait_for(inner, owner);
            if refused {
                break;
            }
        }
        inner
    }

    /// Waits on this hub for `owner`, recording the wait in the wait-for graph.
    fn wait_for<'a>(
        &'a self,
        inner: MutexGuard<'a, MessageHubInner>,
        owner: ThreadId,
    ) -> (MutexGuard<'a, MessageHubInner>, bool) {
        wait_for_owner(
            &self.inner.state,
            &self.inner.ready,
            inner,
            MessageHubInner::waiters,
            Resource::MessageHub(self.identity()),
            owner,
        )
    }

    /// Wakes this hub's waiters. Edges that name a thread no longer holding the
    /// hub's batch, drain or a borrowed scope are removed first, so a woken
    /// waiter's stale edge cannot close a cycle (spec/03 §4.1 rule 4).
    /// Once the hub is disposed or its disposal is requested, every edge
    /// goes: no waiter waits for it again.
    fn wake(&self, inner: &mut MessageHubInner) {
        if inner.waiters > 0 {
            let holders = if inner.disposed || inner.dispose_requested {
                Vec::new()
            } else {
                inner
                    .batch_owner
                    .into_iter()
                    .chain(inner.draining_owner)
                    .chain(inner.borrowers.iter().map(|(borrower, _)| *borrower))
                    .collect::<Vec<_>>()
            };
            waits().release_waiters(Resource::MessageHub(self.identity()), &holders);
        }
        self.inner.ready.notify_all();
    }

    pub(crate) fn send_prepared<R, F>(&self, prepare: F) -> R
    where
        F: FnOnce() -> (R, Option<Message>),
    {
        let current = thread::current().id();
        let mut inner = self.wait_to_publish(current);

        let (result, message) = prepare();
        if let Some(message) = message.filter(|_| !inner.disposed && !inner.dispose_requested) {
            Self::accept(&mut inner, message);
        }
        let should_drain = !inner.pending.is_empty()
            && inner.batch_owner.is_none()
            && !inner.has_borrowers()
            && inner.draining_owner.is_none();
        if should_drain {
            inner.draining_owner = Some(current);
        }
        drop(inner);
        if should_drain {
            self.drain(current);
        }
        result
    }

    /// Defers delivery during `transaction`, then drains queued messages in FIFO order.
    pub fn batch<F, R>(&self, transaction: F) -> R
    where
        F: FnOnce() -> R,
    {
        let current = thread::current().id();
        let mut inner = lock(&self.inner.state);
        // A borrower nests another borrowed scope without waiting (spec/03
        // §4.2 rule 3). Every other batch, the batch owner's nested batch
        // too, waits for a foreign owner, and a borrowed scope is one; a
        // refused wait borrows (§4.1, #1223).
        let borrowed = if inner.is_borrower(current) {
            true
        } else {
            loop {
                let Some(owner) = inner.foreign_owner(current) else {
                    break false;
                };
                let refused;
                (inner, refused) = self.wait_for(inner, owner);
                if refused {
                    break true;
                }
            }
        };
        // A batch on a disposed hub, or on one whose disposal is requested,
        // runs its body without a scope: it owns nothing that another call
        // could wait for, and its sends are no-ops (spec/03 §3.3, #1224).
        if inner.disposed || inner.dispose_requested {
            drop(inner);
            return transaction();
        }
        // The scope opens under the lock that decided it.
        if borrowed {
            inner.enter_borrow(current);
        } else if inner.batch_owner == Some(current) {
            inner.batch_depth += 1;
        } else {
            inner.batch_owner = Some(current);
            inner.batch_depth = 1;
        }
        drop(inner);
        self.run_scope(current, borrowed, transaction)
    }

    /// Runs `transaction` in the scope that the caller opened, an owned batch
    /// or, when `borrowed`, a borrowed scope, then closes it: the outermost
    /// exit finishes a requested disposal and drains the queue when no other
    /// thread holds the hub.
    fn run_scope<F, R>(&self, current: ThreadId, borrowed: bool, transaction: F) -> R
    where
        F: FnOnce() -> R,
    {
        let callback_result = catch_unwind(AssertUnwindSafe(transaction));
        let mut inner = lock(&self.inner.state);
        let (outermost, released) = if borrowed {
            let left = inner.exit_borrow(current);
            (!inner.has_borrowers(), left)
        } else {
            inner.batch_depth -= 1;
            let outermost = inner.batch_depth == 0;
            if outermost {
                inner.batch_owner = None;
            }
            (outermost, outermost)
        };
        // The last of the batch owner, the drainer and the borrowers to
        // release the hub finishes a requested disposal. A drain that is
        // still delivering finishes it at its end (spec/03 §4.2 rule 3).
        let completions = if outermost
            && inner.dispose_requested
            && inner.batch_owner.is_none()
            && !inner.has_borrowers()
            && inner.draining_owner.is_none()
        {
            Self::finish_dispose(&mut inner)
        } else {
            HubTeardown::default()
        };
        let should_drain = outermost
            && !inner.disposed
            && !inner.pending.is_empty()
            && inner.batch_owner.is_none()
            && !inner.has_borrowers()
            && inner.draining_owner.is_none();
        if should_drain {
            inner.draining_owner = Some(current);
        }
        // A borrower that leaves its last scope while others remain also wakes
        // the waiters (spec/03 §4.1 rule 4).
        if released {
            self.wake(&mut inner);
        }
        drop(inner);
        Self::notify_completions(completions);

        let drain_result = if should_drain {
            catch_unwind(AssertUnwindSafe(|| self.drain(current)))
        } else {
            Ok(())
        };

        match callback_result {
            Ok(value) => {
                if let Err(error) = drain_result {
                    std::panic::resume_unwind(error);
                }
                value
            }
            Err(error) => std::panic::resume_unwind(error),
        }
    }

    fn finish_dispose(inner: &mut MessageHubInner) -> HubTeardown {
        // Subscriber closures and queued messages may own other subscriptions
        // on this hub, whose Drop re-enters this hub's lock: hand them to the
        // caller to drop after the lock is released.
        let subscribers = std::mem::take(&mut inner.subscribers);
        for subscriber in subscribers.values() {
            subscriber.deactivate();
        }
        let keyed = std::mem::take(&mut inner.keyed);
        for subscriber in keyed.values().flat_map(|entries| entries.values()) {
            subscriber.deactivate();
        }
        let snapshot = inner.snapshot.take();
        let pending = std::mem::take(&mut inner.pending);
        for recorder in std::mem::take(&mut inner.recorders).into_values() {
            if let Some(recorder) = recorder.upgrade() {
                lock(&recorder).active = false;
            }
        }
        inner.dispose_requested = false;
        inner.disposed = true;
        HubTeardown {
            completions: std::mem::take(&mut inner.completion_subscribers)
                .into_values()
                .collect(),
            released: Some((subscribers, keyed, pending)),
            snapshot,
        }
    }

    /// Drops the released subscribers, snapshot and messages, then runs
    /// completions. Callers invoke this only after releasing the hub's state
    /// lock.
    fn notify_completions(teardown: HubTeardown) {
        let HubTeardown {
            completions,
            released,
            snapshot,
        } = teardown;
        drop(snapshot);
        drop(released);
        for completion in completions {
            let _ = catch_unwind(AssertUnwindSafe(|| completion()));
        }
    }

    /// The sorted message type names of a cycle diagnostic, joined by `, `.
    /// Built only on the failure path, once per cycle.
    fn message_type_list(message_types: &HashSet<&'static str>) -> String {
        let mut names = message_types.iter().copied().collect::<Vec<_>>();
        names.sort_unstable();
        names.join(", ")
    }

    fn drain(&self, current: ThreadId) {
        // R5.8: a delivery runs untracked, so an observer never records into
        // the frame of the code that sent.
        let _untracked = crate::reactive::untracked_delivery();
        let bounded = self.inner.development_diagnostics;
        let mut delivered = 0usize;
        let mut message_types = HashSet::new();

        loop {
            let mut inner = lock(&self.inner.state);
            // A borrowed scope defers delivery. With an empty queue, the drain
            // is released, and the last borrowed scope's exit drains what the
            // bodies enqueue (spec/03 §4.2 rule 2). With queued messages, the
            // drainer waits for the borrowers; when that wait would close a
            // cycle, it releases the drain to the last borrowed scope's exit,
            // which delivers the queue in FIFO order (§4.2 rule 5). Once a
            // disposal is requested, the drainer stops waiting and leaves the
            // disposal to the last borrowed scope's exit (§4.2 rule 3).
            while let Some(borrower) = inner.foreign_borrower(current) {
                let release = inner.pending.is_empty() || inner.dispose_requested || {
                    let refused;
                    (inner, refused) = self.wait_for(inner, borrower);
                    refused
                };
                if release {
                    inner.draining_owner = None;
                    self.wake(&mut inner);
                    return;
                }
            }
            let completions = if inner.dispose_requested {
                Self::finish_dispose(&mut inner)
            } else {
                HubTeardown::default()
            };
            if inner.disposed || inner.pending.is_empty() {
                inner.draining_owner = None;
                self.wake(&mut inner);
                drop(inner);
                Self::notify_completions(completions);
                return;
            }
            debug_assert_eq!(inner.draining_owner, Some(current));
            let message = inner.pending.pop_front().expect("queue checked non-empty");
            let subscribers = inner.subscriber_snapshot();
            // The sender's keyed subscribers, copied with the snapshot, so a
            // subscriber added during this delivery does not get the message.
            let keyed = inner.keyed_snapshot(message.sender_id());
            drop(inner);
            Self::notify_completions(completions);

            if bounded {
                message_types.insert(message.type_name());
            }
            // The unkeyed subscribers, then the sender's keyed ones. The order
            // between the two is not fixed (spec/03 §3.6, §3.7 rule 3).
            let hub_id = Arc::as_ptr(&self.inner) as usize;
            if let Some(subscribers) = subscribers {
                deliver_snapshot(hub_id, subscribers, &message, &self.inner.detached);
            }
            if let Some(keyed) = keyed {
                deliver_snapshot(hub_id, keyed, &message, &self.inner.detached);
            }

            if bounded {
                delivered += 1;
                if delivered >= 10_000 {
                    let mut inner = lock(&self.inner.state);
                    if !inner.pending.is_empty() {
                        message_types.extend(inner.pending.iter().map(Message::type_name));
                        inner.pending.clear();
                        inner.draining_owner = None;
                        self.wake(&mut inner);
                        let names = Self::message_type_list(&message_types);
                        drop(inner);
                        panic!(
                            "MessageHub drain exceeded 10000 messages; possible publish cycle involving: {names}"
                        );
                    }
                }
            }
        }
    }

    /// Returns an empty list: a hub no longer retains accepted messages.
    ///
    /// Attach a [`MessageRecorder`] with [`record`](Self::record) before the
    /// sends to observe, and read [`MessageRecorder::messages`] (ADR-0141).
    #[deprecated(
        since = "0.31.0",
        note = "a hub no longer retains messages, so this is always empty; record with `record(capacity)`"
    )]
    pub fn history(&self) -> Vec<Message> {
        Vec::new()
    }

    /// Removes subscribers and pending messages and makes future sends inert.
    pub fn dispose(&self) {
        let current = thread::current().id();
        let mut inner = lock(&self.inner.state);
        // A disposed hub, or one whose disposal is already requested, needs
        // nothing more, so the call returns without a wait (#1224).
        if inner.disposed || inner.dispose_requested {
            return;
        }
        // The drainer and a borrower record terminal intent: the drain or the
        // last borrowed scope's exit finishes the disposal (spec/03 §4.2
        // rule 3).
        if inner.draining_owner == Some(current) || inner.is_borrower(current) {
            inner.dispose_requested = true;
            self.wake(&mut inner);
            return;
        }
        while let Some(owner) = inner.foreign_owner(current) {
            let refused;
            (inner, refused) = self.wait_for(inner, owner);
            if refused {
                inner.dispose_requested = true;
                self.wake(&mut inner);
                return;
            }
        }
        // Another thread disposed the hub, or requested its disposal, while
        // this call waited.
        if inner.disposed || inner.dispose_requested {
            return;
        }
        let completions = Self::finish_dispose(&mut inner);
        self.wake(&mut inner);
        drop(inner);
        Self::notify_completions(completions);
    }
}

#[derive(Clone)]
/// Factory for inert message hubs used by null-object services.
pub struct NullMessageHub;

impl NullMessageHub {
    /// Creates an already-disposed no-op hub.
    pub fn hub() -> MessageHub {
        MessageHub::new_noop()
    }
}

impl MessageHub {
    fn new_noop() -> Self {
        let hub = Self::new();
        hub.dispose();
        hub
    }
}

struct RecorderState {
    capacity: usize,
    messages: VecDeque<Message>,
    dropped: u64,
    active: bool,
}

impl RecorderState {
    fn push(&mut self, message: &Message) {
        if !self.active {
            return;
        }
        if self.capacity == 0 {
            self.dropped += 1;
            return;
        }
        if self.messages.len() == self.capacity {
            self.messages.pop_front();
            self.dropped += 1;
        }
        self.messages.push_back(message.clone());
    }
}

/// A bounded record of the messages a [`MessageHub`] accepts, made by
/// [`MessageHub::record`].
///
/// The recorder owns its messages, and the hub refers to it only weakly, so a
/// recorder never keeps its hub alive and dropping it frees what it recorded.
/// Dropping the recorder or calling [`dispose`](Self::dispose) stops
/// recording. When the hub is disposed, the recorder keeps the messages it
/// already recorded and records nothing more.
pub struct MessageRecorder {
    id: usize,
    state: Arc<Mutex<RecorderState>>,
    hub: Weak<MessageHubShared>,
}

impl MessageRecorder {
    /// Returns the retained messages, oldest first.
    pub fn messages(&self) -> Vec<Message> {
        lock(&self.state).messages.iter().cloned().collect()
    }

    /// Returns the number of retained messages, at most
    /// [`capacity`](Self::capacity).
    pub fn len(&self) -> usize {
        lock(&self.state).messages.len()
    }

    /// Reports whether no message is retained.
    pub fn is_empty(&self) -> bool {
        lock(&self.state).messages.is_empty()
    }

    /// Returns the maximum number of retained messages.
    pub fn capacity(&self) -> usize {
        lock(&self.state).capacity
    }

    /// Returns how many accepted messages were evicted, or never stored
    /// because the capacity is zero, while recording.
    pub fn dropped(&self) -> u64 {
        lock(&self.state).dropped
    }

    /// Removes the retained messages. The [`dropped`](Self::dropped) count is
    /// unchanged, and recording continues.
    pub fn clear(&self) {
        lock(&self.state).messages.clear();
    }

    /// Reports whether the recorder still records accepted messages: it has
    /// not been disposed, and its hub is alive and not disposed.
    pub fn is_active(&self) -> bool {
        lock(&self.state).active && self.hub.strong_count() > 0
    }

    /// Stops recording and detaches from the hub; repeated calls are inert.
    /// The retained messages stay readable.
    pub fn dispose(&self) {
        lock(&self.state).active = false;
        if let Some(hub) = self.hub.upgrade() {
            let removed = lock(&hub.state).recorders.remove(&self.id);
            drop(removed);
        }
    }
}

impl Drop for MessageRecorder {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl std::fmt::Debug for MessageRecorder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = lock(&self.state);
        formatter
            .debug_struct("MessageRecorder")
            .field("capacity", &state.capacity)
            .field("len", &state.messages.len())
            .field("dropped", &state.dropped)
            .field("active", &state.active)
            .finish()
    }
}

/// Disposable registration in a [`MessageHub`].
pub struct Subscription {
    id: usize,
    hub: Weak<MessageHubShared>,
    /// The sender of a keyed subscription (spec/03 §3.7). `None` for a
    /// subscription that `subscribe` or `subscribe_with_completion` made.
    sender_key: Option<usize>,
}

impl Subscription {
    fn noop() -> Self {
        Self {
            id: 0,
            hub: Weak::new(),
            sender_key: None,
        }
    }

    /// Detaches the subscriber; repeated calls are inert.
    pub fn dispose(&self) {
        if let Some(hub) = self.hub.upgrade() {
            // The removed closures may own other subscriptions on this hub;
            // drop them only after the hub's lock is released.
            let removed = {
                let mut state = lock(&hub.state);
                let (subscriber, stale) = match self.sender_key {
                    None => {
                        let subscriber = state.subscribers.remove(&self.id);
                        // Only a removal changes the subscriber list, so only
                        // then is the snapshot taken out; it is released after
                        // the lock.
                        let stale = if subscriber.is_some() {
                            state.snapshot.take()
                        } else {
                            None
                        };
                        (subscriber, stale)
                    }
                    // A keyed removal does not change the unkeyed list.
                    Some(sender_id) => (state.remove_keyed(sender_id, self.id), None),
                };
                if let Some(subscriber) = &subscriber {
                    subscriber.deactivate();
                    hub.detached.fetch_add(1, Ordering::Release);
                }
                (
                    subscriber,
                    state.completion_subscribers.remove(&self.id),
                    stale,
                )
            };
            drop(removed);
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

type PropertyChangedSubscriber = Arc<dyn Fn(&str) + Send + Sync + 'static>;
type PropertyChangedCompletion = Arc<dyn Fn() + Send + Sync + 'static>;

/// Hot, per-viewmodel property-name stream used by local binding adapters.
#[derive(Clone, Default)]
pub struct PropertyChangedStream {
    inner: Arc<Mutex<PropertyChangedStreamInner>>,
}

#[derive(Default)]
struct PropertyChangedStreamInner {
    next_subscription_id: usize,
    subscribers: BTreeMap<usize, PropertyChangedSubscriber>,
    completion_subscribers: BTreeMap<usize, PropertyChangedCompletion>,
    disposed: bool,
    active_notifications: usize,
    teardown_pending: bool,
    first_subscribe: FirstSubscribe,
}

/// The action that the first subscription to a view-model's stream runs:
/// the activation of R4.2 (b). Only a component core sets one; a
/// collection's stream has none.
#[derive(Default)]
enum FirstSubscribe {
    #[default]
    Unset,
    Pending(Box<dyn FnOnce() + Send>),
    Done,
}

impl PropertyChangedStream {
    /// Subscribes to property names published after this call.
    pub fn subscribe<F>(&self, handler: F) -> PropertyChangedSubscription
    where
        F: Fn(&str) + Send + Sync + 'static,
    {
        let mut inner = lock(&self.inner);
        if inner.disposed {
            return PropertyChangedSubscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner.subscribers.insert(id, Arc::new(handler));
        self.admitted(inner, id)
    }

    /// The subscription `id` that `inner` just admitted. The first one runs
    /// the first-subscribe action, after the lock is released (R4.2 b).
    fn admitted(
        &self,
        mut inner: MutexGuard<'_, PropertyChangedStreamInner>,
        id: usize,
    ) -> PropertyChangedSubscription {
        let first = std::mem::replace(&mut inner.first_subscribe, FirstSubscribe::Done);
        drop(inner);
        let subscription = PropertyChangedSubscription {
            id,
            stream: Arc::downgrade(&self.inner),
        };
        if let FirstSubscribe::Pending(action) = first {
            action();
        }
        subscription
    }

    /// Sets the action that the first subscription runs, once and with no
    /// lock held (R4.2 b). It does nothing once an action is set or the
    /// stream has had a subscription.
    pub(crate) fn on_first_subscribe(&self, action: impl FnOnce() + Send + 'static) {
        let mut inner = lock(&self.inner);
        if matches!(inner.first_subscribe, FirstSubscribe::Unset) {
            inner.first_subscribe = FirstSubscribe::Pending(Box::new(action));
        }
    }

    /// Whether a first-subscribe action is waiting (tests only).
    #[cfg(test)]
    pub(crate) fn has_first_subscribe(&self) -> bool {
        matches!(
            lock(&self.inner).first_subscribe,
            FirstSubscribe::Pending(_)
        )
    }

    /// Returns the number of live change handlers on this stream, so a test
    /// can detect a subscription that was never released (#1300).
    ///
    /// Production code never calls it. Only the non-default `test-seams`
    /// feature exports it.
    #[cfg(feature = "test-seams")]
    #[doc(hidden)]
    pub fn subscriber_count_for_testing(&self) -> usize {
        lock(&self.inner).subscribers.len()
    }

    pub(crate) fn subscribe_with_completion<F, C>(
        &self,
        handler: F,
        completion: C,
    ) -> PropertyChangedSubscription
    where
        F: Fn(&str) + Send + Sync + 'static,
        C: Fn() + Send + Sync + 'static,
    {
        let completion: PropertyChangedCompletion = Arc::new(completion);
        let mut inner = lock(&self.inner);
        if inner.disposed {
            drop(inner);
            completion();
            return PropertyChangedSubscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner.subscribers.insert(id, Arc::new(handler));
        inner.completion_subscribers.insert(id, completion);
        self.admitted(inner, id)
    }

    /// Registers only `completion`, which runs when the stream completes, or
    /// at once when it completed already. It is no subscription to the names,
    /// so it never runs the first-subscribe action (R4.2 b): the release of a
    /// view-model's announcement nodes uses it (R15.3).
    pub(crate) fn on_complete(
        &self,
        completion: impl Fn() + Send + Sync + 'static,
    ) -> PropertyChangedSubscription {
        let mut inner = lock(&self.inner);
        if inner.disposed {
            drop(inner);
            completion();
            return PropertyChangedSubscription::noop();
        }
        inner.next_subscription_id += 1;
        let id = inner.next_subscription_id;
        inner
            .completion_subscribers
            .insert(id, Arc::new(completion));
        PropertyChangedSubscription {
            id,
            stream: Arc::downgrade(&self.inner),
        }
    }

    /// Sends `property_name` to the current subscribers unless the stream is
    /// disposed. Subscriber panics are isolated.
    pub(crate) fn notify(&self, property_name: &str) {
        if !self.begin_notification() {
            return;
        }
        self.send_admitted(property_name);
        self.end_notification();
    }

    pub(crate) fn begin_notification(&self) -> bool {
        let mut inner = lock(&self.inner);
        if inner.disposed {
            return false;
        }
        inner.active_notifications += 1;
        true
    }

    pub(crate) fn send_admitted(&self, property_name: &str) {
        let subscribers = lock(&self.inner)
            .subscribers
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for subscriber in subscribers {
            let _ = catch_unwind(AssertUnwindSafe(|| subscriber(property_name)));
        }
    }

    pub(crate) fn end_notification(&self) {
        let released = {
            let mut inner = lock(&self.inner);
            inner.active_notifications -= 1;
            if inner.active_notifications == 0 && inner.teardown_pending {
                inner.teardown_pending = false;
                std::mem::take(&mut inner.subscribers)
            } else {
                BTreeMap::new()
            }
        };
        drop(released);
    }

    pub(crate) fn dispose(&self) {
        let (completions, released) = {
            let mut inner = lock(&self.inner);
            if inner.disposed {
                return;
            }
            inner.disposed = true;
            let completions = std::mem::take(&mut inner.completion_subscribers)
                .into_values()
                .collect::<Vec<_>>();
            let released = if inner.active_notifications == 0 {
                std::mem::take(&mut inner.subscribers)
            } else {
                inner.teardown_pending = true;
                BTreeMap::new()
            };
            (completions, released)
        };
        drop(released);
        for completion in completions {
            let _ = catch_unwind(AssertUnwindSafe(|| completion()));
        }
    }
}

/// Disposable registration in a [`PropertyChangedStream`].
pub struct PropertyChangedSubscription {
    id: usize,
    stream: Weak<Mutex<PropertyChangedStreamInner>>,
}

impl PropertyChangedSubscription {
    fn noop() -> Self {
        Self {
            id: 0,
            stream: Weak::new(),
        }
    }

    /// Detaches both change and completion callbacks.
    pub fn dispose(&self) {
        if let Some(stream) = self.stream.upgrade() {
            let removed = {
                let mut stream = lock(&stream);
                (
                    stream.subscribers.remove(&self.id),
                    stream.completion_subscribers.remove(&self.id),
                )
            };
            drop(removed);
        }
    }
}

impl Drop for PropertyChangedSubscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
impl MessageHub {
    pub(crate) fn observe_owner_wait(&self) -> wait_observation::Observation<'_> {
        wait_observation::observe(&self.inner.ready)
    }

    pub(crate) fn test_draining_owner(&self) -> Option<ThreadId> {
        lock(&self.inner.state).draining_owner
    }

    /// Whether `thread` has an open borrowed scope on this hub.
    pub(crate) fn test_is_borrower(&self, thread: ThreadId) -> bool {
        lock(&self.inner.state).is_borrower(thread)
    }

    /// Runs `body` in a borrowed scope of this hub on the current thread, as
    /// if its batch wait had closed a wait-for cycle (spec/03 §4.2).
    pub(crate) fn borrow_for_testing<R>(&self, body: impl FnOnce() -> R) -> R {
        let current = thread::current().id();
        lock(&self.inner.state).enter_borrow(current);
        self.run_scope(current, true, body)
    }
}

#[cfg(test)]
mod hub_subscriber_tests {
    use super::{lock, Arc, Message, MessageHub, Mutex};

    fn tick() -> Message {
        Message::Custom {
            sender_id: 1,
            sender_name: "test".into(),
            name: "tick".into(),
        }
    }

    fn counting(hub: &MessageHub) -> (Arc<Mutex<usize>>, super::Subscription) {
        let count = Arc::new(Mutex::new(0));
        let sink = Arc::clone(&count);
        let subscription = hub.subscribe(move |_| *lock(&sink) += 1);
        (count, subscription)
    }

    /// #766 — every removal path clears the flag a copied subscriber list
    /// checks, so a copy taken before the removal no longer delivers.
    #[test]
    fn every_removal_path_deactivates_a_copied_subscriber() {
        let hub = MessageHub::new();
        let (disposed_count, disposed) = counting(&hub);
        let (dropped_count, dropped) = counting(&hub);
        let (kept_count, _kept) = counting(&hub);
        let copied = lock(&hub.inner.state)
            .subscribers
            .values()
            .map(Arc::clone)
            .collect::<Vec<_>>();

        disposed.dispose();
        drop(dropped);
        for subscriber in &copied {
            subscriber.deliver(&tick());
        }
        assert_eq!(*lock(&disposed_count), 0);
        assert_eq!(*lock(&dropped_count), 0);
        assert_eq!(*lock(&kept_count), 1);

        hub.dispose();
        for subscriber in &copied {
            subscriber.deliver(&tick());
        }
        assert_eq!(*lock(&kept_count), 1);
    }
}

#[cfg(test)]
mod message_recorder_tests {
    use super::{lock, Message, MessageHub};

    fn tick() -> Message {
        Message::Custom {
            sender_id: 1,
            sender_name: "test".into(),
            name: "tick".into(),
        }
    }

    #[test]
    fn a_hub_without_recorders_holds_no_message_after_heavy_traffic() {
        let hub = MessageHub::new();
        let _subscription = hub.subscribe(|_| {});

        for _ in 0..100_000 {
            hub.send(tick());
        }

        let state = lock(&hub.inner.state);
        assert!(state.pending.is_empty());
        assert!(state.recorders.is_empty());
    }

    #[test]
    fn dropped_and_disposed_recorders_leave_no_registration() {
        let hub = MessageHub::new();
        let disposed = hub.record(4);
        drop(hub.record(4));
        disposed.dispose();

        hub.send(tick());

        assert!(lock(&hub.inner.state).recorders.is_empty());
        assert!(disposed.is_empty());
    }

    #[test]
    fn hub_disposal_releases_every_recorder_registration() {
        let hub = MessageHub::new();
        let recorder = hub.record(4);

        hub.dispose();

        assert!(lock(&hub.inner.state).recorders.is_empty());
        assert!(!recorder.is_active());
    }
}
