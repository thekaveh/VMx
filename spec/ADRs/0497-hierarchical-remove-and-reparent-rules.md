# ADR 0497 — Chapter 18 defines `RemoveChild`, `ReparentChild` and the message index

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 18 §2, §7 and §8; `HIER-011`)
- **Related:** [ADR-0105](0105-atomic-hierarchy-attachment.md),
  [ADR-0190](0190-disposed-tree-nodes-refuse-structural-calls.md),
  [ADR-0284](0284-structure-message-before-parent-message.md), #1773.

## 1. Context

Chapter 18 §7 defined `AddChild` only. §7.1 named `RemoveChild` and `ReparentChild`, but no
section said what they do. §8 described the `Index` of a `Reparented` message as "-1 for
Reparented if N/A", which hides that it is always -1. All five flavors follow the same rules, and
`HIER-011` checked only the `Change` value.

## 2. Decision

1. §2 lists the three structural mutators.
1. `RemoveChild` materializes the receiver's children, finds the child by identity, and detaches
   it. For a node that is not a child it changes nothing else and publishes nothing.
1. `ReparentChild` runs the attach-or-transfer path of `AddChild` and always reports
   `Reparented`, also for a detached child. A child of the receiver is a no-op.
1. `Index` is the new index for `Added`, the old index for `Removed`, and -1 for `Reparented`.
1. `HIER-011` also checks the index of each message and the removal of a node that is not a child.

## 3. Consequences

No behavior or public API changes, and no conformance ID is added.

## 4. Rejected alternatives

- **Give `Reparented` the new index.** That changes the messages of every flavor.
