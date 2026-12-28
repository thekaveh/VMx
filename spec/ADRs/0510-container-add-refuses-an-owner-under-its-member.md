# ADR 0510 — A container add refuses an owner that sits under its member

- **Status:** Accepted
- **Date:** 2026-12-28
- **Spec version:** 3.30.0 (chapter 02 §7.1 and §9; chapter 12 `LIFE-027`)
- **Extends:** [ADR-0403](0403-member-registration-refuses-an-owned-view-model.md) (the owner walk of
  member registration) and [ADR-0107](0107-atomic-container-ownership-transfer.md) (an ownership
  cycle fails before any change). Related: #3259.

## 1. Context

ADR-0403 defined the owner walk of member registration. From a view-model, the walk goes up
through its container parent, else its hierarchy parent, else the view-model that registered it.
A container add checked only the container parents. So an owner `O` that registered a container
`M` as a member could be added to a container `K` that `M` contains. The owner cycle
`O` → `M` → `K` → `O` then existed, and every flavor accepted the add.

## 2. Decision

1. A container add uses the walk of registration from the destination container's owner. The add
   is refused when the child is that owner, or an owner above it through a container parent, a
   hierarchy parent or a member owner.
1. The refusal is the ownership-cycle error of each flavor, as the add already raised for a
   container-parent cycle, and it comes before any change (ADR-0107).
1. `LIFE-027` tests the refusal in all five flavors, and checks that the owner is in no container
   afterward.

## 3. Consequences

- An add that closes an owner cycle through a member owner or a hierarchy parent is now refused.
  Before, it was accepted. The refused cases are only the cycles.
- The error category of the add does not change. Only the set of refused adds grows.

## 4. Rejected alternatives

- **Refuse only at registration.** The add would still accept the cycle, and the owners would form
  it.
- **Accept the cycle and break it at disposal.** Disposal would need to cut a cycle that the
  spec already forbids, and ADR-0107 requires the refusal before any change.
