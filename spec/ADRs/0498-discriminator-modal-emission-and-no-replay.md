# ADR 0498 — Discriminator modal calls emit each key change, and `ActiveChanged` does not replay

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 22 §1, §2 and §3; `DISC-010`)
- **Clarifies:** [ADR-0075](0075-discriminator-vm.md),
  [ADR-0128](0128-release-discriminator-modal-history.md). Related:
  [ADR-0310](0310-late-subscription-after-dispose-completes.md), #1774.

## 1. Context

Chapter 22 §3 stated an emission of `ActiveChanged` for `SetActiveKey` only. All five flavors
also emit when `ModalOpen` or `ModalClose` changes the active key, and none replays the current
key to a new subscriber. No `DISC` ID checked either rule, or that disposal completes the stream
once.

## 2. Decision

1. `ModalOpen` and `ModalClose` emit the new active key when it differs from the old one. A call
   that keeps the active key still saves or releases its frame, and emits nothing.
1. `ActiveChanged` does not replay. In Rust, this holds for `active_key_changes()`, the stream
   that carries the key.
1. `DISC-010` checks both rules, and that a second `Dispose()` does not complete the stream again.

## 3. Consequences

No behavior or public API changes. Each flavor gets one conformance test.

## 4. Rejected alternatives

- **Replay the current key.** That changes the stream of every flavor.
