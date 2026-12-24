# ADR 0435 — No tree-inherited value helper; read the value through `Path`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0164](0164-tree-selection-helper.md), #100, #1659, #1687.

## 1. Context

A tree-inherited value combines the state of a node with the value of its parent. An example
is "shown when this node and every ancestor are visible". `HierarchicalVM`
([chapter 18](../18-hierarchical-vm.md)) has no helper for such a value.

#1659 asked for a cached helper, once a consumer needs one. None was found. The only named
use is the scene package of #1687, which has no code. The notes showcase asks one question
about ancestors, and it is not an inherited value.

## 2. Decision

1. VMx ships no helper for tree-inherited values, and `HierarchicalVM` gets no member for
   them.
1. An application reads the value through `Path`, with one step per ancestor. The hierarchical
   family page has a checked recipe.
1. An application that shows the value reads it again when a node on the path changes its own
   value or its `Parent`. When an ancestor moves, only that ancestor announces it (chapter 18
   §7), so the application follows every node on the path.
1. Reopen this decision when a consumer measures this read as too slow for the depth and the
   read rate of its tree, with numbers.

## 3. Consequences

- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A cached helper on the root of the tree.** It needs a rule for each kind of message, in
  five flavors, and has no consumer.
- **One `DerivedProperty` for each node.** Its sources are fixed when it is built
  ([chapter 15 §2](../15-derived-properties.md)), so a move needs new wiring. One change at the
  root would also compute every descendant again.
- **New members on `HierarchicalVM`.** ADR-0164 §4 rejects new members on the tree node,
  because they can collide with the members of a subclass.
