# ADR 0416 — AsyncRelayCommand ignores a passed parameter; per-item view-models own their async commands

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 04 §10.1; no conformance ID or library behavior change)
- **Clarifies:** [ADR-0056](0056-v3-async-command-cancellation.md). Related: #376, #1594, #1841, #1595.

## 1. Context

- No flavor has a typed-parameter `AsyncRelayCommand`. Spec 04 §10.1 lists
  `ExecuteAsync(parameter?, cancellation?)`, but the task receives only the cancellation channel.
- C# and Python accept a parameter on `Execute`, `ExecuteAsync` and `BlockedReason`, and drop
  it. TypeScript, Swift and Rust take no parameter. No spec or doc sentence said so.
- In Python, a task built with `.task(save)` runs once for `await cmd.execute_async("note-42")`,
  and `"note-42"` does not reach it.
- A reader of §10.1 expects `parameter?` to reach the task.
- One private TypeScript consumer wrote its own parameterized async command, used by three
  view-models (supplied observation). No public consumer or roadmap entry asks for the type.

## 2. Decision

### 2.1 Rules

1. VMx adds no `AsyncRelayCommandOf` in any flavor.
1. `AsyncRelayCommand` ignores a parameter passed to `Execute`, `ExecuteAsync` or
   `BlockedReason`, as `RelayCommand` does. Spec 04 §10.1 states the rule.
1. C# and Python keep the parameter in these signatures, for the host command interface and for
   wrappers that forward it. TypeScript, Swift and Rust keep omitting it.
1. An async action that needs an argument reads it from view-model state, or each item
   view-model owns its own `AsyncRelayCommand`. The docs show the per-item pattern.

The API does not change:

```text
// C#         Task ExecuteAsync(object? parameter = null, CancellationToken ct = default)  // parameter ignored
// Python     async def execute_async(self, parameter: object = None) -> None          # parameter ignored
// TypeScript executeAsync(externalSignal?: AbortSignal): Promise<void>
// Swift      func executeAsync() async throws
// Rust       fn execute_async(&self) -> JoinHandle<VmxResult<()>>
```

### 2.2 Why

- The per-item pattern exists and gives a better gate. Each `NoteVM` in the TypeScript notes
  showcase builds its own save and delete `AsyncRelayCommand`
  ([`noteVM.ts` L85-L100](https://github.com/thekaveh/VMx/blob/4bacb6f89d98bfb93cb86812279a73d7f2a2560b/examples/typescript/react/notes-showcase/src/viewmodels/noteVM.ts#L85-L100)).
  Each row has its own in-flight gate (§10.2). One shared parameterized command would block
  every row while one row saves, unless VMx adds per-key admission, which #376 has not decided.
- Removing the C# or Python parameter breaks source. `ICommand.Execute(object?)` requires it in
  C#, and `ConfirmationDecoratorCommand` forwards it to an inner command in both flavors.
- `RelayCommand` already ignores its parameter in C# and Python. "Ignore" is the existing rule,
  not a new one.
- The only evidence for the type is one private consumer.

### 2.3 Reopen condition

Reconsider a typed async command when #376 adds per-key admission, or when a second public
consumer needs one.

## 3. Consequences

- Spec 04 §10.1 gains one paragraph. No conformance ID is added: the rule is about ignored
  input, and the flavors without a parameter cannot test it.
- The C# and Python doc comments say the parameter is ignored. One unit test in each flavor pins
  the rule.
- Docs §6.3.6.4 shows the per-item pattern, and a pitfall names the mistake.
- No public API, behavior or version changes. §10.2 to §10.4, `CMD-012` and `CMD-018` to
  `CMD-020` are unchanged. `ConfirmationDecoratorCommand` keeps forwarding its parameter.

## 4. Rejected alternatives

- Add `AsyncRelayCommandOf<T>` in five flavors: a large new surface with a whole-command gate,
  which fits row actions worse than per-item commands. Reopen with #376.
- Deliver the parameter to the existing task: the task type has no parameter in any flavor, so
  the builder would change in five flavors.
- Reject a non-null parameter at run time: a C# button binding passes `CommandParameter` by
  default, and a throw would break bound views.
