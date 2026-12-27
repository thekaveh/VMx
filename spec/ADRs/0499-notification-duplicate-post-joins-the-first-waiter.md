# ADR 0499 — A duplicate notification post joins the first waiter

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 16 introduction, §2, §2.1, §4 and §6.1; `NOTIF-028`)
- **Supersedes:** [ADR-0020](0020-v2.0-spec-text-refresh.md) §2.3. Related:
  [ADR-0013](0013-notification-service.md),
  [ADR-0063](0063-swift-notifications-dialogs-divergences.md) §2.2, #1775.

## 1. Context

Chapter 16 §2.1 called a second `Post` of a pending notification implementation-defined, and
promised a stricter rule for a later version (ADR-0020 §2.3). All five flavors follow one rule:
the second call adds no entry, emits nothing, and completes with the first. Only C# and Rust
tested it, with no conformance ID.

Four more statements of chapter 16 did not match the flavors:

- The introduction said that a consumer must import the sub-package. Swift ships the types in the
  single `VMx` module, and Rust re-exports them at the crate root.
- §2.3 named the Rust member `pending_changed()`, which §2 did not introduce.
- §4 said that the package SHOULD expose `make_confirm`. `NOTIF-010` tests it in every flavor.
- The §6.1 diagram showed one second of full opacity before the decay. §6 defines a linear decay
  from the start.

## 2. Decision

1. A second `Post` of a pending notification joins the first waiter. It adds no entry and emits no
   `Pending` value. One `Resolve` call completes both awaitables. `NOTIF-028` checks this.
1. The four statements above are corrected.

## 3. Consequences

- No behavior or public API changes. Each flavor has one test for `NOTIF-028`.
- The Swift hub has one internal member that counts the awaiters of a notification, for the test.

## 4. Rejected alternatives

- **Drop the second post.** Its caller would wait for ever.
- **Give the second post its own entry.** The list would hold one instance twice, and one
  `Resolve` call could not tell the entries apart.
