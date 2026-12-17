# ADR 0368 — VMx ships no undo and redo history service; an editor keeps its own history

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 20 §1.1; no conformance ID)
- **Amends:** [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md) §2.6
  (the undo and redo deferral)
- **Related:** [ADR-0040](0040-iproperty-not-adopted.md), [ADR-0049](0049-v3-command-semantics.md),
  #384, #79, #593, #365, #1707, #323.

## 1. Context

VMx commands are fire-only. Spec chapter 20 §1.1 and ADR-0051 §2.6 listed a command-level undo and
redo stack as deferred future work, next to the `IRepository<T>` port. No flavor or example has an
undo command.

Demand has one owner so far. The private application's snapshot history has one owner, and aws-tui
has no view-model undo, because its view owns native undo. A snapshot history over immutable form
models is about sixty lines on shipped primitives: a model is a value, so each step is a copy.

## 2. Decision

1. VMx ships no undo/redo history service, reversible-patch API, snapshot history type, document
   state type or save lease, in core or in an opt-in package. This amends ADR-0051 §2.6, which listed
   undo and redo as deferred future work. Its `IRepository<T>` deferral stays.
1. An editor keeps its own history: stacks of immutable models, recorded only by the editor's own
   edit path, cleared on approve and deny, with undo and redo commands. The FormVM docs page shows
   this as a checked recipe ("Undo And Redo In The Editor").
1. Dirty state against a saved baseline, content revisions and save leases belong to #365, not to a
   history.
1. A primitive family whose model computes the inverse of its own edits (the node-graph proposal
   #1707) decides its history in its own ADR; it does not reopen a generic service.
1. The question reopens when two consumers ship the same history type, with their code.

**Why:**

- The recipe test passes five cases: undo and redo step through edits, a new edit clears redo, only
  `edit` records, the capacity drops the oldest step, and approve and deny clear the history and
  notify both commands.
- Closed #79 rejected a mutation stream and a command-history tap, and endorsed explicit snapshots.
  The recipe uses explicit snapshots only.
- Document state (dirty against a saved baseline, a content revision, a save lease) is #365's
  subject, not a history.

## 3. Consequences

- Spec chapter 20 §1.1 changes wording only: no behavior, conformance ID, version, API or CHANGELOG
  changes. `spec/VERSION` is unchanged.
- ADR-0051 and its registry cell gain the back-link. The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **An opt-in history service over consumer apply and revert patches.** There is no second consumer,
  and inverse correctness stays domain code either way.
- **`UndoHistory<S>` with `capture()` and `apply(state)`, gates and rebaseline (from #593).** One
  owner, and the recipe covers the shape.
- **A document-state type with `lease()` and `markSaved(lease)`.** #365 owns captured revisions.
- **Keeping undo and redo listed as deferred future work.** It invites a package that no evidence
  supports.
