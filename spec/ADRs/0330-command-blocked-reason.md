# ADR 0330 — Relay and async commands report a blocked reason beside `CanExecute`

- **Status:** Accepted (extended by ADR-0331)
- **Date:** 2026-12-11
- **Spec version:** 3.30.0 (chapter 04 §5.1, §10.2 and §11; chapter 12 `CMD-027` and `CMD-028`)
- **Extends:** [ADR-0086](0086-imperative-command-requery.md). Related:
  [ADR-0019](0019-localization-hooks.md), [ADR-0068](0068-disposed-relay-commands-are-inert.md),
  #616, #593, #1644.

## 1. Context

A gated command says whether it runs (`CanExecute`), but not why it does not.
An application that shows a disabled control with a tooltip keeps a second getter
for the reason beside each gate, and the two drift apart (#593).

Chapter 04 §4 and ADR-0086 give a command one re-evaluation channel,
`CanExecuteChanged`, and its notifications carry no data: a consumer re-reads the
command when it fires. A reason needs no channel of its own. Core cannot supply
the text. ADR-0019 keeps formatting and localization with the application, and a
disposed or in-flight command has no application text to report.

## 2. Decision

One reason function both explains and gates a relay or async command. Each relay
and async command builder takes an optional `BlockedReason(fn)` step, where `fn`
returns application text or null: `() -> string?`, or `(T) -> string?` for a
parameterized command. The query `BlockedReason()` returns the reason; a
parameterized command's query takes the parameter too. A non-null reason always
makes `CanExecute` false, and a null reason says nothing. The rules are the ones
chapter 04 §5.1 states:

1. Without a reason function, `BlockedReason()` returns null and `CanExecute` is
   unchanged.
1. `CanExecute` = not disposed, and not in flight (async), and predicate true (or
   absent), and reason function returns null. The predicate runs first; when it
   returns false, the reason function still runs for `BlockedReason()` but not for
   `CanExecute`.
1. `BlockedReason()` returns null when the command is disposed (it does not call
   the function) or in flight. Otherwise it returns the function's result.
1. A failing reason function is treated like a failing predicate (§2): `CanExecute`
   is false, `BlockedReason()` returns null, and nothing propagates. Rust and Swift
   closures follow their predicate behavior.
1. The function is evaluated on each read; nothing is cached.
1. `CanExecuteChanged` is the only notification. `RaiseCanExecuteChanged()` and
   triggers cover reason inputs.
1. Parameterized commands pass the same parameter to the reason function as to the
   predicate.
1. The text is application-supplied text or a key. Core never formats or localizes
   it (ADR-0019).

The idiomatic names follow ADR-0006: `BlockedReason` (C#), `blockedReason`
(TypeScript and Swift), and `blocked_reason` (Python and Rust). C#, Python and
Swift add a capability type that a command implements, `IReasonedCommand` in C#
and `ReasonedCommand` in Python and Swift, so existing conformers keep compiling.
TypeScript adds optional members to its interfaces, and Rust adds provided trait
methods.

This decision does not define how the wrappers of chapter 04 §8 and §9 forward the
reason. Sub-issue 1 of #616 does.

Decided in the readiness revision of 2026-12-03; the owner confirms or changes it
when reviewing the ADR in the pull request.

## 3. Consequences

- Additive. The relay and async builders gain one optional step, and their
  commands one query. `ICommandBuilder` and `ICommandBuilder<T>` in C# do not
  change.
- A command without a reason function behaves as before. The existing CMD IDs and
  the truth-table fixture keep their behavior.
- A consumer re-reads the reason on `CanExecuteChanged`. The application raises
  `RaiseCanExecuteChanged()`, or fires a trigger, when a reason input changes.

## 4. Rejected alternatives

- A separate reason provider beside the predicate: two sources that can disagree.
- A reason-returning predicate that replaces `Predicate`: breaks the shipped
  builder contract and the truth-table fixture.
- A `BlockedReasonChanged` stream: duplicates `CanExecuteChanged`.
- Core text for disposed or in-flight commands ("Running…"): core does not own
  display text.
- A hidden state (drop the row instead of disabling it): a view decision; the view
  reads `CanExecute` and the reason.
- A typed reason code (an enum or a key type): an application can return a key
  string and localize it with `ILocalizer`.
