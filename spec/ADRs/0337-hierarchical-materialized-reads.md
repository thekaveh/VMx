# ADR 0337 — Materialized-state reads for `HierarchicalVM` without loading children

- **Status:** Accepted
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 18 §2, §4.1 and §11; `HIER-050` and `HIER-051`)
- **Extends:** [ADR-0028](0028-hierarchical-vm.md). Related:
  [ADR-0105](0105-atomic-hierarchy-attachment.md),
  [ADR-0164](0164-tree-selection-helper.md) and
  [ADR-0212](0212-batch-attachment-indexes-attached-subtrees.md), #2180.

## 1. Context

A consumer that disposes or inspects the loaded part of a `HierarchicalVM`
tree must read the materialized subtree without loading more of the tree. A
read of `Children` calls the children factory of a lazy node (chapter 18 §4),
so it cannot serve that consumer.

Every flavor keeps the materialized subtree read as a private helper. Only
Rust has a public check that says whether a node holds a child cache
(`is_children_materialized()`). The other four flavors have no public check.
Disposing a node does not dispose its children (chapter 18 §3, ADR-0105), so a
consumer disposes each node itself, and the subtree-disposal recipe in the
hierarchical family docs needs the read. A private production client keeps its
own materialization flag and its own subtree walk; the study is summarized in
`spec/proposals/2026-11-15-registered-reactive-state.md` §8.

ADR-0164 §2.2 added no `IsChildrenMaterialized` member for the tree selection
helper, because a base member can collide with a subclass member in TypeScript,
C# and Swift. The tree selection helper does not need the check, and this ADR
does not change that decision.

## 2. Decision

Every flavor makes the materialized state public with one check and one
subtree read. The names follow ADR-0006:

| Flavor     | Check                                 | Subtree read                                              |
| ---------- | ------------------------------------- | --------------------------------------------------------- |
| C#         | `IsChildrenMaterialized` (property)   | `MaterializedSubtree()`, an `IReadOnlyList<TVM>` snapshot |
| Python     | `is_children_materialized` (property) | `materialized_subtree()`, a `list[TVM]`                   |
| TypeScript | `isChildrenMaterialized` (getter)     | `materializedSubtree()`, a `TVM[]`                        |
| Swift      | `isChildrenMaterialized` (property)   | `materializedSubtree()`, a `[TVM]`                        |
| Rust       | `is_children_materialized()` (exists) | `materialized_subtree()`, a `Vec<Self>`                   |

Rust keeps `is_children_materialized()` and changes its doc comment to state
rule 1. Its subtree read stays under the topology gate. Neither read is a
structural operation, so the re-entry rule of chapter 18 §4 and the refusals of
chapter 18 §7.1 do not apply to them.

The reads follow these rules. Chapter 18 §4.1 states the same rules:

1. `IsChildrenMaterialized` is true if and only if the node holds a child cache:
   false before the first read, after `InvalidateChildren`, and after a rejected
   hydration.
1. `MaterializedSubtree()` returns the node first, then its materialized
   descendants in the `walk` order of chapter 18 §9, as a new list on each call.
   A later structural change does not change a list returned before.
1. Neither read calls a children factory, constructs a node or publishes a
   message. A change of `IsChildrenMaterialized` publishes nothing of its own:
   hydration stays silent (chapter 18 §4), and invalidation publishes only the
   `Children` change (chapter 18 §5).
1. A disposed node answers both reads, and its disposed descendants are in the
   list.

The private helper that `AttachMany` uses becomes the public subtree read in
each flavor. Its callers keep their results.

> **Note (#2180 follow-up).** The sentence "Its callers keep their results" is
> not exact for C# and Python. Their helper was a lazy walk, so a `keyOf` or
> `parentKeyOf` callback that materialized children during the walk extended
> it. `AttachMany` now walks a list: the subtree that is materialized when the
> walk starts. TypeScript, Swift and Rust already walked a snapshot. In
> TypeScript and Python, `attachMany` calls a private walk, so a subclass
> override of the public read does not change batch attachment.

## 3. Consequences

- A consumer can dispose or inspect the loaded part of a tree without calling a
  children factory and without its own materialization flag or walk.

- A member that a subclass declares with one of these names collides with the
  base member in TypeScript, C# and Swift. This risk is accepted. Chapter 18 §2
  already has base members of this kind (`AttachMany` and
  `ParkedAttachCount`), and Rust already has `is_children_materialized()`.

  > **Note (#2180 follow-up).** The collision also exists in Python: a subclass
  > member named `is_children_materialized` or `materialized_subtree` shadows
  > the base member.

- The reads publish no channel of their own. Tracking them as native nodes
  (proposal R15.1, #1580) belongs to later work on node-local structure
  notifications.

- The new IDs are `HIER-050`, the check, and `HIER-051`, the subtree read. The
  existing `HIER` IDs keep their behavior.

- This ADR does not bump the spec version. Version 3.30.0 is the current
  version in `spec/VERSION`.

## 4. Rejected alternatives

- **A materialized-only walk in chapter 13, next to `walk` and `find`.** It
  would be a second tree utility for one read that the node can answer itself.
- **Only a subtree read, without the check.** A materialized subtree of one node
  is the same list whether the node holds an empty child cache or none, so a
  consumer cannot tell the two apart without the check.
- **Keeping the reads private.** Each consumer keeps its own flag and walk, and
  the recipe reads `Children`, which builds levels that were never shown.
