# ADR 0369 — VMx ships no optimistic-mutation adapter; a revision-checked rollback is a pattern

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0143](0143-formvm-single-flight-approval.md), [ADR-0049](0049-v3-command-semantics.md), #385, #384, #323.

## 1. Context

An update shown before the server confirms it is an optimistic change. FormVM approval persists
first and commits the reset and snapshot only after the persister succeeds, so an optimistic change
is a different policy. Consumers build it alone.

Instant feedback for small toggles is common. The async command in each flavor sends a task failure
to its error stream rather than to the caller. No flavor, example, docs page or spec chapter names
an optimistic change. The FormVM success sequence (persist, then reset, then `OnApproved`) is
normative.

## 2. Decision

1. VMx ships no optimistic-mutation adapter, compensation service or optimistic FormVM approve in
   any flavor. The FormVM success sequence of spec chapter 20 §5.1 stays.
1. An optimistic change belongs to the view-model that shows it: apply at once, send with an async
   command, and on failure roll back only while a revision counter shows no later change and the
   view-model is not disposed. The error reaches the command's error stream.
1. Resource ownership of pending values, retries and conflict screens stay application code.
1. The patterns page shows this as a checked pattern ("An Optimistic Change With A Checked
   Rollback").
1. The question reopens when two consumers show, with their code, a compensation need this pattern
   cannot meet.

**Why:**

- The pattern is about sixty lines on shipped primitives, and it answers the core risk of this
  issue: a blind rollback over a later change. The recipe test passes four cases: a success keeps
  the change, a failure rolls back and reports once, a later server value is not rolled back, and
  nothing is published after disposal.
- The FormVM success sequence stays normative. An optimistic mode in FormVM would change it in five
  flavors.

## 3. Consequences

- No library code, public API, spec chapter, conformance ID, version or CHANGELOG changes in any
  flavor.
- The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **`optimistic.run({ apply, persist, reconcile, compensate, expectedRevision })`.** No consumer,
  and reconcile and conflict policy are application choices.
- **An optimistic mode for FormVM approve.** It changes a normative sequence in five flavors.
- **A shared patch abstraction with #384.** #384 ships no patch API either.
