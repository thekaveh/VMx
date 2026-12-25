# ADR 0434 — No keyed index or reconcile for `HierarchicalVM`; reload by key with a recipe

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0088](0088-hierarchical-batch-attachment.md),
  [ADR-0164](0164-tree-selection-helper.md),
  [ADR-0212](0212-batch-attachment-indexes-attached-subtrees.md),
  [ADR-0432](0432-hierarchical-children-stay-append-only.md),
  [ADR-0433](0433-no-hierarchical-batch-scope-or-membership-source.md), #578, #1657.

## 1. Context

`HierarchicalVM` ([chapter 18](../18-hierarchical-vm.md)) has no lookup by key. `AttachMany`
attaches detached nodes by key. It builds its key index again on each call: on a tree of 1,001
nodes, one call with one new node read 1,002 keys (measured on Python for #1657). It never
updates a node that it already knows.

The TypeScript notes showcase reloads its tree by building every node again, so the selection
clears. #1657 asked for a key index that stays with the tree, and for an operation that applies
a keyed snapshot. #578 asks the same for flat collections.

No known consumer mirrors keyed records into a `HierarchicalVM`.

## 2. Decision

1. VMx adds no persistent key index and no reconcile operation for trees. `AttachMany` keeps
   its index per call and its rule that a known node is never replaced.
1. A consumer keeps its own map from key to node. It applies a full snapshot with the checked
   recipe on the hierarchical family page.
1. The recipe follows these rules:
   - The consumer owns the map and releases it with the tree. The nodes have an empty children
     factory, so no unloaded subtree hides a key.
   - A known key keeps its node, and the consumer updates the node's own properties. A changed
     parent key moves the node with `AddChild`. A missing key is removed, then disposed. A
     record whose parent is not in the snapshot stays detached.
   - The recipe places parents before their children. A snapshot in which a parent and a child
     change places is therefore valid. A snapshot with a parent cycle is refused before any
     change.
   - Siblings keep their order. ADR-0432 has a recipe that reorders them.
   - A `TreeSelection` follows a moved node and clears when its node is removed.
   - An unchanged snapshot publishes no message.
1. Reopen this decision when a consumer mirrors keyed data into a `HierarchicalVM`, with its
   code.

## 3. Consequences

- No library code, spec chapter, conformance ID or public API changes.
- The notes showcase keeps its rebuild.

## 4. Rejected alternatives

- **A key index that follows the tree messages.** A children factory attaches nodes silently
  and an invalidation detaches them silently (chapter 18 §4 and §5), so the index would miss
  both.
- **A `reconcileTree` helper in five flavors.** It needs new conformance IDs, and no consumer
  needs it. "Update" also means something different in each application, because the model of a
  node is read-only.
- **An `AttachMany` index that is kept between calls.** It changes the contract of ADR-0088 and
  ADR-0212, and it misses the same silent changes.
