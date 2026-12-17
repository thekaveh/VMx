# ADR 0361 — Confirmation that runs once at a time is asked inside an async command

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0049](0049-v3-command-semantics.md),
  [ADR-0056](0056-v3-async-command-cancellation.md),
  [ADR-0134](0134-disposed-command-wrappers-are-inert.md),
  [ADR-0145](0145-confirmation-awaits-async-inner.md), #377, #376, #1595, #369, #323.

## 1. Context

`ConfirmationDecoratorCommand` (spec 04 §8.3) asks its confirm delegate once per call. It keeps
no in-flight state and takes no cancellation, so two quick calls can open two prompts, and a
caller cannot cancel a pending prompt. The issue asked for an await-aware, single-flight,
cancellable confirmation wrapper.

`AsyncRelayCommand` already drops a start while a run is in flight (spec 04 §10.2), and its
`cancel()` and `dispose()` abort the running task's signal (`CMD-012`, `DISP-002`). The prompt
cancellation seam already exists: disposing a `ModalVM` resolves it with its cancellation result
(spec 19 §3), and a host MAY add a signal overload to `confirm` (spec 19 §7).

## 2. Decision

1. VMx adds no confirmation wrapper. `ConfirmationDecoratorCommand` is unchanged in all five
   flavors, as spec 04 §8.3 defines it.
1. Single-flight, cancellable confirmation asks inside the task of an `AsyncRelayCommand`.
1. After the prompt, the task checks the answer, its cancellation and the host predicate, then
   starts the work with the same cancellation. It checks the predicate, not the command's own
   `canExecute`, which is false while the command runs.
1. A host with VM-backed modals disposes the `ModalVM` when the cancellation fires.
1. Keep the decorator for a command you did not build when one prompt per call is acceptable.

The docs page `command-families.md` shows the recipe with checked TypeScript snippets, and
`langs/typescript/tests/unit/confirmInAsyncCommandRecipe.test.ts` pins it against each point of
the old acceptance list.

**Why:**

- The recipe meets every point of the old acceptance list with shipped behavior: one prompt for
  two rapid calls, one fault channel, no work after cancel or dispose, and a skip when the
  command stops being allowed during the prompt.
- The decorator's contract is "no admission or cancellation of its own" (spec 04 §8.3.2,
  `CMDD-016`). Adding them would change every existing confirmation in five flavors.
- The old scope asked for typed inputs and an inner result. `AsyncRelayCommand` has no parameter
  or result in any flavor; #1595 owns parameters and #369 owns results.
- This matches ADR-0360, which rejects admission policies for async commands.

## 3. Consequences

- No API change, no conformance ID, and no flavor change. `CMDD-007` to `CMDD-019` stay as
  they are.
- A plain `confirm` prompt cannot be closed from code. After a cancel, the command stays in
  flight until the user answers, and then it starts nothing.

## 4. Rejected alternatives

- **A new `confirmAsync(command, { confirm, admission })` wrapper.** It duplicates
  `AsyncRelayCommand` admission and cancellation in five flavors.
- **Single-flight inside `ConfirmationDecoratorCommand`.** It changes `CMDD-016` and the
  behavior of every existing confirmation.
- **A signal parameter on the confirm delegate.** It breaks the public delegate type (C#
  `Func<Task<bool>>`, Swift `() async throws -> Bool`, Rust `Fn() -> AsyncValue<bool>`). The
  recipe already hands the task's signal to the prompt.
- **A distinct "skipped" result type.** The task returns nothing. A view-model that needs the
  outcome sets its own state in the task.
