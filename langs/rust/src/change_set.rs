//! Keyed change marks that coalesce until the host takes them.
//!
//! Spec: `spec/21-collections.md` §10; ADR-0309. The set publishes nothing on a
//! message hub, observes no source, and keeps no values or history.

use crate::ReadOnlyValueStream;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};

use crate::reactive::{library_operation, mutation_or, Natives, OperationKind, ReadSource};
use crate::{lock, ValueStream, VmxResult};

/// The native node of [`ChangeSet`] (R15.1): `count` and `is_empty` read it.
const COUNT: &str = "count";

/// The kind of pending change of one key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Added,
    Changed,
    Removed,
}

/// The pending state of one key: its kind, and the sequence number that fixes
/// its position in the set's order.
struct State<K> {
    entries: HashMap<K, (Kind, u64)>,
    next_sequence: u64,
    disposed: bool,
}

/// The changes taken from a [`ChangeSet`], each list in the set's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeSetDiff<K> {
    /// Keys marked added since the last take.
    pub added: Vec<K>,
    /// Keys marked changed since the last take.
    pub changed: Vec<K>,
    /// Keys marked removed since the last take.
    pub removed: Vec<K>,
}

/// Collects keyed change marks between two [`take`](Self::take) calls, so that
/// a host does one expensive action, such as one redraw, for many changes
/// (spec/21 §10, ADR-0309).
///
/// Each key holds at most one pending kind. Marks of one key combine by the
/// table in spec/21 §10.1: an added key marked removed leaves the set, and a
/// removed key marked added becomes changed. A key that enters the set takes
/// the end of the order; a key that changes kind keeps its place.
///
/// [`take`](Self::take) returns the pending changes and empties the set. A mark
/// made after it returns belongs to the next take. [`pending`](Self::pending)
/// is a hot stream that emits once each time a mark makes an empty set
/// non-empty; the host subscribes to it to schedule one flush (chapter 11 §6.3).
///
/// Clones share one set. Every method is safe from any thread. `pending` emits
/// on the marking thread after the internal lock is released.
///
/// ```
/// use vmx::ChangeSet;
///
/// let set = ChangeSet::new();
/// set.mark_changed(1);
/// set.mark_changed(2);
/// set.mark_removed(1);
/// assert_eq!(set.count(), 2);
///
/// let diff = set.take();
/// assert_eq!(diff.changed, vec![2]);
/// assert_eq!(diff.removed, vec![1]);
/// assert!(set.is_empty());
/// ```
#[derive(Clone)]
pub struct ChangeSet<K: Hash + Eq + Clone + Send + 'static> {
    state: Arc<Mutex<State<K>>>,
    pending: ValueStream<()>,
    natives: Natives,
}

