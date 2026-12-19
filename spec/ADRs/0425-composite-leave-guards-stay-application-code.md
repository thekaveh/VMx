# ADR 0425 — CompositeVM leave guards stay application code; no asynchronous IClosable

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0010](0010-capability-micro-interfaces.md),
  [ADR-0201](0201-notes-showcase-interaction-and-theme-policies.md), #1648, #403, #377.

## 1. Context

### 1.1 Current behavior

`CompositeVM` changes `Current` after structural checks only (chapter 06 §3 and §3.1). A selection
depends on membership, status, disposal and transaction state. The child that the user leaves is
not asked, so it cannot delay or refuse the change.

`IClosable` (chapter 14 §2.4; Swift and Rust `Closable`) declares a synchronous `can_close()` and
`close()`. No library type reads it in any flavor: a search for `canClose(`, `can_close(` and
`CanClose(` in the library sources finds only the five declarations and the C# API baseline. A
child whose `can_close()` returns `false` is still left.

The issue asked whether VMx should add an asynchronous leave guard, with five implementations,
three `COMP` IDs and an aws-tui pilot.

### 1.2 Consumer evidence

- aws-tui (`AthenaAuthoringVM.confirm_replacement`, `src/aws_tui/vm/athena/authoring_vm.py` at
  `fed196ea`) awaits a confirmation before it replaces editor content. It does not guard a
  `CompositeVM` selection.
- A private TypeScript consumer writes its exit and replace decisions twice. Neither uses
  `IClosable` (supplied observation).
- The four flagship apps discard a draft on a note switch with no prompt (ADR-0201 §2.2). A prompt
  was rejected because it "needs a selection veto in four UI toolkits".

So no consumer in or outside the repository would use a library selection guard.

## 2. Decision

VMx adds no leave-guard capability, no asynchronous form of `IClosable` and no guarded selection
member to `CompositeVM` in any flavor. The `Current` setter, `select_component` and `IClosable`
keep their current contracts.

An application that must ask the current child before a switch does it in its own code:

1. It awaits its own `canLeave` callback for the current child.
1. It checks again that the selection did not move and that `can_select_component(next)` still
   holds.
1. Only then it calls `select_component(next)`.

The composite-family docs page shows this as a TypeScript recipe, `selectGuarded`, with a test for
each rule below. The seven questions of the issue are answered in §2.1 to §2.7.

### 2.1 Capability or asynchronous IClosable

Neither. The guard is an application callback.

### 2.2 Entry point

None in the library. The recipe wraps `select_component`.

### 2.3 Overlapping switches

The first guard that resolves with consent wins. A guard that resolves after the selection moved
returns `false` and changes nothing. A view-model that needs one prompt at a time runs the guarded
switch inside an `AsyncRelayCommand` task, as ADR-0361 decides for #377.

### 2.4 Disposal while a guard is pending

The check after the guard fails. The recipe returns `false`, changes nothing and throws nothing.

### 2.5 Child removal and close()

The guard is not asked. Removal and `close()` are the application's own actions.

### 2.6 Ownership

#1648 owns the `CompositeVM` selection recipe. #403 owns the `DiscriminatorVM` route recipe
(ADR-0386).

### 2.7 ADR-0201 §2.2

No change. The showcases keep discarding the draft on a note switch.

## 3. Consequences

- One docs section (composite-family page §6.2.6.3.3) and one TypeScript test file
  (`langs/typescript/tests/unit/compositeLeaveGuardRecipe.test.ts`).
- The page's cross-language table names the select and can-select members of each flavor.
- No API, spec chapter or conformance change. `IClosable` stays as ADR-0010 defines it.

## 4. Rejected alternatives

- A new `ILeaveGuard` capability with `trySelectAsync`: five implementations and three `COMP` IDs
  with no consumer in the repository.
- An asynchronous `IClosable`: it breaks the shipped synchronous member in five flavors (C#
  `PublicAPI.Shipped.txt` line 92).
- A selection veto in the `Current` setter: it changes chapter 06 §3 for every caller, and a setter
  cannot await.
- The aws-tui pilot: its flow is not a composite selection, so it cannot test this decision.

## 5. Revisit

Reopen only when two consumers show a guarded `CompositeVM` switch that the recipe does not cover,
each with a code pointer.
