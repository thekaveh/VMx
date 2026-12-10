# ADR 0327 — Parallel construction path dispositions

- **Status:** Accepted
- **Date:** 2026-12-10
- **Spec version:** 3.30.0 (no chapter change; chapter 10 §7 follows in #1588)
- **Amends:** [ADR-0035](0035-builder-audit-followthrough.md) DP2 (the `from_many` alias). Related:
  [ADR-0086](0086-imperative-command-requery.md), [ADR-0052](0052-v3-public-surface-breaking-removals.md),
  [ADR-0055](0055-v3-positional-options-construction.md), #1586, #1588.

## 1. Context

A construction path is a public way to make a view-model, a command or a derived property: a builder, a constructor, a static factory or a builder entry field. Seven public construction paths in the five flavors overlap with another public path. #1586 gives each one a disposition, so that new code stops adopting a path that a later release removes, and so that the pure duplicates get a deprecation marker now.

A path is deprecated only when it is a pure duplicate: the same behavior in the same flavor, a replacement that already exists, and a migration that is only a rename. A path is kept when it is not a construction path, when it is the only entry for some type, or when it is used widely.

The seven paths, in the row order of the table in section 2:

- Row 1: `ICommandBuilder` and `ICommandBuilder<T>` are interfaces, not construction paths. ADR-0086 §2 keeps them on purpose.
- Row 2: C# `RelayCommandBuilder()`, `RelayCommandBuilder<T>()` and `AsyncRelayCommandBuilder()` are public constructors. `RelayCommand.Builder()` and its generic and async forms return `new()` of the same builder.
- Row 3: C# `Empty` is the immutable-builder entry on eight builders. The library's source uses the `Builder.Empty` form on 11 lines, and `Empty` is the only entry of `HierarchicalVMBuilder`; 20 test lines read a builder `.Empty`.
- Row 4: Python `from_many` and TypeScript `fromMany` are the same function as `from_sources` and `fromSources`. ADR-0035 DP2 added `from_many` for parity with C# `FromMany`. Rust and Swift ship only `from_sources` and `fromSources`, and C# ships only `FromMany`, so C# has no `FromSources` name.
- Row 5: Swift `FormVMBuilder.withDefaultServices()` is `hub(NullMessageHub.INSTANCE)`. `build()` uses `NullMessageHub.INSTANCE` when no hub is set, so the call changes nothing.
- Row 6: The public `FormVM` constructors and the Rust `FormVm::new` and `with_options` are primary paths. 118 TypeScript test lines use `new FormVM`, 42 Rust test lines use `FormVm::new(`, and the flagship examples use them. Spec chapter 20 §2 already specifies the constructor parameters.
- Row 7: The Python and TypeScript public `DerivedProperty` constructors are the general form behind the factories. TypeScript consumers use them on 39 lines across tests, examples, docs and the React adapter. C# and Swift keep the constructor internal, which ADR-0006 makes idiomatic.

Repository call sites are absent for rows 2 and 5. Row 4 has one test in each of Python and TypeScript, and the C# conformance suite has one line that calls `FromMany`. The dispositions were decided in the readiness revision of #1586 on 2026-12-03.

## 2. Decision

Each path has the disposition in this table. A deprecated member keeps working, and this ADR removes no released member.

| #   | Path                                                                                                | Disposition                                                                                                                | Marker release                                                      | Removal release                                                           |
| --- | --------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| 1   | C# `ICommandBuilder`, `ICommandBuilder<T>`                                                          | Keep                                                                                                                       | —                                                                   | —                                                                         |
| 2   | C# public `RelayCommandBuilder()`, `RelayCommandBuilder<T>()`, `AsyncRelayCommandBuilder()`         | Deprecate; replacement `RelayCommand.Builder()`, `RelayCommand<T>.Builder()`, `AsyncRelayCommand.Builder()`                | C# 3.30.0 (sub-issue 1)                                             | next C# major                                                             |
| 3   | C# `Empty` on eight builders                                                                        | Keep                                                                                                                       | —                                                                   | —                                                                         |
| 4   | Python `from_many`, TypeScript `fromMany`, C# `FromMany`                                            | Deprecate; replacement `from_sources` / `fromSources` / new C# `FromSources`                                               | Python 3.30.0, TypeScript 3.31.0 (this PR); C# 3.30.0 (sub-issue 1) | Python next major after the marker ships; TypeScript 4.0.0; next C# major |
| 5   | Swift `FormVMBuilder.withDefaultServices()`                                                         | Deprecate; replacement: omit it (`build()` already uses `NullMessageHub.INSTANCE`) or call `.hub(NullMessageHub.INSTANCE)` | Swift 4.0.0 (this PR)                                               | Swift 5.0.0                                                               |
| 6   | Public `FormVM` constructors (C#, Python, TypeScript, Swift) and Rust `FormVm::new`, `with_options` | Keep; document as supported beside the builder                                                                             | —                                                                   | —                                                                         |
| 7   | Python and TypeScript public `DerivedProperty` constructors                                         | Keep; document as supported                                                                                                | —                                                                   | —                                                                         |

Rows 2, 4 and 5 are the pure duplicates, and they are deprecated. The other rows are kept. Each deprecation uses the flavor's marker: C# `[Obsolete]`, Python `typing_extensions.deprecated` (a `DeprecationWarning` at call time), TypeScript `@deprecated` and Swift `@available(*, deprecated)`.

Owner answers to the open questions:

- ADR-0086 §2 is not amended, and the C# `ICommandBuilder` interfaces stay (row 1).
- The hierarchical `Empty` stays, and no new static hierarchical entry is added (row 3).
- C# adds `DerivedProperty.FromSources`, and `FromMany` gets the same disposition as the Python and TypeScript aliases (row 4). Sub-issue 1 of #1586, #2555, makes the C# changes.
- The row for the `FormVM` constructors covers the Rust `FormVm::new` and `with_options`, which are kept (row 6). Chapter 10 §7 changes, but #1588 writes that text and names the `FormVM` constructor as a supported path.

## 3. Consequences

- The markers ship in the releases the table names: Python 3.30.0 for `from_many`, TypeScript 3.31.0 for `fromMany` and Swift 4.0.0 for `withDefaultServices()`. The C# markers and `DerivedProperty.FromSources` ship with sub-issue 1 in C# 3.30.0.
- Each removal is part of its flavor's major-release pull request. Python `from_many` is removed in the major release after the one that ships its marker, TypeScript `fromMany` in 4.0.0, Swift `withDefaultServices()` in 5.0.0, and C# `FromMany` and the command-builder constructors in the next C# major.
- No released member is removed now, so no flavor takes an extra major bump.
- Rows 1, 3, 6 and 7 stay supported and get no marker.
- No chapter text changes in this ADR. The spec version stays at 3.30.0, and chapter 10 §7 changes in #1588.

## 4. Rejected alternatives

- Remove the duplicates now. This breaks released APIs with no migration window.
- Deprecate `Empty` (row 3). It needs a new hierarchical entry and 11 source edits for a cosmetic gain.
- Deprecate the `FormVM` constructors (row 6) or the `DerivedProperty` constructors (row 7). Hundreds of call sites move for no behavior gain.
- Deprecate `ICommandBuilder` (row 1). It contradicts ADR-0086 §2 and removes an abstraction, not a duplicate path.
- Keep `FromMany` as the only C# name. C# would then be the one flavor without `FromSources`.