impl<K: Hash + Eq + Clone + Send + 'static> ChangeSet<K> {
    /// Creates an empty set.
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                entries: HashMap::new(),
                next_sequence: 0,
                disposed: false,
            })),
            pending: ValueStream::hot(()),
            natives: Natives::default(),
        }
    }

    /// Returns the number of keys with a pending change.
    pub fn count(&self) -> usize {
        self.natives.track(COUNT);
        lock(&self.state).entries.len()
    }

    /// Returns `true` when no key has a pending change.
    pub fn is_empty(&self) -> bool {
        self.count() == 0
    }

    /// Returns the hot stream that emits when a mark makes the empty set
    /// non-empty. It does not replay, and it completes on [`dispose`](Self::dispose).
    pub fn pending(&self) -> ReadOnlyValueStream<()> {
        self.pending.clone().into()
    }

    /// Records that `key` was added since the last take.
    pub fn mark_added(&self, key: K) {
        self.mark(key, Kind::Added);
    }

    /// Records that `key` was changed since the last take.
    pub fn mark_changed(&self, key: K) {
        self.mark(key, Kind::Changed);
    }

    /// Records that `key` was removed since the last take.
    pub fn mark_removed(&self, key: K) {
        self.mark(key, Kind::Removed);
    }

    /// Returns the pending changes in the set's order and empties the set.
    pub fn take(&self) -> ChangeSetDiff<K> {
        let refused = ChangeSetDiff {
            added: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
        };
        // R5.7, R16.7: refused inside an evaluation frame, where it takes
        // nothing.
        mutation_or("ChangeSet::take", refused, || self.take_now())
    }

    fn take_now(&self) -> ChangeSetDiff<K> {
        // Moving the map out lets the keys be consumed after the lock is released.
        let entries = std::mem::take(&mut lock(&self.state).entries);
        // R15.2: emptying a non-empty set changes `count`.
        if !entries.is_empty() {
            self.natives.commit(&[COUNT]);
        }
        let mut ordered: Vec<(u64, Kind, K)> = entries
            .into_iter()
            .map(|(key, (kind, sequence))| (sequence, kind, key))
            .collect();
        ordered.sort_unstable_by_key(|entry| entry.0);

        let mut diff = ChangeSetDiff {
            added: Vec::new(),
            changed: Vec::new(),
            removed: Vec::new(),
        };
        for (_, kind, key) in ordered {
            match kind {
                Kind::Added => diff.added.push(key),
                Kind::Changed => diff.changed.push(key),
                Kind::Removed => diff.removed.push(key),
            }
        }
        diff
    }

    /// Clears the pending changes and completes [`pending`](Self::pending).
    /// Later marks do nothing, and a second call does nothing.
    pub fn dispose(&self) {
        mutation_or("ChangeSet::dispose", (), || self.dispose_now());
    }

    fn dispose_now(&self) {
        let cleared = {
            let mut guard = lock(&self.state);
            if guard.disposed {
                return;
            }
            guard.disposed = true;
            std::mem::take(&mut guard.entries)
        };
        drop(cleared);
        self.natives.release();
        self.pending.dispose();
    }

    /// One mark, a library mutation: refused inside an evaluation frame,
    /// where it changes nothing (R5.7, R16.7). A mark that adds or removes a
    /// key commits `count` before the `pending` send (R15.2).
    fn mark(&self, key: K, mark: Kind) {
        mutation_or("ChangeSet::mark", (), || self.mark_now(key, mark));
    }

    fn mark_now(&self, key: K, mark: Kind) {
        // A key the set does not keep is dropped after the lock is released, so a
        // user `Drop` that marks this set cannot deadlock on the lock.
        let (became_non_empty, removed) = {
            let mut guard = lock(&self.state);
            let State {
                entries,
                next_sequence,
                disposed,
            } = &mut *guard;
            if *disposed {
                return;
            }
            let was_empty = entries.is_empty();
            match entries.get(&key).map(|(kind, _)| *kind) {
                None => {
                    entries.insert(key, (mark, *next_sequence));
                    *next_sequence += 1;
                    (was_empty, None)
                }
                Some(previous) => match coalesce(previous, mark) {
                    Some(next) => {
                        if let Some(entry) = entries.get_mut(&key) {
                            entry.0 = next;
                        }
                        return;
                    }
                    None => (false, entries.remove_entry(&key).map(|(stored, _)| stored)),
                },
            }
        };
        // An insert or a removal changed `count`; a new kind did not.
        self.natives.commit(&[COUNT]);
        drop(removed);
        if became_non_empty {
            library_operation(OperationKind::Publication, || self.pending.send(()));
        }
    }
}

impl<K: Hash + Eq + Clone + Send + 'static> ReadSource for ChangeSet<K> {
    fn track_read(&self, name: &str) -> VmxResult<()> {
        self.natives.track_read("ChangeSet", &[COUNT], name)
    }
}

impl<K: Hash + Eq + Clone + Send + 'static> Default for ChangeSet<K> {
    fn default() -> Self {
        Self::new()
    }
}

/// The pending kind after `mark` on a key whose pending kind is `previous`, or
/// `None` when the key leaves the set (spec/21 §10.1).
fn coalesce(previous: Kind, mark: Kind) -> Option<Kind> {
    match (previous, mark) {
        (Kind::Added, Kind::Removed) => None,
        (Kind::Added, _) => Some(Kind::Added),
        (Kind::Changed, Kind::Removed) => Some(Kind::Removed),
        (Kind::Changed, _) => Some(Kind::Changed),
        (Kind::Removed, Kind::Added) => Some(Kind::Changed),
        (Kind::Removed, _) => Some(Kind::Removed),
    }
}

#[cfg(test)]
mod tests {
    use super::ChangeSet;
    use std::thread;

    #[test]
    fn four_threads_marking_distinct_keys_are_all_in_one_take() {
        let set = ChangeSet::new();
        let handles: Vec<_> = (0..4u32)
            .map(|thread_index| {
                let set = set.clone();
                thread::spawn(move || {
                    for key in 0..1_000u32 {
                        set.mark_changed(thread_index * 1_000 + key);
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(set.count(), 4_000);
        let diff = set.take();
        assert_eq!(diff.changed.len(), 4_000);
        assert!(diff.added.is_empty() && diff.removed.is_empty());
        assert!(set.is_empty());
    }
}
