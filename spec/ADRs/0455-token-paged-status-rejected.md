# ADR 0455 — `TokenPagedComposition` gets no status and no error; derive both from its commands

- **Status:** Rejected
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no chapter change)
- **Related:** [ADR-0069](0069-token-paged-composition.md),
  [ADR-0049](0049-v3-command-semantics.md),
  [ADR-0056](0056-v3-async-command-cancellation.md),
  [ADR-0100](0100-async-resource-vm.md),
  [ADR-0321](0321-rust-token-pager-loaders-return-vmxresult.md), #1626, #1894.

## 1. Context

`TokenPagedComposition` (ADR-0069) has a load command and a refresh command. It shows no
single "loading" value and no last failure. #1626 asked for a read-only `Status` and `Error` on
it. aws-tui keeps a state field and an error text beside its pagers by hand, for example in
`crawlers_vm.py`.

Each `AsyncRelayCommand` already gives what such a value needs, in every flavor:

| Flavor     | In flight        | Change signal           | Failures         |
| ---------- | ---------------- | ----------------------- | ---------------- |
| C#         | `IsExecuting`    | `CanExecuteChanged`     | `Errors`         |
| Python     | `is_executing`   | `can_execute_changed`   | `errors`         |
| TypeScript | `isExecuting`    | `canExecuteChanged`     | `errors`         |
| Swift      | `isExecuting`    | `canExecuteChanged`     | `errors`         |
| Rust       | `is_executing()` | `can_execute_changed()` | `error_stream()` |

The error stream is a consumer channel (ADR-0049, ADR-0056 §2.4). A failed fetch reaches it in
Rust too, since ADR-0321. The upstream-candidates plan (§1.9, row 8) already chose "Docs" as
the action for these fetch failures.

## 2. Decision

1. `TokenPagedComposition` gets no `Status` and no `Error` member in any flavor.
1. A consumer derives a loading flag from the executing state of both commands, and the last
   failure from both error streams.
1. A start of either command clears the failure. The failure of a run that a later start
   superseded does not count.
1. `restore` and `reset` (ADR-0454) supersede a run too, but they are not commands. A consumer
   clears the failure before such a call.
1. The section "Token-Paged Fetch Failures" of the builders and collections page shows this
   rule in a checked recipe.

## 3. Consequences

- The notification order of `COL-065`, `COL-073` and `COL-075` does not change.
- The recipe keeps track of the command that started last. A superseded run changes nothing,
  but a failed fetch of such a run still reaches the error stream.
- An awaited execution reports its failure to its caller, and not to the stream. A consumer
  that awaits the commands, as aws-tui does, handles the failure there.
- A refresh that a load supersedes still ends without a change or an error. A consumer that
  must not lose a refresh blocks the load command while a refresh runs, as the flagship apps
  do.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A pager status that separates a refresh from a load, with an `Error`.** It adds
  notifications to every load and refresh in five flavors, and `COL-065`, `COL-073` and
  `COL-075` pin their order. It does not tell a consumer that its refresh was superseded.
- **`AsyncResourceStatus` on the pager** (ADR-0100). It has the same cost, and it cannot
  separate a refresh from a load.
