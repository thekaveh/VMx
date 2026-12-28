# ADR 0488 — Chapter 02 states the full dispose order and the exceptions to two guarantees

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 02 §2.1, §2.2, §3 and §7; no normative change)
- **Related:** [ADR-0117](0117-callback-safe-lifecycle-publication.md),
  [ADR-0175](0175-inline-dispose-cascade-refuses-lifecycle-transitions.md),
  [ADR-0179](0179-foreign-dispose-publishes-disposed-first.md),
  [ADR-0186](0186-container-construct-walk-counts-members-only.md), #1754.

## 1. Context

Chapter 02 had three gaps:

- §2.1 said that a predicate is `true` when the operation is safe to call. Two later rules
  qualify that: the construct commit step (ADR-0186) and the inline dispose cascade (ADR-0175).
- Invariant 4 said that every status change publishes one message before the operation returns.
  §2.4 has two exceptions: `Disposed` can replace a reserved `Constructed` message, and a foreign
  call can return before delivery (ADR-0117).
- The dispose order was split over §2.2, §2.3, §7 and §7.1. For a dispose that is not foreign,
  no part placed the subclass dispose hook after the `Disposed` publication.

## 2. Decision

1. §2.1 names the two windows that qualify the predicate rule.
1. §2.2 says that the dispose hook runs after the `Disposed` publication, so the hook reads
   `Disposed` and the notification helpers do nothing.
1. Invariant 4 names the two cases of §2.4 that qualify it.
1. §7 lists the full order for a dispose that is not foreign, and for a foreign dispose. All five
   flavors already run in this order.

## 3. Consequences

- No behavior, conformance ID or public API changes.
- One unit test per flavor checks that `Disposed` is delivered before the dispose hook runs.
- A comment in the C# component base no longer says that the hook can publish a final status.

## 4. Rejected alternatives

- **Run the dispose hook before the `Disposed` publication.** That changes behavior in five
  flavors. ADR-0417 rejects a hook before the cascade.
