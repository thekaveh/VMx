# ADR 0441 — No active-path helper beside `TreeSelection`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0164](0164-tree-selection-helper.md),
  [ADR-0373](0373-no-streaming-resource-type.md),
  [ADR-0433](0433-no-hierarchical-batch-scope-or-membership-source.md), #1712.

## 1. Context

A chat conversation with edits is a tree of messages, and a trace of tool calls is a tree of
steps. #1712 asked for recipes, and whether an active-path helper should join
`TreeSelection` ([chapter 18 §10](../18-hierarchical-vm.md)). Such a helper would publish the
list from the root to the current leaf, the position of a node among its siblings, and the
leaf last shown in each branch.

No known consumer uses `HierarchicalVM` for either tree. The helper is also short application
code. The list is the `path` of the current node. A position is an index among the children of
the parent. A map keeps the last message shown below each message. ADR-0164 already rejected
new members on `HierarchicalVM`, because they collide with members of its subclasses.

## 2. Decision

1. VMx adds no active-path helper. `HierarchicalVM` and `TreeSelection` keep their surface.
1. A conversation view-model keeps the thread, the positions and the remembered leaves
   itself. It publishes its thread on each `currentChanged`.
1. A trace attaches step records with `attachMany` and the `park` policy, in any order. A
   later record for a known id sets a property of the existing node.
1. The checked recipes "Tool-Call Traces" and "Branching Conversations" on the hierarchical
   family page show rules 2 and 3.
1. Reopen this decision when a consumer ships a branching tree view on `HierarchicalVM` and
   shows its code.

## 3. Consequences

- No library code, spec chapter, conformance ID or public API changes.
- A trace that needs subtree totals computes them itself, because VMx has no membership
  source for tree nodes (ADR-0433).

## 4. Rejected alternatives

- **An `ActivePath` helper in five flavors.** It adds a type, conformance IDs and API
  baselines for about 30 lines of application code, with no consumer.
- **An observable path on `TreeSelection`.** It changes a surface that `HIER-033` to
  `HIER-040` cover, for one recipe.
- **A recipe for the message composer or the streamed message.** The form page and the
  streamed-results recipe (ADR-0373) already show them.
- **Copies of the recipes in other flavors.** The types are the same in every flavor, with
  the names of that flavor.
