# ADR 0431 — `ModeledCrudCommands` stays synchronous; awaited per-item CRUD is composed

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 06 §7)
- **Clarifies:** [ADR-0016](0016-modeled-crud-commands.md). Related:
  [ADR-0049](0049-v3-command-semantics.md),
  [ADR-0064](0064-swift-composite-group-parity-completion.md),
  [ADR-0210](0210-rust-crud-gates-modal-present-approval-completion.md),
  [ADR-0283](0283-confirmed-crud-acts-on-the-confirmed-item.md),
  [ADR-0361](0361-confirm-inside-async-command.md), #377, #1652, #1906.

## 1. Context

`ModeledCrudCommands` ([chapter 06 §7](../06-composite-vm.md)) builds Create, Update and
Delete commands for the current item of a composite. Its actions are synchronous, and its
confirm delegates take no argument. #1652 asked for an asynchronous form, because the UI
showcases build an awaited Save and a confirmed, awaited Delete for each note by hand.

The showcases need commands on each item ("each note saves and deletes itself"), not
commands on the current item of a composite. No example or starter uses the helper.
`AsyncRelayCommand` already gives such a command its awaitable call, its in-flight state and
its error channel (chapter 04 §10).

## 2. Decision

1. The actions of `ModeledCrudCommands` stay synchronous in all five flavors.

1. Its confirm delegates take no argument. The helper binds a confirmed action to the item
   that is current when the prompt opens, and ADR-0283 §4 rejects passing the item.

1. The type parameters stay as they are:

   | Flavor     | Declaration                                                                                                               |
   | ---------- | ------------------------------------------------------------------------------------------------------------------------- |
   | C#         | `ModeledCrudCommands<M, VM>`                                                                                              |
   | Python     | `ModeledCrudCommands[M, VM]`                                                                                              |
   | TypeScript | `ModeledCrudCommands<M, VM>`                                                                                              |
   | Swift      | `ModeledCrudCommands<VM: AnyObject>` (ADR-0064)                                                                           |
   | Rust       | `ModeledCrudCommands<VM: Clone + PartialEq + Send + 'static>`, without `M`; it compares items with `PartialEq` (ADR-0283) |

1. An application that needs an awaited, confirmed command on each item gives the item its
   own `AsyncRelayCommand`. The command asks for confirmation inside its task (ADR-0361). It
   reads the dialog service when the user acts, so a service that was replaced after the item
   was built is the one that asks. The command-families page has a checked recipe.

## 3. Consequences

- Chapter 06 §7 points to the composition. No library API, version or conformance ID changes.
- `M` stays a type parameter with no runtime use in C#, Python and TypeScript.

## 4. Rejected alternatives

- **An asynchronous overload or option on the helper.** It needs new behavior in five flavors
  and new conformance IDs, and no known application would use it. It would also repeat the
  single-prompt rule of ADR-0361 and the confirmed-item rule of ADR-0283.
- **A separate asynchronous helper.** It costs the same, and commands on each item still need
  their own wiring.
- **Removing `M`.** It breaks a released API and changes no behavior.
- **A confirm delegate that receives the item.** ADR-0283 §4 rejects it.
- **The recipe with `ConfirmationDecoratorCommand`.** #1652 proposed it. That command asks once
  per call and keeps no in-flight state, so two quick calls can open two prompts. ADR-0361 has
  since decided to ask inside the task.
