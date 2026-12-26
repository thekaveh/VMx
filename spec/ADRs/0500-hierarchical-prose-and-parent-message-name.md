# ADR 0500 — Chapter 18 corrections, and the C# name of the parent message

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 18 §3, §5, §7 and §10.2; `HIER-010`)
- **Clarifies:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.4. Related:
  [ADR-0073](0073-hierarchical-child-cache-invalidation.md),
  [ADR-0156](0156-hierarchy-eager-is-per-node-and-access-does-not-construct.md),
  [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #1777.

## 1. Context

Five statements about `HierarchicalVM` were wrong or stale:

- §5 deferred a time-to-live refresh because no cross-flavor scheduler existed. ADR-0219 added
  one.
- §3 implied that materialized lazy children construct with the node. In every flavor, only an
  eager node constructs its children.
- §7 promised messages for "`IReadable<T>` properties". No chapter, ADR or flavor defines that
  type.
- §10.2 cited chapter 03 §7 for hub transactions. The rule is in §3.3.
- `HIER-010` required the property name `"Parent"`. C# publishes `"HierarchicalParent"`, the name
  of its member (ADR-0009 §2.4), and the other flavors publish `"parent"`.

## 2. Decision

1. Chapter 18 states each rule as the flavors ship it. A time-to-live refresh stays deferred.
1. `HIER-010` and ADR-0009 §2.4 name the hub property name of each flavor.

## 3. Consequences

- No behavior, public API or conformance ID changes.
- The hierarchical family page and its diagram state the rule for lazy children.

## 4. Rejected alternatives

- **Publish `"Parent"` in C#.** The name would not match a member of the node, and the change
  breaks subscribers.
