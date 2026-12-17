# ADR 0356 — No decorator gate helper; a relay command gates a borrowed command on an outside input

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0012](0012-command-decorators.md),
  [ADR-0086](0086-imperative-command-requery.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md), #372, #1580, #323.

## 1. Context

`wrapWith` builds a `DecoratorCommand`, which takes an extra predicate but no stream that
says when the predicate's input changed. A decorator forwards only its inner command's
`CanExecuteChanged`, and its predicate is read with the inner command's `canExecute`. A
throwing predicate reads as `false`.

ADR-0235 makes that predicate tracked for inputs that are reactive-graph nodes (#1580).
Its rule 8 leaves inputs outside the graph to relay triggers, and it leaves the design of
decorator gates open. This ADR closes that question for inputs outside the graph, such as
a host flag with a change stream or host state. The inner command's own raises and the
relay's triggers are the only raise paths a relay needs.

## 2. Decision

1. VMx adds no decorator gate helper. There is no `when(command, { predicate, changes })`,
   no `whenValue(command, booleanValue)` and no trigger parameter on `wrapWith`. VMx adds
   no opt-in predicate-error hook either.
1. To gate a command on an input outside the reactive graph, build a relay command whose
   predicate reads the input and the inner command, whose task runs the inner command, and
   whose triggers merge the inner command's change stream with the input's stream.
   Disposing the relay releases both subscriptions and leaves the inner command to its
   owner. A Boolean `DerivedProperty` works the same way through its change stream.

The recipe in `langs/typescript/tests/unit/decoratorGateRecipe.test.ts` is the pinned form,
and `docs/content/primitives/command-families.md` §6.3.5 shows it.

**Why:**

- The recipe works today with shipped API in all five flavors. Every relay builder takes
  trigger streams. A TypeScript prototype gave one raise per host event, one per inner
  raise, none before the first event, a correct `canExecute()` after construction, and a
  released host subscription after `dispose()`.
- No consumer needs a helper. The note form's approve command is a relay, not a decorator,
  and its `#form` rebinding already raises through `#emitDraftChanges`. The only fluent
  `wrap_with` in the examples is the Rust terminal app, which checks `can_execute` on each
  key press.
- A gate helper would add a sixth raise path, to be kept additive with the tracked,
  trigger, execution-state and imperative raises (ADR-0235 §2.2 rule 4), in five flavors,
  for no measured need.
- The predicate-error hook needs a deduplication rule, because `canExecute` runs on every
  render, and Swift would need a throwing predicate overload. Chapter 04 §2 keeps a
  throwing predicate as `false`.

## 3. Consequences

- No API changes, and no conformance ID is added. Nothing public changes.
- ADR-0235 §2.2 rule 8's open question about decorator gates is settled by this ADR.
- The recipe keeps working after #1580, because its trigger raises and the tracked raises
  add up (ADR-0235 §2.2 rule 4).

## 4. Rejected alternatives

- **`when(command, { predicate, changes })`.** It duplicates relay triggers and needs a
  new public type and conformance IDs in five flavors.
- **`whenValue(command, booleanValue)`.** A Boolean `DerivedProperty` already feeds the
  recipe through its change stream.
- **A trigger parameter on `wrapWith`.** It changes five shipped fluent signatures for the
  same result.
- **The opt-in predicate-error hook (plan decision D26).** It has no consumer, and no
  deduplication rule fits a predicate called on every render.
