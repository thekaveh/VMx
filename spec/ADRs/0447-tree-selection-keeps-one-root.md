# ADR 0447 — `TreeSelection` keeps one root; several roots share a hidden root

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 18 §10; no conformance ID)
- **Related:** [ADR-0088](0088-hierarchical-batch-attachment.md),
  [ADR-0164](0164-tree-selection-helper.md), #1673, #2283.

## 1. Context

`TreeSelection` holds one current node of one tree. Its constructor takes one root, and it
refuses a node whose parent links do not reach that root (ADR-0164). The canvas of the
Tableau application is a forest: several top-level nodes with no common parent. #2283 asked
whether the helper should get a forest scope.

A pattern for this case already ships. The TypeScript and Python Notes Showcases build a
hidden root node, put the top-level notebooks under it and construct their `TreeSelection` on
it. VMx also leaves the roots of a forest to the application in other places, such as batch
attachment (ADR-0088).

## 2. Decision

1. A `TreeSelection` has exactly one root. VMx adds no forest scope.
1. An application with several top-level nodes adds them as children of one hidden root node
   and constructs the helper on that root.
1. The view-model that owns the selection refuses the hidden root as a current value and
   lists the children of the hidden root as its roots.
1. When the top-level nodes cannot share a parent, the application keeps one helper for each
   root and clears the others when one of them selects.

## 3. Consequences

- `HIER-033` to `HIER-040` do not change, and neither does any code or public API.
- `Path` and `Depth` of a node count the hidden root. A breadcrumb or an indentation skips it.
- Chapter 18 §10 and the hierarchical family page name the pattern.

## 4. Rejected alternatives

- **A set of roots on `TreeSelection`.** It needs new members in five flavors, a rule for a
  root that leaves the forest, and new conformance IDs, for one application that can use a
  hidden root.
- **A separate `ForestSelection` type.** It repeats the same rules in a second type.
- **A composite of roots as the scope.** A `CompositeVM` is not a tree node, so the parent
  links of a node never reach it.
