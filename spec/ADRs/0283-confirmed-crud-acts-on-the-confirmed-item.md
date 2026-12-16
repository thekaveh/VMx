# ADR 0283 — A confirmed modeled-CRUD action runs only on the item confirmed

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 06 §7; chapter 12 `COMP-056`)
- **Extends:** [ADR-0016](0016-modeled-crud-commands.md). Related: [ADR-0049](0049-v3-command-semantics.md), [ADR-0210](0210-rust-crud-gates-modal-present-approval-completion.md), #1906, #1652.

## 1. Context

`ModeledCrudCommands` (chapter 06 §7) gives a composite three commands: create, update
the current item, and delete the current item. A supplied confirm delegate wraps the update
or delete in a `ConfirmationDecoratorCommand`. The decorator asks the delegate first and
runs the inner command after the delegate resolves. The inner command reads `current()`
when it runs. So a selection that changes while the prompt is open makes an approved Update
or Delete act on an item the prompt did not name. For Delete, the user loses an item they did
not confirm.

## 2. Decision

The helper wraps each supplied confirm delegate. It reads `current()` immediately before it
calls the delegate; that item is the confirmed item. After the delegate resolves `true`, the
decorated command runs the action only while `current()` returns that same item (identity:
reference, `is`, `===`, or the flavor's id equality in Rust). Otherwise the command completes
without running the action and without an error. An unapproved answer is unchanged.

Rust's helper requires `VM: PartialEq`, so the identity check compares the items' ids. This is
a public-API change in the unreleased 0.37.0.

**Why:** the prompt names the item that is current when it opens, so the rule binds the
action to exactly that item in every flavor. The change stays inside the helper: the public
types, `ConfirmationDecoratorCommand`, and chapter 04 §8.3 do not change.

## 3. Consequences

- A selection change while the prompt is open skips the action.
- On a multi-threaded dispatcher, another thread can change the selection between the check
  and the action. The rule covers changes made while the prompt is open.
- Rust's `ModeledCrudCommands` gains the `PartialEq` bound, recorded as a breaking change in
  the unreleased 0.37.0 changelog.

## 4. Rejected alternatives

- Run the action on the recorded item even after the selection moved. It can update or
  delete an item that is no longer current, or no longer a member.
- Capture the item in `Execute` before the decorator runs. Python and Swift would need a new
  decorator type, or a change to `ConfirmationDecoratorCommand`, which is public in five
  flavors.
- Pass the item to the confirm delegate. It changes the delegate signature in five flavors.
