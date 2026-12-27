# ADR 0375 — No windowed-activation package; hosts pass active keys to an application helper

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Amends:** [ADR-0005](0005-drop-virtualization-from-core.md) §4. Related: #391, #323, #2498.

## 1. Context

ADR-0005 dropped virtualization from core and left an optional package for later. A large list or
map therefore has no VMx way to keep view-models only for what is in view. The RTS study measured
the benefit of a window and the cost of churn: with 220 active view-models a tick costs 0.10 to 0.14
ms, against 1.67 to 38.2 ms for one view-model per unit, and creating plus constructing one costs
220 to 250 µs. The issue asked for an adapter or a recorded rejection.

## 2. Decision

1. VMx ships no windowed-activation package or core collection. ADR-0005 stands: virtualization is a
   host concern, and its optional package is not planned.
1. The host passes a set of active keys (visible range or culled set, plus overscan and pinned
   keys). An application helper keeps one constructed view-model per active key and never reads the
   viewport itself.
1. A key that stays active keeps its view-model. Keys must change when the host reuses a slot for a
   new item.
1. A released view-model is destructed (reversible) and may be reused by setting its model and
   constructing it again. Only the owner of the set disposes it, when its spare pool is full or the
   set is disposed.
1. Each set has one owner. Two views keep two sets; a view-model is never in two sets.
1. The checked TypeScript recipe in `vm-collection-contract.md` §6.9.9 shows rules 2 to 5. Every
   flavor applies them with its `ComponentVMOf` model setter (Rust: `set_model`).

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `vm-collection-contract.md` gains §6.9.9, and the game-view guide of #2511 can link it.

## 4. Rejected alternatives

- **An optional `VMx.Virtualization` package (ADR-0005 option 2) in one or more flavors.** A published
  package per flavor for about sixty lines, while each host already computes the range or the culled
  set.
- **A windowed mode in `CompositeVM` or `GroupVM`.** `construct()` constructs every child, and a
  viewport-driven destruct inside a container conflicts with the container's own lifecycle.
- **Reference-counted leases shared between views.** No consumer needs one view-model in two views.
  The cross-view lease question belongs to #392.
