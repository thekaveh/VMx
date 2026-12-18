# ADR 0418 — The after-await disposal check compares the public status with Disposed; no disposed predicate

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0091](0091-post-dispose-modeled-assignment.md), #1614, #1621.

## 1. Context

- An async method of a view-model can resume after the view-model was disposed. No docs page said how the
  method detects this.
- `Disposed` is the terminal lifecycle status (spec 02 §1). Every flavor exposes the status publicly: C#
  `Status`, Python `status`, TypeScript `status`, Swift `status` and Rust `status()`.
- C# subclasses also have `protected bool IsDisposed()`, which is shipped (`PublicAPI.Shipped.txt`). Python
  has the private `_is_disposed()`. Both compare the status with `Disposed` under the lifecycle lock.
  TypeScript, Swift and Rust have no such helper.
- The disposal page (docs §6.8.6) says not to add a consumer-side disposed flag. It gave no check for async
  work.
- A private TypeScript consumer keeps its own disposed flag and reads it 98 times (supplied observation in
  #1614).

## 2. Decision

VMx adds no disposed predicate. The after-await check compares the public status with the `Disposed` case:

| Flavor     | Check                                         |
| ---------- | --------------------------------------------- |
| C#         | `Status == ConstructionStatus.Disposed`       |
| Python     | `self.status is ConstructionStatus.DISPOSED`  |
| TypeScript | `this.status === ConstructionStatus.Disposed` |
| Swift      | `status == .disposed`                         |
| Rust       | `vm.status() == ConstructionStatus::Disposed` |

The method returns without touching state when the check holds. Work that must stop before its await returns
cancels its own operation from the dispose hook or an owned cleanup (spec 02 §2.2, §2.3). The dispose hook is
`OnDispose` in C#, `_on_dispose` in Python, `_onDispose` in TypeScript and Swift, and `on_dispose` in Rust.

The docs show the check in all five flavors (docs §5.4.4). The disposal page links to it (docs §6.8.6).

### 2.1 The inline cascade

The status does not read `Disposed` during the inline cascade of the first `dispose()` (spec 02 §7.2). It
reads `Disposed` once the cascade ends. "Disposal has started" and "`Disposed` is published" are therefore two
meanings, and they differ only during the cascade. A predicate would have to pick one and add a rule for it.

The status check gives the second meaning. The dispose hook runs after the status reads `Disposed` (spec 02
§7). Cancellation from the hook stops the awaited operation itself, so the method does not wait for the
operation to finish. Neither needs a new rule.

### 2.2 TypeScript `AsyncResourceVM` keeps `#disposed`

TypeScript `AsyncResourceVM` keeps its private `#disposed` flag, which `_onDispose` sets. While a lifecycle
hook defers `_onDispose`, `status` reads `Disposed` but the resource is not torn down yet. Replacing the flag
with the status would change when the resource refuses work. The flag is private and is not a consumer
pattern.

## 3. Consequences

- No spec chapter, flavor code, API baseline or CHANGELOG changes. No conformance ID is added.
- `docs/content/architecture/lifecycle-messaging.md` gains §5.4.4 with the check in five code tabs. The page
  now has tabs, so it joins the mdformat exclusion list and is formatted by hand.
- `docs/content/primitives/disposal-contract.md` §6.8.6 links to §5.4.4.
  `docs/content/primitives/patterns-and-anti-patterns.md` §6.10.9 cites this ADR instead of the open question.
- C# `IsDisposed()` stays as shipped. Python `_is_disposed()` stays private.
- #1621 documents foreground hops that use this check.

## 4. Rejected alternatives

- A public `IsDisposed`, `is_disposed` or `isDisposed` predicate in five flavors. It needs a member in five
  flavors, forwarding in every forwarding view-model (chapter 09), and a property-change rule like the one for
  `IsConstructed` (spec 01). It also needs a new member on C# `IComponentVM`, TypeScript `IComponentVM` and
  Python `ComponentVMProto`. That member breaks outside implementers: C# targets `netstandard2.0`, which has
  no default interface members. A C# property `IsDisposed` would also replace the shipped method
  `IsDisposed()`. All of this replaces a one-line comparison.
- Replacing TypeScript `AsyncResourceVM`'s private `#disposed` flag with the status. The change is not
  neutral (§2.2).
