//! The keyed reconcile of a container's children.
//!
//! Spec: `spec/06-composite-vm.md` §4.5 (ADR-0451).

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::aggregates::has_owner;
use crate::{
    finish_with_first_failure, retain_first_failure, ConstructionStatus, FirstFailure,
    VmCollection, VmNode, VmxError, VmxResult,
};

/// The caller's functions: how a reconcile matches, creates and updates the
/// children. They run with no lock of the library held.
pub(crate) struct Callbacks<ItemKey, ChildKey, Create, Update> {
    pub(crate) item_key: ItemKey,
    pub(crate) child_key: ChildKey,
    pub(crate) create: Create,
    pub(crate) update: Update,
}

/// Makes the children of `collection` equal the snapshot `items`, matched by
/// key. `reconciling` is the collection's own flag: it refuses a second
/// reconcile while one runs. `status` reads the collection's status.
///
/// The caller has refused the call inside an evaluation frame and runs it
/// untracked. Each change below is a library mutation of the open batch.
pub(crate) fn reconcile_collection<T, I, K, C>(
    collection: &C,
    reconciling: &AtomicBool,
    status: impl Fn() -> ConstructionStatus,
    items: &[I],
    mut callbacks: Callbacks<
        impl Fn(&I) -> K,
        impl Fn(&T) -> K,
        impl FnMut(&I) -> VmxResult<T>,
        impl FnMut(&T, &I) -> VmxResult<()>,
    >,
) -> VmxResult<()>
where
    T: VmNode,
    K: Eq + Hash,
    C: VmCollection<T>,
{
    let mut pass = Pass {
        collection,
        status,
        count: 0,
        removed: Vec::new(),
    };
    pass.require_not_disposed()?;
    let _running = Running::start(reconciling)?;

    let item_keys = distinct_keys(items, &callbacks.item_key, "items")?;
    let children = collection.items();
    let child_keys = distinct_keys(&children, &callbacks.child_key, "children")?;
    // The key functions are caller code: they must not have changed the
    // collection.
    pass.count = children.len();
    pass.require_children(&children)?;

    let mut applied = Ok(());
    // A panic in a callback leaves the batch after its `Reset`; a failure of
    // the close itself comes after a failure of the pass.
    let mut closed = None;
    retain_first_failure(&mut closed, || {
        collection.batch_update(|| {
            applied = pass
                .remove_missing(children, child_keys, &item_keys)
                .and_then(|kept| {
                    pass.place(
                        items,
                        &item_keys,
                        &kept,
                        &mut callbacks.create,
                        &mut callbacks.update,
                    )
                });
        });
        Ok(())
    });
    let mut first = applied.err().map(FirstFailure::Error).or(closed);
    for child in pass.removed {
        retire(&child, &mut first);
    }
    finish_with_first_failure(first)
}

/// Ends the life of a child that a library operation removed from its
/// container: destructs it when it is Constructed, and then disposes it. A
/// child that has an owner again is skipped (spec/06 §4.5 rule 9 and §10
/// rule 4). `first` keeps the first failure.
pub(crate) fn retire<T: VmNode>(child: &T, first: &mut Option<FirstFailure>) {
    if has_owner(child) {
        return;
    }
    if child.status() == ConstructionStatus::Constructed {
        retain_first_failure(first, || child.destruct());
    }
    retain_first_failure(first, || child.dispose());
}

/// The key of each value, in order. Each key is read once (ADR-0097).
fn distinct_keys<V, K: Eq + Hash>(
    values: &[V],
    key_of: impl Fn(&V) -> K,
    kind: &str,
) -> VmxResult<Vec<K>> {
    let keys: Vec<K> = values.iter().map(key_of).collect();
    let mut seen = HashMap::with_capacity(keys.len());
    for (index, key) in keys.iter().enumerate() {
        if let Some(first) = seen.insert(key, index) {
            return Err(VmxError::InvalidArgument(format!(
                "reconcile: the {kind} at {first} and {index} have the same key"
            )));
        }
    }
    Ok(keys)
}

/// A running reconcile. Dropping it, also on a panic, lets the next one start.
struct Running<'a>(&'a AtomicBool);

