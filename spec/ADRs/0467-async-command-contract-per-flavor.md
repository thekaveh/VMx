# ADR 0467 — Async-command contract form per flavor

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 04 §10.5; no normative change)
- **Clarifies:** [ADR-0056](0056-v3-async-command-cancellation.md) §2. Related:
  [ADR-0145](0145-confirmation-awaits-async-inner.md), #1844.

## 1. Context

[Chapter 04 §10.1](../04-commands.md) defines the async-command contract: `IsExecuting`,
`ExecuteAsync` and `Cancel` on top of `ICommand`. §10.5 called "`AsyncRelayCommand` /
`IAsyncCommand`" normative in all five flavors, and the commands page of the documentation
said the same. Only three flavors have a public contract type:

| Flavor     | Public async-command contract                                              |
| ---------- | -------------------------------------------------------------------------- |
| C#         | `interface IAsyncCommand : ICommand`                                       |
| TypeScript | `interface IAsyncCommand extends ICommand`                                 |
| Swift      | `protocol AsyncCommand: Command`                                           |
| Python     | none; a private one-member protocol checks for `execute_async`             |
| Rust       | none; `Command::as_async` returns the awaitable entry point of the command |

In Python and Rust, `AsyncRelayCommand` itself has the three members. ADR-0056 disagrees with
itself: its §2 adds `IAsyncCommand` to C#, Python and TypeScript, but its §3 lists the type for
C# and TypeScript only. The shipped code follows §3. A reader of §10.5 looked for a type that
does not exist in Python or Rust.

## 2. Decision

1. Chapter 04 §10.5 names the form of the contract in each flavor, as §8.3.2 already does for
   the async capability.
1. Python and Rust keep no public contract type. The concrete `AsyncRelayCommand` is their
   public form.
1. Reopen this decision when a Python or Rust consumer shows code that must accept an async
   command that is not an `AsyncRelayCommand`, and that needs `is_executing` or `cancel`.

## 3. Consequences

- The commands page and one Swift documentation comment name the same forms.
- No code, public API, conformance ID or package version changes.

## 4. Rejected alternatives

- **Add a public protocol in Python and a trait in Rust.** No consumer needs one, and a public
  contract limits later changes to the class. Python already accepts any object that has the
  members, and Rust code reaches the awaitable entry point through `Command::as_async`.
- **Keep §10.5 and correct only the documentation page.** The spec would stay wrong.
