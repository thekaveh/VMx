# ADR 0312 — C# nullable value-type parameter and the cancelled `Present` result

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 19 §7, `DIA-007`; ADR-0009 §2.41)
- **Clarifies:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) (§2.41).
  Related: [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md),
  #1841, #1594.

## 1. Context

VMx is one specification with five flavors. Three C# shapes differ from the other
flavors or from their own contract:

- `RelayCommand<T>` rejects `null` even when `T` is `int?`. Its predicate and task
  never receive the absent value that the other four flavors deliver.
- `ConfirmationDecoratorCommand.ExecuteAsync` requires an argument that
  `IAsyncCommand.ExecuteAsync` makes optional, so `await decorator.ExecuteAsync()`
  does not compile, although chapter 04 §8.3.1 names the entry point `ExecuteAsync()`.
- `Present` takes a `CancellationToken`, but chapter 19 §7 names no result for a
  cancelled `Present`. A host that honours the token has no stated result to return.

A `Nullable<V>` command cannot receive the absent value that the other flavors
deliver. The flagship declares `RelayCommand<string?>` whose `null` test can never
run, because the rejection applies to every reference type.

## 2. Decision

1. **Null parameter.** `RelayCommand<T>` passes `null` to its predicate and task when
   `T` is a `Nullable<V>` value type (`int?`), because `null` is then a real value of
   `T`. For every other `T`, a `null` stays rejected, including a reference type
   written `string?`. ADR-0009 gets a new §2.41 for that reference-type case. Chapter
   04 does not change.
1. **Awaitable call shape.** The decorator signature becomes
   `ExecuteAsync(object? parameter = null)`.
1. **Cancelled `Present`.** A cancelled token dismisses the modal with its
   `cancellationResult`. The presentation then completes with the modal's result and
   does not throw. A modal that is already dismissed keeps its first result.
   `DialogServiceModalExtensions.Present` applies the rule, and the
   `IModalDialogService` doc comment requires it of a host that is called directly.

**Why:**

- TypeScript (`number | null`), Swift (`Int?`) and Rust (`Option<i32>`) pass an absent
  value that `T` admits. Python follows after #1594 types its parameter as `T`.
- A `Nullable<V>` null is not a fabricated `default(T)`, so the VMX-063 audit rule holds.
- C# cannot tell `string?` from `string` at run time: nullable reference annotations
  are not part of the closed generic type. Admitting `null` for every reference `T`
  would hand `RelayCommand<string>` delegates the fabricated default that VMX-063
  forbids.
- Chapter 04 §8.3.1 already names the decorator entry point `ExecuteAsync()`. Adding a
  default value keeps source and binary compatibility.
- The modal result for a cancel already exists: §3 resolves `Dispose` and the null
  service with `cancellationResult`. `ModalVM.Dismiss` is lock-guarded and first-wins,
  so a token callback on another thread is safe.
- Prototyped at `38e86db7` (diff of the three items above): `dotnet build VMx.sln -c Release`
  has 0 warnings; `dotnet format --verify-no-changes` passes; on `net10.0`, 1,040 unit,
  992 conformance and 6 consumer tests pass; the flagship's 221 tests pass.

**Rejected:**

- Keeping the rejection for every `T`: `RelayCommand<int?>` could never see `null`,
  unlike the other four flavors.
- Admitting `null` whenever `default(T)` is `null`: it fabricates `null` for
  `RelayCommand<string>`, which VMX-063 forbids.
- `where T : notnull`: it breaks the released `RelayCommand<int?>` and
  `RelayCommand<string?>` uses (CS8714) and still says nothing about `int?`.
- Leaving a cancelled `Present` to each host: §7 then has no testable result for it.
- A new conformance ID: only C# has a cancellation channel on `Present`, so the existing
  conditional `DIA-007` covers it.

## 3. Consequences

- A `RelayCommand<int?>` predicate and task receive `null`. `CanExecute(null)` is true,
  and both delegates see `null`.
- A `RelayCommand<string?>` still rejects `null`. The flagship's declaration changes to
  `RelayCommand<string>`, so its `null` test is no longer dead.
- `ConfirmationDecoratorCommand.ExecuteAsync()` compiles. Existing `ExecuteAsync(null)`
  calls stay valid.
- A cancelled C# `Present` completes with the modal's `cancellationResult` and does not
  throw. `DIA-007` gains the `Present` scenario. No new conformance ID is added.
