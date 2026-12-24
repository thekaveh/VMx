# ADR 0451 — A keyed reconcile applies a snapshot to a composite or a group in one batch

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 06 §4.5; chapter 01 §1.4; chapter 12 §20; `COMP-067`..`COMP-069`)
- **Extends:** [ADR-0085](0085-shared-vm-collection-move.md)
- **Related:** [ADR-0089](0089-observable-list-replace-all.md),
  [ADR-0097](0097-keyed-serviced-observable-collection.md),
  [ADR-0224](0224-failed-population-disposes-unowned-candidates.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  [ADR-0266](0266-batch-reset-and-nested-publication.md),
  [ADR-0285](0285-disposed-containers-refuse-membership-changes.md),
  [ADR-0309](0309-change-set-keyed-coalescing.md),
  [ADR-0434](0434-no-keyed-tree-index-or-reconcile.md), #578, #390, #1657, #2498, #2796.

## 1. Context

Live data arrives as a new snapshot of items. A view needs the same child instances as
before, because a bound row, its commands and its selection belong to the instance. VMx had
no operation that applies such a snapshot to a container. Each consumer wrote the pass by
hand: an index by key, then removals, additions, moves and updates inside a batch.

Four consumers show the pass. A grid keeps its own index of ids. A TypeScript layer list
rebuilds its whole composite for each insert, remove and move. A Vue client has three
versions of 13 to 17 lines. A game sidebar runs it for each simulation tick, and its version
never removes a child.

The operations that the pass needs exist: `Insert`, `Move`, indexed removal and the batch
with its one `Reset` (ADR-0085, ADR-0266). The spec did not say what happens to a removed
child. A removal does not end its life (chapter 06 §5.1), and the consumers that remove a
child dispose it.

## 2. Decision

Every flavor adds a keyed reconcile as a helper over the shared VM collection capability.
Neither that capability nor `ICompositeVM<VM>` gets a member. Chapter 06 §4.5 states the
signatures, the errors and the ten rules. In short:

1. Every key is read once, before the first change. A duplicate key of two items or of two
   children, and a disposed collection, fail there.
1. One reconcile of a collection runs at a time.
1. All changes run in one batch, so there is one `Reset`, or none when the members and their
   order stay.
1. Children without an item leave first, in child order.
1. Then each item, in order, moves and updates its child, or creates and inserts one.
1. After each callback and each change, the helper checks that nothing else changed the
   collection.
1. The batch publishes as usual.
1. A failure stops the pass and keeps the changes made so far. The caller sees the first
   failure.
1. After the batch, each removed child is destructed when it is `Constructed`, and disposed.
1. On success the children are those of the items, in order, and `Current` stays unless its
   child was removed.

### 2.1 Points that needed a decision

1. **Removal by index.** The pass knows the index of the child that it removes and of the
   child that it moves, so it searches the collection for neither. It compares the instance
   at that index first. The work is then linear, beside the cost of the collection's own
   changes. The number of moves is not minimal, because one `Reset` covers them all.
1. **A last check of all children.** The checks after each callback see the count and one
   index. A callback can replace a child that is already in place. The comparison at the end
   finds that, so a call that returns always has the result of rule 10.
1. **A removal that fails after its commit.** `OnCurrentChanged` can raise when a removal
   clears `Current`. The child has left the collection then, so the helper disposes it.
1. **A removed child with an owner.** `create` can return a removed child again, and a
   callback can move one to another container. The helper disposes only a child that has no
   owner, by the check that the cleanup of a failed population uses (ADR-0224).
1. **A refused child.** The helper does not dispose a child that `create` returned and the
   collection refused. `create` can return a view-model that lives elsewhere, and only the
   caller knows that. The modeled composite does dispose it (ADR-0286), because it calls
   the projector only to fill itself.
1. **Decorators.** A forwarding decorator and its composite are one collection for rule 2,
   because they are one ownership identity (ADR-0123).
1. **Background children.** The helper does not wait for a background destruct hook, because
   TypeScript cannot wait and the other flavors would block. So the disposal can supersede a
   hook that has not started, as a `destruct()` and a `dispose()` in a row do today.
1. **Rust panics.** A panic of a callback resumes after the `Reset` and after the removed
   children are disposed, as a projector's panic does (ADR-0288).
1. **Swift refusals.** `insert(_:at:)` and `removeAt(_:)` cannot throw. For a composite and a
   group, the helper uses their `Result` forms, so the caller sees the real
   `ContainerOwnershipError`, for example the failed construct of a new child.
1. **Registered reactive state.** A reconcile inside an evaluation frame is refused before it
   reads a key, as the other operations of a container are. Its own reads are untracked. The
   changes settle once, when the batch closes. The helper opens no `change` scope around
   `update`, so the writes of `update` settle as they happen.

## 3. Consequences

- The change is additive. No existing member, message or ID changes.
- `GroupVM` uses the same helper. #2796 adds its chapter 07 section and its `GRP` ID.
- A consumer that holds a `ChangeSet` applies it to its own map and reconciles the values of
  the map.
- Without `AutoConstructOnAdd(true)`, a new child stays `Destructed`, as after any insert.
- A child whose key differs from the key of its item, for example because `update` did not
  write it, is removed and created again by the next reconcile.

## 4. Rejected alternatives

- **An operation that takes upserts and deletes.** `ChangeSet` already gives a consumer the
  keyed difference (ADR-0309).
- **A lookup by key first.** It is one line over the children, and the reconcile removes the
  searches that asked for it.
- **Detach the removed children only.** The known consumers that remove a child dispose it,
  and a detached `Constructed` child keeps its subscriptions.
- **A member of `ICompositeVM` or of the shared capability.** It breaks every class outside
  VMx that implements them.
- **Undo the pass after a failure.** The callbacks are caller code. The helper cannot undo an
  `update`, and it cannot bring back a destructed child.
- **Refuse every change of the collection while a callback runs.** The containers would need a
  new state for one helper. The checks find such a change.
