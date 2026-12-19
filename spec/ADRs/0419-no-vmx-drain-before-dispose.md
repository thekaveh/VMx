# ADR 0419 — VMx adds no drain before dispose; owners drain their own work

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0008](0008-async-lifecycle-methods.md), [ADR-0109](0109-csharp-async-lifecycle-failure-propagation.md), #1614, #1616, #1617, #1618.

## 1. Context

- `dispose()` is synchronous in every flavor. It is terminal and idempotent, and it cascades depth-first (spec 02 §7). It requests cancellation of in-flight async work and returns; it does not wait for that work to end.
- A drain is an awaitable that completes when the async work an object owns has ended. The question was whether VMx should add one.
- The public consumer aws-tui wrote its own async `shutdown` protocol beside the lifecycle. At [`fed196ea`](https://github.com/thekaveh/aws-tui/tree/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa) it has 28 `async def shutdown` methods in 28 files under `src/aws_tui/vm`. Section 6 lists them.
- aws-tui's architecture notes call these hooks app-owned and "not a VMx lifecycle phase" (`docs/architecture.md` L249-L251).
- In Python, awaiting `execute_async()` after `AsyncRelayCommand.cancel()` returns only after the body's `finally` ran. Awaiting `AsyncResourceVM.load()` after `cancel()` returns at once; a loader's cleanup can still be running, and its late result is stale (spec 23 §6).

## 2. Decision

VMx adds no drain member or capability interface in any flavor. `dispose()` stays synchronous and idempotent. The cascade order of spec 02 §7 does not change.

An owner that must wait for work before `dispose()` keeps the awaitables that it starts. At shutdown it cancels them, awaits them, then disposes. An async method checks the status after each await (#1614). The disposal contract docs (§6.8.6.1) show the pattern as a checked Python snippet.

ADR-0008's C# async lifecycle methods (`ConstructAsync`, `DestructAsync`, `ReconstructAsync`) are unrelated. They complete after a lifecycle transition, and they do not wait for work that a view-model started. ADR-0109 keeps their failure propagation.

## 3. Why

- Every aws-tui `shutdown` drains application-owned work: `OperationOwner.cancel_and_drain()` (`src/aws_tui/vm/operation_owner.py` L77, called in 10 of the 28 methods), their own task sets, child `shutdown()` calls and draft saves (`src/aws_tui/app.py` L9819-L9834). A VMx drain replaces none of these steps.
- No file with a `shutdown` method uses `AsyncResourceVM`. The seven that use `TokenPagedComposition` or `AsyncRelayCommand` still drain through their own owners.
- VMx-owned work is already harmless after `dispose()`. A disposed `AsyncResourceVM` cannot publish or call a hook from a late completion (spec 23 §10, `ARES-011`). A disposed command is inert.
- The VMx-owned part that callers do need is waiting for a cancelled command run. #1617 adds a settlement awaitable for it. #1618 keeps an externally cancelled command in flight until its body ends. One aws-tui method (row 6) polls `is_executing` until its command clears; that is the #1617 case, not a drain.

## 4. Rejected alternatives

- A spec 14 capability (`Drainable`) on chosen types: five flavors of new surface that the evidence does not use.
- A `drain()` member on `AsyncResourceVM`, `TokenPagedComposition` and containers: the same cost, and late results are already inert.
- Keeping the issue deferred: the evidence is in, and the reopen condition is testable.

## 5. Reopen condition

Reopen this decision when, after #1617 lands, a public consumer shows a VMx-owned step that it cannot await.

## 6. The 28 aws-tui methods

The list comes from `grep -rn "async def shutdown" src/aws_tui/vm` in a clone of `https://github.com/thekaveh/aws-tui` at `fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa`. Paths are under `src/aws_tui/vm`. Every method drains application work. The last column names the VMx async type that the file uses, if any.

| #   | Method                                      | What it drains                                                                                                  | VMx async type          |
| --- | ------------------------------------------- | --------------------------------------------------------------------------------------------------------------- | ----------------------- |
| 1   | `athena/authoring_vm.py` L457               | Its own I/O and action task sets                                                                                | None                    |
| 2   | `athena/completion_vm.py` L422              | Its own computation, metadata and active tasks                                                                  | None                    |
| 3   | `athena/drafts_vm.py` L761                  | Draft saves, through its own flush coordinator with a deadline                                                  | None                    |
| 4   | `athena/history_vm.py` L376                 | The tasks of its retired pager workers                                                                          | `AsyncRelayCommand`     |
| 5   | `athena/page_vm.py` L2279                   | Six child `shutdown()` calls, its export jobs and its page tasks                                                | None                    |
| 6   | `athena/query_vm.py` L818                   | Its execution task, submission finalizers, pending cleanup, results child and draft flush; polls `is_executing` | `AsyncRelayCommand`     |
| 7   | `athena/results_vm.py` L561                 | The tasks of its retired pager workers                                                                          | `AsyncRelayCommand`     |
| 8   | `athena/saved_vm.py` L637                   | Its detail tasks and the tasks of its retired pager workers                                                     | `AsyncRelayCommand`     |
| 9   | `athena/tables_vm.py` L128                  | Its own task set                                                                                                | None                    |
| 10  | `chrome/command_palette_vm.py` L283         | Its pending palette action tasks                                                                                | None                    |
| 11  | `content_host_vm.py` L272                   | Its setup task, then the hosted VM's `shutdown()`                                                               | None                    |
| 12  | `emr_serverless/job_run_logs_vm.py` L1041   | `OperationOwner.cancel_and_drain()`                                                                             | None                    |
| 13  | `emr_serverless/page_vm.py` L450            | Its dashboards, `OperationOwner.cancel_and_drain()` and one child `shutdown()`                                  | None                    |
| 14  | `file_manager/dual_pane_vm.py` L279         | The transfer runtime's `shutdown()`, then its refresh tasks                                                     | None                    |
| 15  | `file_manager/recursive_upload_vm.py` L379  | `OperationOwner.cancel_and_drain()`                                                                             | None                    |
| 16  | `file_manager/s3_object_details_vm.py` L309 | `OperationOwner.cancel_and_drain()`                                                                             | None                    |
| 17  | `file_manager/s3_versions_vm.py` L361       | `OperationOwner.cancel_and_drain()`                                                                             | None                    |
| 18  | `file_manager/transfer_history_vm.py` L410  | Its operations and the transfer runtime's `shutdown()`                                                          | None                    |
| 19  | `file_manager/transfer_runtime.py` L454     | Its transfer tasks, queued cleanup tasks and disk writes                                                        | None                    |
| 20  | `glue/catalog_vm.py` L271                   | One child `shutdown()` and `OperationOwner.cancel_and_drain()`                                                  | `TokenPagedComposition` |
| 21  | `glue/comparison_vm.py` L609                | `OperationOwner.cancel_and_drain()` for each side                                                               | None                    |
| 22  | `glue/crawlers_vm.py` L126                  | `OperationOwner.cancel_and_drain()`                                                                             | `TokenPagedComposition` |
| 23  | `glue/iceberg_vm.py` L557                   | Its metadata tasks and its preview VM                                                                           | None                    |
| 24  | `glue/jobs_vm.py` L157                      | `OperationOwner.cancel_and_drain()`                                                                             | `TokenPagedComposition` |
| 25  | `glue/page_vm.py` L147                      | Three child `shutdown()` calls and `OperationOwner.cancel_and_drain()`                                          | None                    |
| 26  | `scoped_overview_vm.py` L305                | Its owner tasks                                                                                                 | None                    |
| 27  | `workspace_library_vm.py` L207              | Its owner tasks                                                                                                 | None                    |
| 28  | `workspace_panes.py` L127                   | The parent `shutdown()` or its own refresh tasks                                                                | None                    |

## 7. Consequences

- One ADR, one Python recipe test and one docs subsection. No spec chapter, API, conformance ID or CHANGELOG change.
- #1616 closes. #1617 and #1618 own command settlement.
