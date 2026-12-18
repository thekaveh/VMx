# ADR 0405 — The Python parameterized command takes a parameter of type T

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 04; Python only; no spec text changes)
- **Related:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0231](0231-python-hub-type-parameter-default.md),
  [ADR-0312](0312-csharp-nullable-parameter-and-cancelled-present.md), [ADR-0330](0330-command-blocked-reason.md),
  #1594.

## 1. Context

Spec chapter 04 defines the parameterized command with a parameter of type `T`. Python `RelayCommandOf[T]`, its builder
and the `ParameterizedCommand` protocol used `T | None` with a default of `None`. `mypy --strict` therefore rejected a
handler typed `(title: str)`, so every handler declared `T | None` and guarded against `None`. TypeScript, Swift and
Rust type the parameter as `T`, and the C# builder takes `Action<T>` and `Func<T, bool>`.

## 2. Decision

`RelayCommandOf[T]`, `RelayCommandOfBuilder[T]` and `ParameterizedCommand[T]` type the task, the predicate and the
blocked-reason function with `T`. `execute`, `can_execute` and `blocked_reason` take `parameter: T` with no default, so
a call with no argument is a type error and a run-time `TypeError`. The `ReasonedCommand` protocol also serves plain
commands and stays as it is. No run-time type check is added: an explicit `None` still reaches the predicate and the
task.

**Why:** the spec states `T`, and the other four flavors type it so; ADR-0009 §4 calls an unlisted difference drift. A
handler typed `T | None` stays valid, because a callable's parameter type is contravariant; only a no-argument call
breaks. ADR-0312 already records that Python passes an absent value only when `T` admits it.

Owner decision, 2026-12-13: accepted.

## 3. Consequences

- A source break in the next Python release, which ADR-0231 already makes a major. Migration: declare
  `RelayCommandOf[T | None]` when `None` is a valid parameter, and always pass an argument.
- `RelayCommandOf[T]` no longer matches the `Command` protocol, whose parameter is optional. The command wrappers stay
  typed for `Command`, so wrapping a parameterized command takes a cast; they still forward the parameter at run time.
- The public API listing changes for the three classes; ADR-0009 is not edited, because this fixes drift.

## 4. Rejected alternatives

- Keep `T | None = None` and list it in ADR-0009: the task would receive `None` against its declared type, and every
  consumer keeps the `None` guards.
- A narrow 3.x exception in ADR-0009: a correct program can call `execute()` without an argument today, and a major is
  already planned.
- Keep a run-time default behind `TYPE_CHECKING` overloads: two signatures for one method, and the API baseline would not
  show the real contract.
