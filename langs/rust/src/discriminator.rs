//! Keyed active-mode and modal-precedence state.
//!
//! Spec: `spec/22-discriminator-vm.md`; ADR-0051.

use super::{lock, Arc, AtomicU64, Message, MessageHub, Mutex, Ordering, ValueStream};
use crate::reactive::{library_operation, mutation_or, Natives, OperationKind, ReadSource};
use crate::{MessageStream, ReadOnlyValueStream, VmxResult};

/// The native nodes of [`DiscriminatorVm`] (R15.1): `active_key`,
/// `current_key` and `is_active` read the first.
const ACTIVE_KEY: &str = "active_key";
const MODAL_DEPTH: &str = "modal_depth";
const NATIVES: &[&str] = &[ACTIVE_KEY, MODAL_DEPTH];

/// The active key plus a counter of its replacements, so a setter that
/// compared keys on a copy can detect an intervening change.
struct ActiveKey<K> {
    key: K,
    generation: u64,
}

#[derive(Clone)]
/// Keyed active-mode state with LIFO modal override restoration.
pub struct DiscriminatorVm<K: Clone + PartialEq + Send + 'static> {
    current_key: Arc<Mutex<ActiveKey<K>>>,
    /// The active key's generation, stored under `current_key`; read without
    /// that lock when a publication checks that it is still current (#752).
    published_generation: Arc<AtomicU64>,
    active_changed: MessageHub,
    active_key_changes: ValueStream<K>,
    modal_stack: Arc<Mutex<Vec<K>>>,
    disposed: Arc<Mutex<bool>>,
    natives: Natives,
}

