//! Keyed multi-selection beside `Current`.
//!
//! Spec: `spec/21-collections.md` §11; ADR-0324. The set has no source,
//! publishes nothing on a message hub, and never changes a `Current` item or
//! `IsCurrent`.

use crate::ReadOnlyValueStream;
use std::collections::HashSet;
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::reactive::{mutation_or, Natives, ReadSource};
use crate::{lock, ValueStream, VmxResult};

/// The native node of [`SelectionSet`] (R15.1): `items`, `count` and
/// `contains` read it.
const ITEMS: &str = "items";

/// Holds the keys of the selected items in selection order.
///
/// [`items`](Self::items) lists the keys, and a key selected later comes after
/// the keys selected before it. [`add`](Self::add) and [`remove`](Self::remove)
/// return `true` only when the set changed, and [`toggle`](Self::toggle)
/// returns the key's new state. [`add_range`](Self::add_range) selects each key
/// it is given, and [`replace`](Self::replace) makes its keys the whole
/// selection, in their order, with a repeated key counted once.
/// [`retain`](Self::retain) keeps the keys for which its predicate returns
/// `true`, and [`clear`](Self::clear) deselects every key.
///
/// [`changed`](Self::changed) is a hot stream without replay. Each operation
/// that changes the keys or their order emits the new items once, and an
/// operation that changes nothing emits nothing. A subscriber may change the
/// set while it receives a value; the helper finishes delivering that value to
/// every subscriber before it delivers the new one.
///
/// [`dispose`](Self::dispose) empties the set without emitting and completes
/// `changed()`. Dropping the last clone does not complete it; call `dispose` to
/// do so. Clones share one selection, and the helper is `Send + Sync`. Keys use
/// their own `Hash` and `Eq`.
///
/// ```
/// use std::sync::{Arc, Mutex};
/// use vmx::SelectionSet;
///
/// let selection = SelectionSet::new();
/// let seen = Arc::new(Mutex::new(Vec::new()));
/// let sink = Arc::clone(&seen);
/// let _subscription = selection
///     .changed()
///     .subscribe(move |items| sink.lock().unwrap().push(items));
///
/// selection.add("a");
/// selection.toggle("b");
/// selection.toggle("a");
/// assert_eq!(selection.items(), vec!["b"]);
/// assert_eq!(*seen.lock().unwrap(), vec![vec!["a"], vec!["a", "b"], vec!["b"]]);
/// ```
#[derive(Clone)]
pub struct SelectionSet<K: Hash + Eq + Clone + Send + Sync + 'static> {
    shared: Arc<SelectionShared<K>>,
}

struct SelectionShared<K: Hash + Eq + Clone + Send + Sync + 'static> {
    state: Mutex<SelectionState<K>>,
    /// The revision of `state`. It is written under the state lock and read by
    /// the emission check, which runs under the stream lock and so must not take
    /// the state lock. A newer change makes an older emission stale.
    revision: AtomicU64,
    changed: ValueStream<Vec<K>>,
    natives: Natives,
}

struct SelectionState<K> {
    /// The selected keys in selection order.
    keys: Vec<K>,
    /// The selected keys, for membership tests.
    members: HashSet<K>,
    disposed: bool,
}

impl<K: Hash + Eq + Clone> SelectionState<K> {
    /// Appends `key` to the order. The caller has checked that it is not
    /// selected.
    fn select(&mut self, key: K) {
        self.members.insert(key.clone());
        self.keys.push(key);
    }

    /// Removes `key` from the order and from the members, and moves the stored
    /// copies into `spare`. The caller has checked that `key` is selected.
    fn deselect(&mut self, key: &K, spare: &mut Vec<K>) {
        if let Some(position) = self.keys.iter().position(|stored| stored == key) {
            spare.push(self.keys.remove(position));
        }
        spare.extend(self.members.take(key));
    }
}

