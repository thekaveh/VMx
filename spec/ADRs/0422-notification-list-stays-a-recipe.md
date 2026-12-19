# ADR 0422 — The notification list stays a recipe; VMx adds no `NotificationListVM`

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 16 §8.1; no conformance ID or library behavior change)
- **Clarifies:** [ADR-0031](0031-notification-rendering-vms.md) §4, the service-as-VM recipe. Related:
  [ADR-0178](0178-rust-notification-vms-dispose.md),
  [ADR-0262](0262-notification-remaining-time-bounded.md),
  [ADR-0316](0316-notification-vm-change-stream-and-tick-interval.md),
  [ADR-0320](0320-notification-vm-without-expiry.md), #547, #1419, #1420, #1639.

## 1. Context

- ADR-0031 made the list of `NotificationVM` entries a composition recipe in chapter 16 §8.1. The recipe
  sketches two steps: add an entry for each new pending notification, and remove and dispose an entry whose
  notification left `Pending`.
- Each notes showcase writes this list itself: `NotificationsVM.cs` (C#), `notifications_vm.py` (Python),
  `notificationsVM.ts` (TypeScript), `NotificationsVM.swift` (Swift) and `viewmodels.rs` (Rust). The four
  flagship copies add rules that the sketch does not state. They cap the list at 5 and key entries by
  notification. They remember evicted notifications so that a later delivery does not rebuild them. They
  resolve evicted notifications after the list update. The Swift copy also takes a lock and a closed flag.
  The Rust copy caps at 5 and keeps its entries under one lock with a disposed flag.
- Three closed defects were in those copies. Two threads changed the entry map at once (#547). Entries were
  removed without `dispose()` (#1419). Resolved entries stayed in the list, and an entry was kept after
  disposal (#1420). Each defect broke an unwritten rule. None needed a new type.
- The consumers need different policies. The four flagships cap at 5 and dismiss an evicted entry. The Rust
  showcase rejects an evicted confirmation and keeps an entry type with two cases. aws-tui replaces a toast by
  id and uses its own toast type. A private TypeScript consumer keys its entries and wants no expiry (supplied
  observation in #1639).
- `NotificationVM` (chapter 16 §6) changed three times in 3.30.0: ADR-0262, ADR-0316 and ADR-0320. A list
  type built on it would have changed each time.

## 2. Decision

### 2.1 No list type

VMx adds no `NotificationListVM` in any flavor or package. The list stays the application-owned recipe of
chapter 16 §8.1, as ADR-0031 chose.

### 2.2 List rules

Chapter 16 §8.1 states seven rules for an application-owned list. The `NotificationVM` docs page repeats them.

1. One entry per pending notification, keyed by the notification's identity.
1. Over the cap, the oldest entry is removed, its notification is resolved in the hub, and the entry is
   disposed.
1. An evicted notification is remembered until it leaves `Pending` and is never rebuilt.
1. Evicted notifications are resolved after the list and the remembered set are updated.
1. An entry whose notification left `Pending` is removed and disposed exactly once.
1. One lock serializes the list update when `Pending` can deliver on more than one thread, and deliveries
   after the owner closes are ignored.
1. Owner disposal ends the `Pending` subscription first, then disposes every entry.

The rules are part of the informative recipe. They add no conformance ID.

## 3. Consequences

- Chapter 16 §8.1 gains the rules. Its closing sentence still says the pattern is a recipe.
- The `NotificationVM` docs page links the Rust showcase, names the rules and adds one pitfall.
- No library or showcase code changes. The showcases already follow the rules.
- #1639 closes.

## 4. Rejected alternatives

- A five-flavor `NotificationListVM` with cap, key and scheduler options: large, and the evidence shows no
  shared policy beyond the rules.
- A TypeScript-only helper: a new flavor difference with one consumer.
- No change: the next copy repeats the defects.
