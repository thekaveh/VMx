# ADR 0458 — React modal hosts stay application code

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0029](0029-dialog-service-in-core.md),
  [ADR-0072](0072-vm-backed-modal-presentation.md),
  [ADR-0319](0319-modal-dismissal-signal.md),
  [ADR-0394](0394-focus-requests-are-an-app-owned-recipe.md), #413, #619, #1638, #1665.

## 1. Context

A `ModalVM` holds the result of a modal, and `IModalDialogService.present` asks the host to
draw it (ADR-0072). VMx ships no React host for them. #1665 asked whether
`@thekaveh/vmx-react` should ship one.

A host needs a policy for a request that arrives while a dialog is open. Chapter 19 §6
permits a queue, a rejection or an overlap. The React guide showed only the queue of the
Notes Showcase. That queue is right for its confirm, notify and save dialogs, because none of
them opens another dialog. A queue is wrong when an open dialog asks for a confirmation and
waits for the answer. The queue holds the confirmation until the dialog closes, and the
dialog waits for the confirmation, so neither one settles.

A stack solves this case. Since ADR-0319 a modal reports its dismissal inside `dismiss`, so a
stack in React needs only one list and one component.

## 2. Decision

1. `@thekaveh/vmx-react` ships no modal host component and no modal hook.
1. A host queues its dialog requests while no open dialog can ask for another dialog and wait
   for it. It stacks them when one can.
1. The React guide §9.8.7 states this rule and shows a checked stack for `present`.
1. The Notes Showcase keeps its queue.
1. Reopen this decision when this repository has two React hosts that present a `ModalVM` with
   the same stack code.

Rule 1 has three reasons:

- **Most of a host differs between applications.** ADR-0072 §3 leaves the mapping from a modal
  to its view to the host. Focus, Escape and styling are the larger part of that mapping, and
  ADR-0394 keeps them in the application.
- **The part that knows VMx is small.** It lists the open modals and drops one when
  `dismissed` emits.
- **It would have no user in this repository.** No example application or starter presents a
  `ModalVM`.

## 3. Consequences

- An application that stacks copies the recipe and writes its own focus and Escape handling.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A modal host component in `@thekaveh/vmx-react`.** It would own the focus, Escape and
  styling that ADR-0072 and ADR-0394 leave to the application, or it would leave them out and
  save little.
- **A modal stack service in core.** ADR-0029 leaves host adapters to the applications.
- **A stack in the Notes Showcase.** None of its dialogs opens another one, so the change would
  add code without a use.
- **A stack that waits for `completion`.** It draws a dismissed modal for one more render.
