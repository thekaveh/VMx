# ADR 0456 — VMx ships no labelled command record

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0013](0013-notification-service.md),
  [ADR-0019](0019-localization-hooks.md),
  [ADR-0330](0330-command-blocked-reason.md),
  [ADR-0345](0345-typescript-typed-capability-check-and-no-projection.md),
  [ADR-0423](0423-no-key-binding-table-package.md),
  [ADR-0430](0430-no-agent-or-script-tool-surface.md),
  [ADR-0449](0449-choice-state.md), #593, #616, #1644, #1645.

## 1. Context

A VMx command has no id and no label ([chapter 04 §1](../04-commands.md)). An action bar
needs both a command and its display text. #1644 asked whether VMx should ship a record that
pairs them, perhaps with an id, a group, keywords and a shortcut hint.

In four flavors the Notes Showcase defines such a record for itself. Each one has two
fields, and only the language idiom differs:

| Flavor     | Record in the Notes Showcase                                              |
| ---------- | ------------------------------------------------------------------------- |
| C#         | `ActionVM(string Label, ICommand Command)`, a record                      |
| Python     | `ActionVM` with `label` and `command`, a frozen data class                |
| TypeScript | `ActionVM` with `label` and `command`, an interface                       |
| Swift      | `ActionVM` with `label` and `command`, a struct that compares by instance |
| Rust       | none; the terminal app has no action bar                                  |

One external application was inspected. aws-tui, at commit `fed196ea`, has 96 actions. Each
one has an id, a label, a category, keywords, service ids and a key source
([`action_catalog.py`](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/chrome/action_catalog.py#L11-L33)).
A separate table maps each id to a plain function, not to a VMx command
([`actions.py`](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/ui/actions.py#L31-L44)).
So aws-tui could not use a record that holds a command.

## 2. Decision

1. VMx ships no `ActionVM`, no other labelled command record and no action catalog, in core
   or in an optional package. An application keeps a record of its own.
1. The reason that a command is blocked stays on the command (ADR-0330). A record needs no
   field for it.
1. The command families page shows the record in all five flavors.
1. Reopen this decision when two applications keep VMx commands in an action record and need
   the same behavior from it, not only the same fields.

Rule 1 has three reasons:

- **The fields are application vocabulary.** Chapter 17 §2 names command labels as text that
  an application resolves itself. An id, a group and keywords serve the palette or the menu
  of one application. A shortcut hint belongs to key handling, which stays in the host
  (#593, ADR-0423).
- **The record has no behavior.** A `ChoiceOption` has a label too (ADR-0449), but
  `ChoiceState` computes which row is current, enabled or next to the current one. An action
  record has nothing to compute.
- **The saving is small.** A library type would add a public type in five flavors to save two
  fields in each application.

## 3. Consequences

- The scenario contract of the Notes Showcase keeps its local `ActionVM`.
- An action id is application data. ADR-0423 and ADR-0430 name a command identity as a
  condition for their reopening. This decision leaves both conditions as they are.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A core record with an id, a label and a command.** It puts application vocabulary in core,
  in five flavors, for a small tuple.
- **An optional package, as for notifications (ADR-0013).** It would be a package for one type.
- **A catalog with lookup by id.** It is an application registry. #593 item 2 declined it.
- **A field for a shortcut hint.** Key handling stays in the host.