impl<K: Clone + PartialEq + Send + 'static> DiscriminatorVm<K> {
    /// Creates discriminator state with `initial` active.
    pub fn new(initial: K) -> Self {
        Self {
            current_key: Arc::new(Mutex::new(ActiveKey {
                key: initial.clone(),
                generation: 0,
            })),
            published_generation: Arc::new(AtomicU64::new(0)),
            active_changed: MessageHub::new(),
            active_key_changes: ValueStream::hot(initial),
            modal_stack: Arc::new(Mutex::new(Vec::new())),
            disposed: Arc::new(Mutex::new(false)),
            natives: Natives::default(),
        }
    }

    /// Returns the current key.
    pub fn current_key(&self) -> K {
        self.natives.track(ACTIVE_KEY);
        lock(&self.current_key).key.clone()
    }

    /// Returns the active key.
    pub fn active_key(&self) -> K {
        self.current_key()
    }

    /// Sets the current key.
    pub fn set_current_key(&self, key: K) {
        self.set_active_key(key)
    }

    /// Sets the active key, abandons modal history, and publishes one effective change.
    pub fn set_active_key(&self, key: K) {
        self.mutation("DiscriminatorVm::set_active_key", || {
            self.take_modals();
            self.set_active_key_preserving_modals(key);
        });
    }

    /// One discriminator change, a library mutation (R5.7, R15.2): refused
    /// inside an evaluation frame, where it changes nothing (R16.7), and inert
    /// after disposal. Its commits of `modal_depth` and `active_key` are one
    /// write, which settles when it returns, also when no key message is sent
    /// (R15.1).
    fn mutation(&self, operation: &str, body: impl FnOnce()) {
        mutation_or(operation, (), || {
            if !*lock(&self.disposed) {
                body();
            }
        });
    }

    /// Abandons the saved modal frames; a non-empty stack commits
    /// `modal_depth`. The keys are dropped after the lock is released: a user
    /// `Drop` may read this discriminator.
    fn take_modals(&self) {
        let frames = std::mem::take(&mut *lock(&self.modal_stack));
        if !frames.is_empty() {
            self.natives.commit(&[MODAL_DEPTH]);
        }
        drop(frames);
    }

    /// Installs `key`, which commits `active_key`, and publishes it when it
    /// changed (R15.2).
    fn set_active_key_preserving_modals(&self, key: K) {
        // `PartialEq` runs on a copy with no lock held, so an `eq` may read
        // this discriminator; the install re-checks the generation and
        // compares again when another setter got there first.
        let installed = loop {
            let (generation, current) = {
                let active = lock(&self.current_key);
                (active.generation, active.key.clone())
            };
            if current == key {
                break None;
            }
            drop(current);
            let replaced = {
                let mut active = lock(&self.current_key);
                if active.generation != generation {
                    continue;
                }
                active.generation = active.generation.wrapping_add(1);
                self.published_generation
                    .store(active.generation, Ordering::Release);
                (
                    std::mem::replace(&mut active.key, key.clone()),
                    active.generation,
                )
            };
            drop(replaced.0);
            break Some(replaced.1);
        };
        if let Some(generation) = installed {
            self.natives.commit(&[ACTIVE_KEY]);
            // The key stream goes first: a hub subscriber that changes the key
            // again must not have its newer key overtaken by this one. A newer
            // setter that committed in the gap, on another thread or from the
            // replaced key's `Drop`, publishes its own key; this one is then
            // skipped, so the stream ends on the active key (#752).
            let current = Arc::clone(&self.published_generation);
            library_operation(OperationKind::Publication, || {
                self.active_key_changes
                    .send_if(key, move || current.load(Ordering::Acquire) == generation);
                self.active_changed.send(Message::Custom {
                    sender_id: 0,
                    sender_name: "DiscriminatorVm".into(),
                    name: "active_changed".to_string(),
                });
            });
        }
    }

    /// Reports whether `key` is active.
    pub fn is_active(&self, key: &K) -> bool {
        // Compare a copy, so no lock is held while `PartialEq` runs.
        self.current_key() == *key
    }

    /// Returns the hub that publishes effective active-key changes.
    ///
    /// Its messages carry no key; use [`active_key_changes`](Self::active_key_changes)
    /// to receive the new key with each change.
    pub fn active_changed(&self) -> MessageStream {
        self.active_changed.clone().into()
    }

    /// Returns a typed stream of the new active key, one value per effective
    /// change. It does not replay the current key to a new subscriber. When a
    /// newer change commits before an older one publishes, the older key is
    /// skipped, so the stream ends on the active key.
    pub fn active_key_changes(&self) -> ReadOnlyValueStream<K> {
        self.active_key_changes.clone().into()
    }

    /// Returns the number of saved modal frames.
    pub fn modal_depth(&self) -> usize {
        self.natives.track(MODAL_DEPTH);
        lock(&self.modal_stack).len()
    }

    /// Pushes the prior key and activates a modal key.
    pub fn modal_open(&self, key: K) {
        self.mutation("DiscriminatorVm::modal_open", || {
            let previous = lock(&self.current_key).key.clone();
            lock(&self.modal_stack).push(previous);
            self.natives.commit(&[MODAL_DEPTH]);
            self.set_active_key_preserving_modals(key);
        });
    }

    /// Closes the top modal scope and restores its prior key.
    pub fn modal_close(&self) {
        self.mutation("DiscriminatorVm::modal_close", || {
            let previous = lock(&self.modal_stack).pop();
            if let Some(previous) = previous {
                self.natives.commit(&[MODAL_DEPTH]);
                self.set_active_key_preserving_modals(previous);
            }
        });
    }

    /// Releases all saved modal frames without changing the active key.
    pub fn clear_modals(&self) {
        self.mutation("DiscriminatorVm::clear_modals", || self.take_modals());
    }

    /// Completes the change stream and makes subsequent mutations inert.
    pub fn dispose(&self) {
        mutation_or("DiscriminatorVm::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        let should_dispose = {
            let mut disposed = lock(&self.disposed);
            if *disposed {
                false
            } else {
                *disposed = true;
                true
            }
        };
        if !should_dispose {
            return;
        }
        // R15.1: the emptied stack commits before the nodes are released.
        self.take_modals();
        self.natives.release();
        self.active_changed.dispose();
        self.active_key_changes.dispose();
    }
}

impl<K: Clone + PartialEq + Send + 'static> ReadSource for DiscriminatorVm<K> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.natives.track_read("DiscriminatorVm", NATIVES, name)
    }
}
