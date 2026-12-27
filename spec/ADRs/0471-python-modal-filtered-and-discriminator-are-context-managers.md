# ADR 0471 — Three more Python view-models are context managers

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (Python flavor only; no chapter changes)
- **Extends:** [ADR-0346](0346-python-view-models-are-context-managers.md) §2 rule 1. Related:
  [ADR-0084](0084-cross-cutting-disposal-invariant.md), #1615, #3001.

## 1. Context

ADR-0346 rule 1 states the rule for every Python view-model with a terminal `dispose()`, and then
lists classes. Rule 4 lists what was not added. Neither list names `ModalVM`,
`FilteredCompositeVM`, its subclass `ScoredFilteredCompositeVM` or `DiscriminatorVM`. Each of them
is an exported view-model with a terminal, idempotent `dispose()`, and `with modal:` was an error.

## 2. Decision

1. `ModalVM`, `FilteredCompositeVM` and `DiscriminatorVM` take the private mixin
   `_DisposalScope`. `ScoredFilteredCompositeVM` inherits it.
1. Rules 2 and 3 of ADR-0346 apply. Entering returns the object and constructs nothing. Leaving on
   any path calls `dispose()`, and the exception is not suppressed.
1. For `ModalVM`, `dispose()` dismisses the modal with its cancellation result, unless a result was
   already set. For `FilteredCompositeVM`, it does not dispose the source composite.

## 3. Consequences

- The Python API baseline gains `__enter__` and `__exit__` on the four classes.
- The "Not added" list of ADR-0346 rule 4 does not change.
- No other flavor and no conformance ID changes.

## 4. Rejected alternative

- **Record the classes as not added.** Each class fits ADR-0346 rule 1, and no reason for an
  exception exists.
