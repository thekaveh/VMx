# ADR 0437 — VMx ships no Textual adapter package yet

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0029](0029-dialog-service-in-core.md),
  [ADR-0132](0132-python-thread-safe-asyncio-foreground-delivery.md),
  [ADR-0428](0428-vue-adapter-package.md), #1668.

## 1. Context

VMx keeps its Textual binding adapter as example code, in
`examples/python/textual/notes_showcase`. The scenario proposal keeps binding packages out of
the showcase and leaves a promotion to a later change
(`spec/proposals/2026-05-29-notes-showcase-scenario.md`, non-goal N1). #1668 asked whether to
publish the adapter as an optional package now.

- One Textual application outside this repository is known to use VMx: aws-tui. It wrote its
  own binding layer, and it has not piloted this adapter. The React package shipped after three
  consumer pilots (`docs/maintenance/2026-08-10-vmx-react-consumer-pilots.md`). The Vue package
  has one consumer, which pilots it before the first release (ADR-0428).
- The adapter is not ready to freeze as an API. `bind_derived_property`, `on_derived_change`,
  `bind_observable_list` and the row updates of `bind_collection` still run on the thread that
  made the change, not on the App thread.
- A package needs a PyPI project, a release workflow, a version line and a changelog. The core
  `vmx` project publishes no extras, and it depends only on `reactivex` and
  `typing-extensions`.

The cost that aws-tui shows is the release of bindings at unmount. Its subscription mixin
leaves that call to each widget, and a widget that forgets the call leaks a subscription
([`_subscriber.py` L8-L16](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/ui/widgets/_subscriber.py#L8-L16)).
The mixin does this to avoid a `super().on_unmount()` rule. Textual needs no such rule: it
calls the unmount handler of every class that the widget inherits from.

## 2. Decision

1. VMx ships no `vmx-textual` distribution and no `vmx[textual]` extra now.
1. The adapter stays example code. The Textual guide (`docs/content/integration/textual.md`) is
   the supported way to bind Textual widgets.
1. The adapter gains `BindingOwner`, a widget mixin that disposes the bindings it holds at
   unmount. A binding that it receives after unmount is disposed at once. Six showcase widgets
   use it in place of a hand-written `on_unmount`.

## 3. Consequences

- The adapter may change without notice. An application copies what it needs.
- `BindingOwner` is example code to copy. The guide shows it as a checked snippet.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A separately versioned `vmx-textual` distribution now.** It has one possible consumer, an
  unfinished thread rule and a new release line to maintain.
- **A `vmx[textual]` extra in the core package.** It ties the core release to Textual and adds
  a framework dependency to the core project.
- **An open evaluation.** The evidence above is enough to decide, and section 5 states what
  changes the answer.

## 5. Reopen conditions

Reopen this decision when both conditions are true:

1. At least two Textual applications outside this repository use VMx, and one of them pilots
   the showcase adapter.
1. Every bridge in the adapter's `__all__` writes widgets only on the App thread.
