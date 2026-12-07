# ADR 0284 — Structure messages precede the moved child's Parent message

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 18 §7; chapter 12 `HIER-049`)
- **Related:** [ADR-0105](0105-atomic-hierarchy-attachment.md), [ADR-0164](0164-tree-selection-helper.md), [ADR-0190](0190-disposed-tree-nodes-refuse-structural-calls.md), #1908.

## 1. Context

`AddChild`, `ReparentChild` and `RemoveChild` sent the moved child's `Parent`
property message before the receiver's `TreeStructureChangedMessage`. A `Parent`
subscriber that changed the tree published its own structure message first. A
consumer that applies structure messages in hub order (an `Added` inserts at its
`Index`, a `Removed` deletes at its `Index`, a `Reparented` appends) then ended
with a list that differed from `Children`, or failed on an index out of range.

## 2. Decision

Each structural call (1) changes the child lists and the child's parent link and
root stamp without sending anything, (2) sends its `TreeStructureChangedMessage`
on the receiver's hub, and (3) then sends the child's `PropertyChangedMessage`
for `Parent` on the child's hub. A call that rolls back sends neither message.
A structural call that a subscriber makes during either send stays legal.

**Why:** no subscriber code runs between a commit and its structure message, so
structure messages leave each hub in commit order. This holds with one hub (a
re-entrant send queues behind the in-flight message, spec 03 §3.3) and with two
hubs (the structure message is fully delivered before the child's hub sees
anything). `TreeSelection` still gets one `Parent` message per call (spec 18 §10.2).

## 3. Consequences

- The order of the two messages of a structural call changes in all five
  flavors. Counts and values do not change: without re-entry each call still
  sends one `Parent` message and one structure message with the same `Change`
  and `Index`.
- `HIER-010` and `HIER-011` require each message but no order, so they pass
  unchanged. `HIER-049` checks the order.

## 4. Rejected alternatives

- Defer a nested structural call until the outer call has published. It needs a
  new queue in five flavors, and a subscriber reads a tree that has not changed yet.
- Refuse a structural call on the same tree during the outer call. It breaks
  valid consumers that react to a move.
- Send both messages in one hub transaction. When the child and the parent use
  different hubs, a transaction on one hub does not order the other.
