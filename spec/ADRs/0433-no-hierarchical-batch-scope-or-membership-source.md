# ADR 0433 — No structural batch scope or membership source for `HierarchicalVM`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0098](0098-dynamic-aggregate-change-stream.md),
  [ADR-0131](0131-allow-idiomatic-batch-scopes.md),
  [ADR-0164](0164-tree-selection-helper.md), #672, #1656.

## 1. Context

Each node that is attached to a `HierarchicalVM` tree publishes one
`TreeStructureChangedMessage` and one `Parent` property message
([chapter 18 §7](../18-hierarchical-vm.md)). A batch of N attached nodes therefore sends 2N
messages. A hub transaction ([chapter 03 §3.3](../03-messages.md)) delivers them later, but
it delivers every one.

#1656 asked for two things:

- a batch scope that holds these messages back and publishes a summary;
- an `ObservableMembershipSource` for tree nodes, so that `AggregateChangeStream`
  ([chapter 21](../21-collections.md)) can follow the children of a node. ADR-0098 §2.7
  leaves projection-like sources to a separate decision.

No known consumer needs either one. A React view already follows the children of a node with
`useVmChildren` from `@thekaveh/vmx-react`. A quiet path for bulk loads also exists.
`InvalidateChildren` publishes one `Children` property message, and the next read runs the
children factory and assigns the parents silently (chapter 18 §4 and §5).

## 2. Decision

1. `HierarchicalVM` gets no structural batch scope. Each attach keeps its two messages.
1. VMx supplies no `ObservableMembershipSource` for tree nodes.
1. To load many nodes, an application puts the new data where the children factory reads it
   and calls `InvalidateChildren` once. To defer a burst of attaches, it uses a hub
   transaction.
1. A React view follows the children of a node with `useVmChildren`.
1. Reopen this decision when a consumer shows code that needs fewer messages than these
   paths give, or that totals the children of a tree node through `AggregateChangeStream`.

## 3. Consequences

- No library code, spec chapter, conformance ID or public API changes.
- The hierarchical family page documents bulk loads.

## 4. Rejected alternatives

- **A scope that publishes one message for the whole tree at its end.** It needs a new message
  contract, new conformance IDs and a new check in `TreeSelection`, in five flavors.
- **The same scope with one message for each changed parent.** It costs the same, and
  subscribers still see several messages.
- **A membership source for each node or subtree.** It has to combine three kinds of events
  and decide whether a snapshot runs a children factory.
