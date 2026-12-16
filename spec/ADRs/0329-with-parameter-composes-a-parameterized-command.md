# ADR 0329 — `WithParameter` composes a parameterized command with the wrappers

- **Status:** Accepted
- **Date:** 2026-12-11
- **Spec version:** 3.30.0 (chapter 04 §8 and §9.5, `CMD-026`)
- **Extends:** [ADR-0027](0027-fluent-command-extensions.md). Related:
  [ADR-0084](0084-cross-cutting-disposal-invariant.md), #1842, #1604.

## 1. Context

The wrappers of `spec/04-commands.md` §8 take a parameterless command. A
**parameterized command** is the §1 `ICommand<T>` (`RelayCommand<T>` in C#,
`RelayCommandOf` elsewhere). C# and Python can wrap one through their base
contract. TypeScript, Swift and Rust cannot:

- At `38e86db7`, TypeScript `confirm(removeTag, …)` with a `RelayCommandOf<string>`
  fails with `TS2345`.
- Swift `RelayCommandOf<T>` has no protocol.
- Rust `CommandExt` requires `Command`.
- `mypy --strict` rejects a `RelayCommandOf[str]` inside a Python wrapper.

This ADR adds a fifth fluent helper, `WithParameter(source)`, to all five
flavors. It turns a parameterized command and a parameter source into a
parameterless relay command, which every wrapper accepts.

## 2. Decision

1. Each flavor ships `WithParameter`: from a parameterized command `cmd` and a
   source `() -> T`, it builds a relay command (§5) with predicate
   `cmd.CanExecute(source())`, task `cmd.Execute(source())` and
   `cmd.CanExecuteChanged` as trigger. The source is read at call time;
   disposing the result leaves `cmd`. The wrappers do not change.
1. Receivers: C# extension on `RelayCommand<T>`; Python
   `with_parameter` over `ParameterizedCommand[T]`; TypeScript `withParameter`
   over `ICommandOf<T>`; Swift `withParameter(_:_:)` over `RelayCommandOf<T>`;
   Rust inherent `RelayCommandOf::with_parameter`, because the `CommandOf<T>`
   trait has no change hub (#1604). Swift gets no parameterized command
   protocol.
1. The C# and Python wrappers keep passing their received parameter to each
   inner command; sub-issue 1 records it in ADR-0009.

The notes showcase's remove-tag command is an `ICommandOf<string>`
([`noteFormVM.ts` L159-L162](https://github.com/thekaveh/VMx/blob/38e86db7c74b279e1d9994919eeda72f2e0621c0/examples/typescript/react/notes-showcase/src/viewmodels/noteFormVM.ts#L159-L162)).
With the helper, each tag chip gets one confirmed command:

```ts
// example: one confirmed command per tag chip
const removeThisTag = confirm(
  withParameter(noteForm.removeTagCommand, () => tag),
  () => dialogs.confirm(`Remove tag "${tag}"?`),
);
```

**Why:**

- One concept in every flavor ([ADR-0006](0006-idiomatic-api-per-language.md)),
  all additive, and no change to the wrapper types or `CMDD-001`..`CMDD-019`.
- The result is a relay command from the existing builder, so chapter 04 §4,
  §5 and chapter 03 §3.6 apply unchanged.
- Reading the source at call time covers "confirm, then remove this item". The
  null rules of #1841 and #1594 stay the inner command's.

Decided in the readiness revision of 2026-12-03; the owner confirms or changes
it when reviewing the ADR in the pull request.

## 3. Consequences

- Additive: each flavor gains one helper. The wrapper types and
  `CMDD-001`..`CMDD-019` do not change.
- A Rust form over `CommandOf<T>` can follow #1604.

## 4. Rejected alternatives

- Forwarding in every flavor: needs parameterized forms of three wrappers and
  four helpers.
- Only record the gap: three flavors keep hand-written closures.
- A `BoundCommand` type: the builder's relay command already does this.
- The name `bind`: it means view binding (`bind_command` in the Python example
  adapters).
- A Swift protocol: no second conforming type exists; it can come later without
  a break.
