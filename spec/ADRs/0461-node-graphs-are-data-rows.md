# ADR 0461 — Node graphs are data rows; VMx ships no node-graph view-model family

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0005](0005-drop-virtualization-from-core.md),
  [ADR-0036](0036-v2.4-platform-and-theming.md),
  [ADR-0107](0107-atomic-container-ownership-transfer.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  [ADR-0368](0368-undo-redo-history-is-a-recipe.md),
  [ADR-0426](0426-view-state-stays-an-application-concern.md), #1701, #1702, #1703, #1704,
  #1705, #1706, #1707, #1708, #1709, #1967.

## 1. Context

A node graph has nodes, ports, edges and groups that open and close. #1701 asked for an opt-in
view-model family for it, and #1702 to #1709 asked for its parts: a projection, layout and
viewport state, annotations, loading by group, edits with undo, a diff and a neural-network
package.

The demand is one private TypeScript application, and its network view is a flat list without a
node or edge type. No second consumer is known. ADR-0036 kept such a host-app concern out of
the core library.

A view-model for each node also costs time. One construct and dispose cycle in TypeScript takes
about 48 µs (the median in the benchmark baseline of 2026-12-02), so 50,000 nodes would take
about 2.4 seconds. An edge joins two nodes, but a component has at most one owning container
(ADR-0107). Edges as data need no owner.

## 2. Decision

1. VMx ships no node-graph family, scenario contract or package. Nodes, ports, edges and groups
   are data rows, as the page "Choosing A Type" defines them (§6.2.2.5).
1. A graph view uses one view-model. Its model holds the immutable graph, the expanded group
   ids, the visible graph and the selection. A group is a node that other nodes name as their
   one `parent`. Ports are fields of the node or edge data.
1. The visible graph is a pure function of the graph and the expanded ids (#1702). This is a
   recipe, not a spec rule:
   - A node shows when every group above it is expanded.
   - An edge end inside a collapsed group moves to the outermost collapsed group. An edge that
     moves and then has both ends on one node is hidden. A self-loop of a shown node stays.
   - Edges with the same two shown ends merge, with their ids in model order.
   - An edge with an end that is not in the graph is not drawn, and a node whose parent is not
     in the graph shows at the top level. A parent cycle is refused before any change.
1. The graph creates no view-model for each node. A node-level view-model, such as an inspector
   of the selected node, is a member of the graph view-model and follows its node through its
   model. `walk` never yields graph nodes. Members follow ADR-0236.
1. An edit replaces the whole graph in one change, and it clears the selection of a removed
   node. Undo keeps earlier graphs, as the recipe of ADR-0368 does. VMx ships no graph patches
   and no graph history (#1707).
1. Geometry stays in the view (#1703, #1704): node sizes, positions, layout engines, pan, zoom
   and the minimap ([chapter 00 §2](../00-overview.md), ADR-0005). So do rendering, hit tests
   and gestures. An application that restores pan and zoom stores them itself (ADR-0426).
1. Annotations are fields of the node and edge data. The value of a group is a reduction over
   the records of its members, which the application writes (#1705).
1. A graph that loads groups on demand keeps its own loader state, for example one
   `AsyncResourceVM` for each expanded group, and merges the loaded records into the graph. The
   children factory of `HierarchicalVM` stays synchronous (#1706).
1. A structural diff of two graphs (#1708) is application code. So are a neural-network
   vocabulary, importers and the roll-up of repeated blocks (#1709). A rolled-up block is one
   record with a repeat count.
1. The checked TypeScript recipe "Node Graphs" on the page "Choosing A Type" (§6.2.2.6) shows
   rules 2 to 5.
1. Reopen this decision when two consumers ship graph view-models of the same shape and show
   their code.

## 3. Consequences

- "Choosing A Type" gains the recipe, which runs as
  `langs/typescript/tests/unit/nodeGraphRecipe.test.ts`.
- This record also decides #1702 to #1709.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **An opt-in family in five flavors.** It has one possible consumer, which uses a flat list.
- **A scenario contract, as ADR-0036 has for the theme.** It needs scenario IDs and an example
  application for one private consumer.
- **One view-model for each node, or groups on `HierarchicalVM`.** Each node then runs a
  lifecycle, and the application manages the lifetime of each child
  ([chapter 18 §3](../18-hierarchical-vm.md)).
- **Projection rules with a shared fixture (#1702).** It means five implementations of one
  short pure function.
- **Layout and viewport state (#1703, #1704).** A view-model cannot reach the viewport.
- **Types for annotations, graph sources, patches, diffs and neural networks (#1705 to
  #1709).** Each one needs the family, and no consumer asked for it.
