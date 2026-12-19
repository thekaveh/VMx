# ADR 0427 — Async command steps use a native async task, not a sequence helper

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 04 §8.1 and §9.3)
- **Related:** [ADR-0027](0027-fluent-command-extensions.md),
  [ADR-0056](0056-v3-async-command-cancellation.md),
  [ADR-0134](0134-disposed-command-wrappers-are-inert.md),
  [ADR-0145](0145-confirmation-awaits-async-inner.md), #363, #323, #369.

## 1. Context

Roadmap #323 items F29, F31 and E02 asked for an await-aware command sequence: one
command that runs async steps in order, each step starting when the previous one has
completed ("save completes before refresh starts").

`CompositeCommand` (chapter 04 §8.1) calls `Execute` on each enabled child in
constructor order. `PrecedeWith` and `SucceedWith` (§9.2, §9.3, ADR-0027) build a
two-child `CompositeCommand`. `Execute` returns `void` in every flavor, so the composite
starts an async child and moves on without waiting. This broadcast is a contract. The
gap is in the docs: §9.2 and §9.3 say a command "executes first", and a reader cannot
tell that this means "starts first".

The only consumer case on record is the notes-showcase form. Its `approveAsync` awaits
the approval and then awaits `refreshTagSuggestionsAsync()`. The step between the two
awaits (skip when the note was not saved, post a toast) is consumer logic.

Rust has no `executeAsync` on its command trait. Its async commands return `AsyncValue`
handles through `as_async()`, and Rust composes them natively.

## 2. Decision

No sequence helper is added in any flavor. The supported pattern for ordered async steps
is an async command whose task awaits each step in turn.

Chapter 04 states the rule in two places:

- §8.1: `Execute` does not wait for an asynchronous child. It calls the child's
  `Execute`, which starts the child's work, and then moves on to the next child. The
  order in which asynchronous children complete is not specified.
- §9.3: In §9.2 and §9.3, "first" and "second" are invocation order (§8.1). To run
  asynchronous commands one after another, each starting when the previous one has
  completed, await each command's `ExecuteAsync` inside one asynchronous command.

**Why:**

- The native form is short and complete. An `AsyncRelayCommand` task that awaits
  `save.executeAsync(signal)` and then `refresh.executeAsync(signal)` waits for each
  step. It stops on the first failure, because the awaited promise rejects (§10.4). It
  passes cancellation through the signal (§10.1, §10.3). It shows busy state through
  `isExecuting` and `canExecute` (§10.2). The recipe is eight lines of task code.
- A helper call such as `sequenceAsync([validate, save, refresh], { admission })` saves
  about three lines. It needs five-flavor rules for admission, mixed result types,
  eligibility changes during a run, borrowed ownership and disposal during an await.
- The consumer case has logic between its steps that a generic sequence cannot express.
- `ICommand.Execute` returns `void` in every flavor. An awaiting broadcast would change
  a shipped contract. Only the docs gap is a defect.
- Rust would need a sixth shape for a cross-flavor helper.

**Rejected:**

- **`sequenceAsync([...steps], options)` in five flavors.** The gain over the native
  task is small, and the contract surface is large.
- **An awaiting `CompositeCommand`, or an awaiting `PrecedeWith` / `SucceedWith`.** It
  changes a shipped contract; `Execute` returns `void`.
- **A typed operation pipeline.** It is handled and rejected separately in #369
  (ADR-0353).

## 3. Consequences

- No API changes in any flavor. `CompositeCommand`, `PrecedeWith`, `SucceedWith` and
  every `CMD-*` and `CMDD-*` test stay as they are. No conformance ID is added.
- The command-families docs page has a checked TypeScript recipe for ordered async
  steps. It is the supported pattern. Its test runs the recipe for order, failure,
  cancellation and admission.
- Cancel the sequence, not a step. A step's own `Cancel()` completes quietly (§10.3),
  so the sequence goes on to the next step. A step that must stop the sequence when it
  is cancelled is built with `ThrowOnCancel()`.
- C#, Python and Swift write the same task with `await`. Rust starts each step with
  `as_async()` and waits on its `AsyncValue` before it starts the next.

## 4. Rejected alternatives

- **`sequenceAsync([...steps], options)`.** The native task is about eight lines. The
  helper call is about five lines plus its options, and it adds a contract in five
  flavors for admission, mixed results, eligibility changes, ownership and disposal.
- **An awaiting `CompositeCommand`, `PrecedeWith` or `SucceedWith`.** `Execute` returns
  `void` in every flavor, and the broadcast is a shipped contract (§8.1, §9.2, §9.3).
  Changing it would change when each later child starts.
- **A typed operation pipeline.** Rejected in #369 (ADR-0353): commands return no
  value, and one async task passes results between its steps.
