# ADR 0346 — Python view-models are context managers

- **Status:** Accepted (§2 rule 1 extended by ADR-0471)
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (Python flavor only; no chapter changes)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md) (idiomatic API per language), [ADR-0060](0060-swift-collections-divergences.md), [ADR-0084](0084-cross-cutting-disposal-invariant.md) (repeated `dispose()` is safe), [ADR-0108](0108-best-effort-terminal-disposal.md) (best-effort terminal disposal), #1615.

## 1. Context

A Python view-model has a terminal `dispose()` (spec 02) but no context-manager
protocol. A scoped view-model therefore needs `construct()`, a `try` and a
`finally: dispose()`. At `fed196ea` the aws-tui application wrote that envelope
852 times in 164 test files and 19 times in 10 source files. One source envelope
caught only `Exception`, so an asyncio cancellation, which is a
`BaseException`, skipped `dispose()`. The comment in
`src/aws_tui/ui/widgets/emr_serverless/page.py` records that leak.

`with` calls `__exit__` for every exception type, including
`asyncio.CancelledError`. At `38e86db7` the only Python type with `__enter__`
and `__exit__` is `BatchUpdateHandle`.

## 2. Decision

1. The Python view-models with a terminal `dispose()` support the
   context-manager protocol. These are `_ComponentVMBase`, and so `ComponentVM`,
   `ComponentVMOf`, `CompositeVM`, `GroupVM`, the aggregates, `HierarchicalVM`,
   `AsyncResourceVM` and the forwarding VMs; `NotificationVM`, and so
   `ConfirmationVM`; and `FormVM`. The three classes share no base, so the two
   methods live in a private mixin, `vmx._disposal_scope._DisposalScope`.
1. `__enter__` returns `self` and does not construct. The caller constructs
   inside the block: `with Vm(...) as vm: vm.construct()`. A failed
   `construct()` then still runs `__exit__`, which disposes.
1. `__exit__` calls `dispose()` on every exit: normal, exception and
   `asyncio.CancelledError`. It returns `None`, so it never suppresses the
   exception. `dispose()` stays terminal, idempotent (ADR-0084) and best-effort
   (ADR-0108). A `dispose()` failure propagates as it does today.
1. Not added: `MessageHub`, commands, `DerivedProperty`, collections and the
   state helpers. A hub is shared by many view-models, and `with hub:` would
   read like `with hub.batch():`, which disposes nothing. The owning
   view-model disposes the others.
1. No other flavor changes. C# view-models are `IDisposable` (`using`), Swift
   has `defer`, and Rust view-models are values with an explicit `dispose()`.
   TypeScript `[Symbol.dispose]` has no consumer evidence yet.
1. No spec chapter changes. The protocol is a Python idiom under ADR-0006. This
   ADR and the Python tutorial record it.

## 3. Consequences

- The `with` form replaces the `construct()`, `try`, `finally` envelope for a
  scoped view-model. The `construct()` step stays explicit.
- `dispose()` runs from `__exit__` on every path, so a cancellation disposes the
  view-model. An explicit `dispose()` inside the block is safe, because a
  repeated `dispose()` does nothing (ADR-0084).
- The Python API baseline gains `__enter__` and `__exit__` on each public
  view-model class.
- `BatchUpdateHandle`, `MessageHub.batch()` and the `dispose()` semantics are
  unchanged.

## 4. Rejected alternatives

- **`__enter__` that constructs.** A failed construct would skip `__exit__`,
  because Python does not call `__exit__` when `__enter__` raises.
- **A `constructed()` helper.** It is a second entry point for the same scope.
- **Hub support.** A hub has shared ownership, and `with hub:` would be confused
  with `hub.batch()`.
- **A TypeScript port in the same change.** No consumer needs it yet.
