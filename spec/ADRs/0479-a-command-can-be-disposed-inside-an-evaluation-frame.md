# ADR 0479 — A command can be disposed inside an evaluation frame

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rule when the
  flavors land)
- **Clarifies:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md)
  §2.5 rule 2 and §2.6 rule 1. Related:
  [ADR-0068](0068-disposed-relay-commands-are-inert.md),
  [ADR-0134](0134-disposed-command-wrappers-are-inert.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md), #3098.

## 1. Context

An evaluation frame is a running evaluation that records the nodes it reads, such as a
computed or a command predicate. A library operation inside one is refused
([proposal](../proposals/2026-11-15-registered-reactive-state.md) R5.7, R16.7).

A predicate can dispose its own command. Chapter 04 §8.4 and `CMDD-013` say that this
disposal takes effect. The proposal did not say whether the disposal of a command is a
library operation, and the flavors read it in different ways:

- Swift refused it, and the refusal ended the process.
- Rust refused it, and the command stayed alive.
- Python, C# and TypeScript have no refusal. The plans for TypeScript (#2137) and C# (#2138)
  name one.

## 2. Decision

1. The disposal of a command is not one of the library operations that a frame refuses. It
   takes effect in every frame, also in the command's own predicate, which then reads
   `false`.
1. The disposal runs untracked, as a library operation does.
1. The final notification commits the command's raise node, so a frame that read
   `canExecute()` reads it again. Inside an evaluation frame this commit waits until the
   outermost evaluation returns.
1. `ModeledCrudCommands` follows the same rule, because its disposal only disposes
   commands.
1. `execute()`, `executeAsync()` and `cancel()` stay refused. So does the disposal of a
   view-model, a collection or another library object.

## 3. Consequences

- Chapter 04 §8.4, `CMDD-012` and `CMDD-013` do not change, and no conformance ID is added.
- Swift and Rust change. Both internal switches are off by default, so no released behavior
  changes.
- #2137 and #2138 leave `dispose()` out of their refusal lists.

## 4. Rejected alternatives

- **Refuse the disposal in every flavor.** Chapter 04 §8.4 and `CMDD-013` would change, and
  each flavor would need code for the refusal.
- **Commit the raise node never, or at once.** Without the commit, a computed over
  `canExecute()` keeps `true` for a disposed command. At once is not possible, because a
  node cannot be marked while it evaluates.
