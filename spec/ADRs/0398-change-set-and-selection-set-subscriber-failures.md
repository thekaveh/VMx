# ADR 0398 — `ChangeSet.Pending` and `SelectionSet.Changed` follow the subscriber-failure rules

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 03 §3.6, chapter 21 §10.3 and §11.2, chapter 12 `COL-098`)
- **Amends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md) (the channel list and the
  call-fed list).
  Related: [ADR-0309](0309-change-set-keyed-coalescing.md), [ADR-0324](0324-selection-set.md), #1658, #1643,
  #2783.

## 1. Context

Chapter 03 §3.6 lists the library channels whose subscribers may fail, and the calls whose deliveries are
call-fed. It names neither `ChangeSet.Pending` (chapter 21 §10.3) nor `SelectionSet.Changed` (chapter 21
§11.2). A host subscribes to `Pending` to schedule one flush, so a failing subscriber that stops the others
can leave a flush unscheduled.

C# `ChangeSet.Pending` was a plain Rx `Subject<Unit>`. When its first subscriber threw, the later subscribers
did not run, the failing subscription was detached, and the mark call threw. Every later mark then found the
set non-empty and emitted nothing until something called `Take()`. Python, TypeScript and Rust already reach
every subscriber, Swift subscribers cannot fail, and the C# `SelectionSet` already isolates its subscribers and
rethrows after delivery.

## 2. Decision

Owner decision, 2026-12-13: a `ChangeSet` mark or disposal is a call-fed delivery.

1. **Both channels are listed.** `ChangeSet.Pending` and `SelectionSet.Changed` join the §3.6 channel list, so
   rules 1 to 3 apply: every subscriber receives each signal and value, a failure detaches no subscriber, and
   the state is committed first.
1. **The calls are call-fed.** A `ChangeSet` mark or disposal, and a `SelectionSet` operation or disposal, join
   the call-fed list. C# and Python run every subscriber, then rethrow the first failure from the call.
   TypeScript, Swift and Rust return normally.
1. **Only C# `ChangeSet` changes code.** It isolates its subscribers as `SelectionSet` does, and rethrows the
   first failure after delivery.

Rejected:

- Stream-fed: the failure never reaches the caller, and the C# and Python `ChangeSet` and `SelectionSet` would
  all change code.

## 3. Consequences

- `COL-098` pins the rule in five flavors.
- C# `ChangeSet` has one capture slot for a failure, as `SelectionSet` does, so two threads whose marks fail at
  once can raise each other's failure.
