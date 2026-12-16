# ADR 0281 — Batch attachment: parked-item ownership and the report of a resent instance

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 18 §6; chapter 12 `HIER-047` and `HIER-048`)
- **Amends:** [ADR-0088](0088-hierarchical-batch-attachment.md) (its same-key rule). Related: [ADR-0212](0212-batch-attachment-indexes-attached-subtrees.md), #1880, #1929.

## 1. Context

`AttachMany` (chapter 18 §6) retains a missing-parent item on the structural root's parked
list, and `ParkedAttachCount` reads that list. Two defects follow. First, the attach path
never moves a parked list: when a structural root that has parked items becomes a child,
the items stay on the old list, which the root no longer owns. Both parked counts then read
0 and the item is never retried. Second, an item that the caller sends again in the same
batch is reported at once in `added`, `duplicates` and `rejections`, so a consumer that
disposes rejected items would dispose a node that is now in the tree.

## 2. Decision

1. **Rule 1: a root that gains a parent hands its parked items to the new structural root.**
   When `AddChild` or `ReparentChild` links a child that is a structural root with parked
   items, the attach path, after the link succeeds and before the tree-structure notification,
   appends the child's parked items, in order, to the parked list of the receiver's
   structural root, and clears the child's list. A failed link moves nothing. A batch that
   rolls an attach back as `AttachmentFailed` returns the moved items to the candidate, in
   order. Items that move during a batch wait for the next batch, as factory children do, and
   an item that the same batch attaches leaves the parked list, so no stale copy is counted.
1. **Rule 2: a resent parked instance is reported once, by its candidate.** When an incoming
   item is the same instance as the candidate that holds its key, the batch skips it with no
   report. That instance is reported once, by its candidate, in `added` or in its own
   rejection. A different instance with the same key stays a `DuplicateBatchKey` duplicate.
   A second copy of one instance in the new input is skipped the same way.

**Why:** rule 1 keeps every parked item on the one list that a batch and `ParkedAttachCount`
read, so no item is lost silently. It runs once at link time, with no scan of every node on
every batch. Rule 2 keeps the result truthful. Both rules keep `HIER-025` (an item already in
the tree stays `DuplicateExistingKey`) and `HIER-029` (every non-added active item has one
rejection, and rollback is atomic).

## 3. Consequences

- After a root gains a parent, `ParkedAttachCount` reads the same value on the root and on
  its new structural root: the one parked list.
- A resent instance appears in `added` once, and never in `duplicates` or `rejections`.
- Public signatures do not change; only private members change.

## 4. Rejected alternatives

- Option B: every batch and count collects the parked lists of all materialized nodes. It
  costs a full scan per call, and two roots could each retry one item.
- Option C: `AddChild` refuses a root that has parked items. It breaks ordinary hydration, and
  it does not meet the count criterion.
