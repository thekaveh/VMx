# ADR 0266 — A batch Reset waits for an open membership transaction

- **Status:** Accepted (item 7 amended by ADR-0408)
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 06 §4.1 and §4.2; chapter 07 §1.1 and §5; `COMP-055` and `GRP-018`)
- **Related:** [ADR-0264](0264-nested-structural-calls-during-container-publication.md) (Option A; this ADR decides its section 5 gap),
  [ADR-0118](0118-isolate-container-membership-transactions.md), [ADR-0142](0142-vm-collections-publish-collection-changes-on-the-hub.md),
  [ADR-0187](0187-membership-changes-never-wait-for-another-thread.md), #1915.

## 1. Context

ADR-0264 chose Option A: a structural mutator holds its container's membership
transaction through its publication. Its section 5 names a gap. A batch's outermost
completion raises the `Reset` and its hub message with no transaction open.
TypeScript (`ContainerBatch.exit`) and Python (`exit_batch`) do this, and the other
flavors are not traced yet. A structural call from a subscriber of that `Reset` then
has the same inversion as the mutators. ADR-0264 asks the decision to say what
happens when a transaction is already open at exit, and suggests deferral.

## 2. Decision

1. The outermost batch completion raises the `Reset` and its hub message while it
   holds the membership transaction. It opens the transaction when none is open, and
   it ends the transaction after the publication.
1. If a membership transaction is already open on the container when the batch
   completes, the `Reset` and its hub message are deferred until that transaction
   ends. The batch's mutations are already applied, so the deferred `Reset` describes
   the final state.
1. The rule is per container. A batch on one container does not affect another.
1. Every flavor applies the rule to its batch API. A flavor that delivers a `Reset`
   with no transaction open is a defect under this ADR.
1. Only one batch `Reset` waits on a container at a time. A later deferred `Reset` replaces an
   earlier one that has not published, because a `Reset` is a full resync and the later one describes
   the final state.
1. A batch that completes while disposal is pending cannot open a transaction, because admission
   refuses one. Its `Reset` then goes out with no transaction open, and the hub stays silent, as
   before this ADR.
1. A subscriber of a deferred `Reset` that raises is handled as a deferred disposal's failure is handled in
   that flavor. C#, Python and TypeScript swallow it on the transaction's failure path, Rust re-raises a panic
   after the window closes, and Swift subscribers cannot throw. This follows the existing deferred-disposal rule.
   It is a known silent drop, and a later decision should bring it under ADR-0200.
1. The owner delegated design choices of this kind on 2026-11-07 (the same rule in
   every flavor, and the simplest rule that fails loudly). This ADR applies that
   delegation and records the choice.

## 3. Consequences

- The hub order of a batch's `Reset` matches the commit order, as ADR-0142 requires.
- A `Reset` deferred behind an open transaction is delivered after that transaction's
  publication. A subscriber of the `Reset` sees the container's final state.
- No batch completion is refused, so no event is dropped.

## 4. Rejected alternatives

- **Raise the `Reset` with no transaction open** (the current code). A nested change
  from a `Reset` subscriber reaches the hub before its trigger, as ADR-0264 section 1
  describes.
- **Refuse the batch completion while a transaction is open.** The batch's mutations
  would then have no `Reset`, so a consumer would miss the change.