impl<'a> Running<'a> {
    fn start(flag: &'a AtomicBool) -> VmxResult<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self(flag))
            .map_err(|_| VmxError::OwnershipTransactionInProgress)
    }
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The children that stay, each with its rank among them, by key.
type Kept<K, T> = HashMap<K, (usize, T)>;

/// The structural changes of one reconcile, and what the collection must hold
/// after each.
struct Pass<'a, C, S, T> {
    collection: &'a C,
    status: S,
    count: usize,
    /// The children that this pass took out of the collection, in removal order.
    removed: Vec<T>,
}

impl<T, C, S> Pass<'_, C, S, T>
where
    T: VmNode,
    C: VmCollection<T>,
    S: Fn() -> ConstructionStatus,
{
    /// Removes every child whose key is not wanted, in child order, and
    /// returns the others.
    fn remove_missing<K: Eq + Hash>(
        &mut self,
        children: Vec<T>,
        keys: Vec<K>,
        wanted: &[K],
    ) -> VmxResult<Kept<K, T>> {
        let wanted: HashSet<&K> = wanted.iter().collect();
        let mut kept = HashMap::new();
        for (child, key) in children.into_iter().zip(keys) {
            let position = kept.len();
            if wanted.contains(&key) {
                kept.insert(key, (position, child));
                continue;
            }
            self.require_at(position, &child)?;
            let removal = self.collection.remove_at(position);
            // A failing callback of the removal fails it after the child has left.
            if !self.holds(position, &child) {
                self.removed.push(child);
                self.count -= 1;
            }
            removal?;
            self.require_count()?;
        }
        Ok(kept)
    }

    /// Brings the child of each item to the item's index: a kept child or a
    /// new one.
    fn place<I, K: Eq + Hash>(
        &mut self,
        items: &[I],
        keys: &[K],
        kept: &Kept<K, T>,
        create: &mut impl FnMut(&I) -> VmxResult<T>,
        update: &mut impl FnMut(&T, &I) -> VmxResult<()>,
    ) -> VmxResult<()> {
        // The kept children, by rank, that are at their final index. The
        // others stand after the placed ones, in their old order.
        let mut settled = vec![false; kept.len()];
        let mut placed = Vec::with_capacity(items.len());
        for (index, (item, key)) in items.iter().zip(keys).enumerate() {
            let child = if let Some((rank, child)) = kept.get(key) {
                if !self.holds(index, child) {
                    let waiting = settled[..*rank].iter().filter(|settled| !**settled);
                    let source = index + waiting.count();
                    self.require_at(source, child)?;
                    self.collection.move_item(source, index)?;
                    self.require_at(index, child)?;
                }
                settled[*rank] = true;
                update(child, item)?;
                self.require_at(index, child)?;
                child.clone()
            } else {
                let child = create(item)?;
                self.require_count()?;
                self.collection.insert(index, child.clone())?;
                self.count += 1;
                self.require_at(index, &child)?;
                child
            };
            placed.push(child);
        }
        self.require_children(&placed)
    }

    /// Fails unless the collection holds exactly `expected`, in order.
    fn require_children(&self, expected: &[T]) -> VmxResult<()> {
        self.require_count()?;
        let actual = self.collection.items();
        let same = actual.len() == expected.len()
            && actual
                .iter()
                .zip(expected)
                .all(|(actual, expected)| actual.id() == expected.id());
        same.then_some(())
            .ok_or(VmxError::OwnershipTransactionInProgress)
    }

    /// Fails unless the collection is as this pass left it, with `child` at
    /// `index` (rule 6).
    fn require_at(&self, index: usize, child: &T) -> VmxResult<()> {
        self.require_count()?;
        self.holds(index, child)
            .then_some(())
            .ok_or(VmxError::OwnershipTransactionInProgress)
    }

    fn require_count(&self) -> VmxResult<()> {
        self.require_not_disposed()?;
        (self.collection.len() == self.count)
            .then_some(())
            .ok_or(VmxError::OwnershipTransactionInProgress)
    }

    fn require_not_disposed(&self) -> VmxResult<()> {
        ((self.status)() != ConstructionStatus::Disposed)
            .then_some(())
            .ok_or(VmxError::Disposed)
    }

    fn holds(&self, index: usize, child: &T) -> bool {
        self.collection
            .get(index)
            .is_some_and(|member| member.id() == child.id())
    }
}
