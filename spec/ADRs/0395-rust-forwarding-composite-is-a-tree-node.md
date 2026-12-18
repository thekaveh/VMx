# ADR 0395 — Rust ForwardingCompositeVm lists the wrapped composite's children in tree walks

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 13 §4; no conformance ID changes)
- **Extends:** [ADR-0207](0207-rust-filtered-views-and-heterogeneous-tree-walks.md) §2.3.
- **Related:** [ADR-0205](0205-rust-container-children-forwarding-composite-and-hub-settle.md), #2312, #2390.

## 1. Context

ADR-0207 §2.3 lists the Rust types whose children a walk lists. #2312 made `ForwardingCompositeVm` implement
`TreeNode` by listing the children of the composite it wraps, so a walk crosses it. Chapter 13 §4 does not name
the type, and a reader cannot tell from the chapter that a walk crosses a Rust forwarding composite.

## 2. Decision

1. **Forwarding composite.** `ForwardingCompositeVm` implements `TreeNode`. It lists the children of the composite
   it wraps, so `walk`, `walk_expanded` and `find` cross the decorator into that composite's children. The
   decorator has the wrapped composite's id, so a walk lists one node for the pair, followed by the wrapped
   composite's children.

Rejected:

- Excluding the type from §4 in this ADR: the code already crosses it, and a test pins it.
- Editing ADR-0207 §2.3 in place: an accepted ADR records a decision as of its date.
- A conformance ID: the walk rules of chapter 13 §2 already apply to every node, and the Rust test exists.

## 3. Consequences

- Chapter 13 §4 names the type. No code change: #2312 shipped it.
- The Rust test `forwarding_composite_decorator_is_a_tree_node_whose_children_walk` pins the behavior.
- The other flavors already walk through their forwarding composites, so ADR-0009 is unchanged.