impl<K: Hash + Eq + Clone + Send + Sync + 'static> SelectionSet<K> {
    /// Creates an empty selection.
    pub fn new() -> Self {
        Self {
            shared: Arc::new(SelectionShared {
                state: Mutex::new(SelectionState {
                    keys: Vec::new(),
                    members: HashSet::new(),
                    disposed: false,
                }),
                revision: AtomicU64::new(0),
                changed: ValueStream::hot(Vec::new()),
                natives: Natives::default(),
            }),
        }
    }

    /// Returns the selected keys in selection order.
    pub fn items(&self) -> Vec<K> {
        self.shared.natives.track(ITEMS);
        lock(&self.shared.state).keys.clone()
    }

    /// Returns the number of selected keys.
    pub fn count(&self) -> usize {
        self.shared.natives.track(ITEMS);
        lock(&self.shared.state).keys.len()
    }

    /// Returns `true` when `key` is selected.
    pub fn contains(&self, key: &K) -> bool {
        self.shared.natives.track(ITEMS);
        lock(&self.shared.state).members.contains(key)
    }

    /// Returns the hot stream of the selected keys. It emits the new items, in
    /// selection order, once for each effective operation, and nothing when an
    /// operation changes nothing. It replays nothing to a new subscriber and
    /// completes on [`dispose`](Self::dispose).
    pub fn changed(&self) -> ReadOnlyValueStream<Vec<K>> {
        self.shared.changed.clone().into()
    }

    /// Selects `key`, which goes last in the order, and returns `true`.
    /// Returns `false`, and changes nothing, when `key` is already selected or
    /// the set is disposed.
    pub fn add(&self, key: K) -> bool {
        self.apply("SelectionSet::add", false, |state, spare| {
            if state.disposed || state.members.contains(&key) {
                spare.push(key);
                return (false, false);
            }
            state.select(key);
            (true, true)
        })
    }

    /// Deselects `key` and returns `true`. Returns `false`, and changes nothing,
    /// when `key` is not selected or the set is disposed.
    pub fn remove(&self, key: &K) -> bool {
        self.apply("SelectionSet::remove", false, |state, spare| {
            if state.disposed || !state.members.contains(key) {
                return (false, false);
            }
            state.deselect(key, spare);
            (true, true)
        })
    }

    /// Selects `key` when it is not selected, and deselects it when it is.
    /// Returns the new state: `true` when `key` is now selected. After disposal
    /// it returns `false`.
    pub fn toggle(&self, key: K) -> bool {
        self.apply("SelectionSet::toggle", false, |state, spare| {
            if state.disposed {
                spare.push(key);
                (false, false)
            } else if state.members.contains(&key) {
                state.deselect(&key, spare);
                spare.push(key);
                (false, true)
            } else {
                state.select(key);
                (true, true)
            }
        })
    }

    /// Selects each key in `keys`, in order. A key that is already selected
    /// keeps its place. The range is one operation, so it emits at most once.
    pub fn add_range(&self, keys: impl IntoIterator<Item = K>) {
        mutation_or("SelectionSet::add_range", (), || self.add_range_now(keys));
    }

    fn add_range_now(&self, keys: impl IntoIterator<Item = K>) {
        if self.is_disposed() {
            return;
        }
        // The iterator runs with no lock held.
        let keys: Vec<K> = keys.into_iter().collect();
        self.apply_now(|state, spare| {
            if state.disposed {
                spare.extend(keys);
                return ((), false);
            }
            let mut changed = false;
            for key in keys {
                if state.members.contains(&key) {
                    spare.push(key);
                } else {
                    state.select(key);
                    changed = true;
                }
            }
            ((), changed)
        });
    }

    /// Makes `keys` the whole selection, in their order. A repeated key counts
    /// once, at its first position. Emits when the keys or their order change.
    pub fn replace(&self, keys: impl IntoIterator<Item = K>) {
        mutation_or("SelectionSet::replace", (), || self.replace_now(keys));
    }

    fn replace_now(&self, keys: impl IntoIterator<Item = K>) {
        if self.is_disposed() {
            return;
        }
        // The iterator runs with no lock held.
        let mut members = HashSet::new();
        let mut next = Vec::new();
        for key in keys {
            if members.insert(key.clone()) {
                next.push(key);
            }
        }
        self.apply_now(|state, spare| {
            if state.disposed || state.keys == next {
                spare.extend(next);
                spare.extend(members);
                return ((), false);
            }
            spare.extend(std::mem::replace(&mut state.keys, next));
            spare.extend(std::mem::replace(&mut state.members, members));
            ((), true)
        });
    }

    /// Keeps the selected keys for which `keep` returns `true`, and deselects
    /// the others. `keep` runs with no lock held, on a snapshot of the keys, so
    /// it may read or change the set. Emits when a key is removed.
    pub fn retain(&self, mut keep: impl FnMut(&K) -> bool) {
        // R5.7: refused inside an evaluation frame; `keep` reads untracked.
        mutation_or("SelectionSet::retain", (), || self.retain_now(&mut keep));
    }

    fn retain_now(&self, keep: &mut dyn FnMut(&K) -> bool) {
        if self.is_disposed() {
            return;
        }
        let rejected: HashSet<K> = self.items().into_iter().filter(|key| !keep(key)).collect();
        if rejected.is_empty() {
            return;
        }
        self.apply_now(|state, spare| {
            if state.disposed {
                spare.extend(rejected);
                return ((), false);
            }
            let mut changed = false;
            let mut kept = Vec::with_capacity(state.keys.len());
            for key in std::mem::take(&mut state.keys) {
                if rejected.contains(&key) {
                    changed = true;
                    spare.push(key);
                } else {
                    kept.push(key);
                }
            }
            state.keys = kept;
            for key in rejected {
                spare.extend(state.members.take(&key));
                spare.push(key);
            }
            ((), changed)
        });
    }

    /// Deselects every key. Emits when at least one key was selected.
    pub fn clear(&self) {
        self.apply("SelectionSet::clear", (), |state, spare| {
            if state.disposed || state.keys.is_empty() {
                return ((), false);
            }
            spare.extend(std::mem::take(&mut state.keys));
            spare.extend(std::mem::take(&mut state.members));
            ((), true)
        });
    }

    /// Empties the set without emitting, and completes
    /// [`changed`](Self::changed). Afterwards the operations do nothing:
    /// `add`, `remove` and `toggle` return `false`. A second call does nothing.
    pub fn dispose(&self) {
        mutation_or("SelectionSet::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        let shared = &*self.shared;
        let emptied = {
            let mut state = lock(&shared.state);
            if state.disposed {
                return;
            }
            state.disposed = true;
            // A check that runs after this point sees a newer revision.
            shared.revision.fetch_add(1, Ordering::SeqCst);
            (
                std::mem::take(&mut state.keys),
                std::mem::take(&mut state.members),
            )
        };
        // The keys are dropped after the lock is released.
        drop(emptied);
        shared.natives.release();
        // The stream retains its last emitted items. Release them, so a kept
        // `changed()` clone does not keep them alive (as `TreeSelection` does).
        shared.changed.reset_value(Vec::new());
        shared.changed.dispose();
    }

    fn is_disposed(&self) -> bool {
        lock(&self.shared.state).disposed
    }

    /// Runs one operation under the state lock. `edit` returns the operation's
    /// result and whether the keys or their order changed, and it moves every
    /// key it drops into `spare`. A change bumps the revision, and the new items
    /// are emitted after the lock is released. `spare` is dropped then too, so
    /// a user `Drop` cannot re-enter the lock.
    ///
    /// The operation is a library mutation: refused inside an evaluation
    /// frame, where it returns `refused` (R5.7, R16.7). A change commits
    /// `items` after the lock is released and before the emission (R15.2).
    fn apply<R>(
        &self,
        operation: &str,
        refused: R,
        edit: impl FnOnce(&mut SelectionState<K>, &mut Vec<K>) -> (R, bool),
    ) -> R {
        mutation_or(operation, refused, || self.apply_now(edit))
    }

    fn apply_now<R>(
        &self,
        edit: impl FnOnce(&mut SelectionState<K>, &mut Vec<K>) -> (R, bool),
    ) -> R {
        let shared = &*self.shared;
        let mut spare = Vec::new();
        let (result, emission) = {
            let mut state = lock(&shared.state);
            let (result, changed) = edit(&mut *state, &mut spare);
            let emission = changed.then(|| {
                let revision = shared.revision.fetch_add(1, Ordering::SeqCst) + 1;
                (state.keys.clone(), revision)
            });
            (result, emission)
        };
        drop(spare);
        if let Some((items, revision)) = emission {
            shared.natives.publish(&[ITEMS], || {
                // A newer change has a higher revision, so this value is then
                // stale.
                shared
                    .changed
                    .send_if(items, || shared.revision.load(Ordering::SeqCst) == revision);
            });
        }
        result
    }
}

impl<K: Hash + Eq + Clone + Send + Sync + 'static> ReadSource for SelectionSet<K> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.shared
            .natives
            .track_read("SelectionSet", &[ITEMS], name)
    }
}

impl<K: Hash + Eq + Clone + Send + Sync + 'static> Default for SelectionSet<K> {
    fn default() -> Self {
        Self::new()
    }
}
