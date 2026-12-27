# ADR 0353 — Typed operations not adopted; native async functions pass results

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (teaching ADR; no code change)
- **Related:** [ADR-0056](0056-v3-async-command-cancellation.md),
  [ADR-0138](0138-rust-async-value-panicked-outcome.md), #369, #323, #363.

## 1. Context

Roadmap items F30 and E01 asked whether VMx should add a typed operation type, with
`map`, `bind` and zip combinators, so that results pass between async steps as values.
The issue's illustrative pipeline is `save(draft).flatMap((s) => read(s.id)).map(toSummary)`.
Commands return no value in every flavor, and an `AsyncResourceVM` loader is an async
function. The result of one step therefore has to reach the next through an `await` or
a `map` inside that function.

## 2. Decision

Native async functions are the API for passing results between steps. An
`AsyncRelayCommand` task awaits each call and uses its result directly. An
`AsyncResourceVM` loader awaits and maps its result in one expression. No operation
algebra is added in any flavor.

Two workflows compare the forms. Each line count is for the body of the code shown.

| Workflow                                                           | Native form (adopted)                                                                               | Proposed form (rejected)                                                                                                    | Lines                                                                                       |
| ------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- |
| Save, read the saved note, then summarize, inside an async command | Three statements in one task: `await api.save(...)`, `await api.read(...)`, `show(toSummary(note))` | `AsyncCommand.fromOperation(save(draft).flatMap((s) => read(s.id)).map(toSummary))` plus a subscriber that shows the result | About the same length, plus a new type, cold-start rules and one cancellation scope per run |
| An `AsyncResourceVM` loader that reads and summarizes              | `loader: async (signal) => toSummary(await api.read(id, signal))`                                   | `AsyncResourceVM.fromOperation(read(id).map(toSummary))`                                                                    | 1 line each                                                                                 |

> **Note (line counts since this ADR).** First row: the native form is three statements in
> the task; the proposed form is one expression plus a result subscriber. The four rejected
> forms stay under Decision, and §4 points to them.

**Why:**

- The existing contracts already give one error route. An awaited `executeAsync` rejects
  on a fault, and a fire-and-forget `execute` sends it to `errors` (spec 04 §10.4). A
  loader failure becomes `Error` state once (spec 23 §7). An adapter would have to
  reproduce both rules in five flavors.
- Each flavor already has a native composition model: C# `Task` and `await`, Python
  `async def`, TypeScript `Promise`, Swift `async throws`, and Rust `AsyncValue` with
  `map` and `and_then`. Rust's `map` and `and_then` settle the handle when the mapper
  panics (ADR-0138).
- No consumer evidence was cited for such pipelines.

**Rejected:**

- A cold `Operation<Input, Output, Error>` with `map` and `bind` in five flavors. It is
  no shorter than native code, and its law, cancellation and adapter surface is large.
- `zipSequential` and `zipParallel`. Native `await a(); await b();`, `Promise.all`,
  `Task.WhenAll`, `asyncio.gather` and `async let` already name the policy.
- `AsyncCommand.fromOperation` and `AsyncResourceVM.fromOperation`. The builder `task`
  and the `loader` option already take an async function.
- Making the private Rust `Operation<T>` public. It is an internal latest-start-wins
  record, not a composition seam.

## 3. Consequences

- No API change in any flavor. Rust keeps `AsyncValue::map` and `AsyncValue::and_then`.
- The recipe in `docs/content/primitives/command-families.md` (§6.3.6.1, checked against
  `langs/typescript/tests/unit/asyncResultsRecipe.test.ts`) is the supported pattern.
- Ordered steps that pass no result are a separate question, tracked in #363.

## 4. Rejected alternatives

The four rejected forms are listed under Decision. Each is rejected for the reason given
there.
