# ADR 0453 — VMx ships no `ChoiceVM`; an N-way modal choice is `ModalVM` plus one select command

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 19 §3; no conformance ID)
- **Clarifies:** [ADR-0072](0072-vm-backed-modal-presentation.md) §3 (the consumer keeps the
  state of a domain modal)
- **Related:** [ADR-0019](0019-localization-hooks.md),
  [ADR-0210](0210-rust-crud-gates-modal-present-approval-completion.md),
  [ADR-0319](0319-modal-dismissal-signal.md), ADR-0449, #619, #593, #2181.

## 1. Context

`Present` is the path for a dialog that the fixed methods do not cover, such as a prompt with
more than two options ([chapter 19 §3](../19-dialogs.md)). #619 asked for a `ChoiceVM` type
for this case: a prompt, its options, a default option and a cancel result. The
upstream-candidates plan (D31) declined popup classes and sent their choice part to the same
issue.

Consumers write this choice by hand. aws-tui wraps `ModalVM` in two facades with one command
per option, 434 lines in total, and one of them has three options. A private TypeScript
consumer has its own choice type, and its options can be blocked. The rules of `ModalVM` and
of a command predicate already cover each case:

| Case                         | Rule that already covers it                                   |
| ---------------------------- | ------------------------------------------------------------- |
| A choice                     | The first `Dismiss` wins (`DIA-012`).                         |
| A cancel                     | `Dismiss(cancellationResult)` or `Dispose()`.                 |
| A second choice              | The predicate is false, and `Dismiss` is idempotent.          |
| An unknown option            | The predicate is false.                                       |
| A disabled option            | The predicate is false.                                       |
| Disposal before a choice     | The modal completes with the cancellation result (`DIA-011`). |
| Disposal after a choice      | The choice stands.                                            |
| A dismissal by the host      | The dismissal signal tells the command (`DIA-014`).           |
| Use without a dialog service | The owner awaits the completion of the modal.                 |

## 2. Decision

1. VMx adds no `ChoiceVM` type in any flavor.
1. An N-way modal choice is an application view-model. It holds a `ModalVM<T>`, a list of
   application-owned options and one parameterized relay command.
1. The predicate of the command is true when the modal is not dismissed, the options contain
   the value, and that option is enabled. The task calls `Dismiss` with the value.
1. The dismissal signal of the modal (ADR-0319) triggers the command. A bound control is then
   also told when the host, a cancel or a disposal dismisses the modal.
1. The view-model owns the modal and the command and disposes both.
1. The text of an option is application text. Core never localizes it (ADR-0019).

`ChoiceState` (ADR-0449) answers a different need. It holds one current value among several,
which can change many times. This choice is made once: it has an awaited result and a cancel
result.

## 3. Consequences

- Chapter 19 §3 names the composition, and the ModalVM page shows it as a checked TypeScript
  recipe.
- A dialog service receives only the `ModalVM`. The application still tells its host which
  view-model belongs to that modal, because ADR-0072 §3 prescribes no view registry.
- No library code, conformance ID or public API changes.

## 4. Rejected alternatives

- **A `ChoiceVM` type with a prompt, options, a default and a cancel result.** It adds a
  public type to five flavors for one predicate and one `Dismiss` call.
- **A `Choose` method on `IDialogService`.** It is the N-way `Confirm` that ADR-0072 §4
  rejected.
- **A `ChoiceOption` type for modals.** `ChoiceState` brings the option rows that a lasting
  choice needs. A prompt uses application records.
- **A default option in core.** The view focuses the default option. The application can keep
  it in a field of its own.
- **A `RaiseCanExecuteChanged` call in the task, without the trigger.** It covers only a
  choice. After a dismissal by the host, a bound button stays enabled.
