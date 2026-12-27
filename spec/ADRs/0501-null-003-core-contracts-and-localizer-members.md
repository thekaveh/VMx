# ADR 0501 — `ILocalizer` and `IDialogService` are core contracts, and what a localizer implements

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 17 §1 and §3; `NULL-003`)
- **Amends:** [ADR-0021](0021-post-v2.0-editorial-polish.md) §2.2. Related:
  [ADR-0017](0017-null-object-services.md),
  [ADR-0019](0019-localization-hooks.md),
  [ADR-0206](0206-rust-public-surface-parity.md), #1778.

## 1. Context

`NULL-003` called `ILocalizer` a sub-package contract and did not name `IDialogService`. Both
ship in the core package of every flavor (chapters 17 and 19). Only `INotificationHub` ships in
an opt-in sub-package.

Chapter 17 §1 marked `Localize(key, args)` as optional, without a subject. A caller may omit the
arguments in every flavor. An implementer must write both overloads in C#, and must write the
form with arguments in Swift.

## 2. Decision

1. `NULL-003` tests `IMessageHub` and `IDispatcher`, as before. It names `LOC-002` and `DIA-005`
   for the other core contracts, and `NOTIF-009` for the sub-package contract.
1. The `NULL` row of the catalog's prefix table names chapters 16, 17 and 19.
1. Chapter 17 §1 lists the members that an implementer writes in each flavor, and §3 lists the
   core package of each flavor.
1. ADR-0009 §2 names the Swift and Rust shapes of `ILocalizer.Localize`.

## 3. Consequences

No behavior, public API, test or conformance ID changes.

## 4. Rejected alternatives

- **Test the other contracts in `NULL-003` too.** ADR-0021 §4 rejected this, because `LOC-002`,
  `DIA-005` and `NOTIF-009` already do that work.
