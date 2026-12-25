# ADR 0432 — `HierarchicalVM` children stay append-only; reorder with a recipe

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0085](0085-shared-vm-collection-move.md),
  [ADR-0105](0105-atomic-hierarchy-attachment.md),
  [ADR-0164](0164-tree-selection-helper.md), #1655.

## 1. Context

`HierarchicalVM` ([chapter 18](../18-hierarchical-vm.md)) appends a new child. It has no
member that inserts a child at an index or moves a child among its siblings. The flat
containers have both, with an atomic move (ADR-0085). #1655 asked whether the tree should
get them.

A consumer can reorder siblings with a removal and an addition. #1655 measured that on
Python: one move sent eight hub messages. When the moved node was the current node of a
`TreeSelection`, the removal cleared the selection. No VMx example reorders the children of a
tree node, and no known consumer of the hierarchy does.

## 2. Decision

1. `HierarchicalVM` gets no insert or move member, and `TreeStructureChange` keeps its three
   kinds.
1. A consumer reorders siblings with the checked recipe on the hierarchical family page. The
   recipe checks the index before it changes anything. It removes the siblings from the first
   changed position on, adds them back in the new order, and selects the current node again.
1. Reopen this decision when a consumer reorders siblings so often that the messages matter,
   with numbers. The ADR that reopens it also decides the shape of the message.

## 3. Consequences

- No library code, spec chapter, conformance ID or public API changes.
- An exhaustive `match` in Rust or `switch` in Swift over `TreeStructureChange` stays valid.

## 4. Rejected alternatives

- **`InsertChild` and `MoveChild` with a new `Moved` kind.** The new kind breaks source code in
  Rust and Swift, and the members need new conformance IDs in five flavors. No consumer needs
  them.
- **The same members, published as `Reparented` with an index.** `Reparented` means that the
  parent changed (chapter 18 §7), so a subscriber would misread a move.
- **The same members, published as `Removed` and `Added`.** Subscribers would learn nothing
  more than from the recipe, while five flavors would gain API.
