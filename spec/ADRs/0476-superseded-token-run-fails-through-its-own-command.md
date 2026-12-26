# ADR 0476 — A superseded token-pager run fails through its own command

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 21 §6.2 and §8; chapter 12 `COL-102`)
- **Clarifies:** [ADR-0454](0454-token-paged-restore-and-reset.md). Related:
  [ADR-0321](0321-rust-token-pager-loaders-return-vmxresult.md),
  [ADR-0455](0455-token-paged-status-rejected.md), #1624, #1626, #3152.

## 1. Context

The fetch of a token-pager load can fail after a later refresh superseded the load. Every
flavor sends this failure to the command that started the load, because the fetch raises
before the check for a newer operation. [Chapter 21 §6.2](../21-collections.md) stated the
rule only for a run that `Restore` or `Reset` superseded. For a later load or refresh it said
only that a stale operation returns without a state change or a notification.

The docs recipe for pager failures depends on the behavior, and no conformance ID tested it.

## 2. Decision

1. The sentence of ADR-0454 now covers every superseded run: VMx does not cancel it, its
   command stays in flight until the fetch ends, and a failed fetch takes that command's
   failure route. The `Restore` and `Reset` rules no longer repeat it.
1. `COL-102` tests a load that a refresh superseded, and a refresh that a load superseded.

## 3. Consequences

- No library code and no public API changes.
- `COL-094` and `COL-101` keep their meaning.

## 4. Rejected alternatives

- **State the rule without an ID**, because `COL-101` tests the same code path for `Restore`
  and `Reset`. A flavor could then drop the failure and still pass the catalog.
- **Drop the failure of a superseded run.** All five flavors would change, and the run of a
  fire-and-forget command would hide a fault.
