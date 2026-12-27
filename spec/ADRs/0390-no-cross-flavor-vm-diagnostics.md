# ADR 0390 — No cross-flavor view-model diagnostics; tests compare live view-models with owned ones

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** #407, #323, #96.

## 1. Context

- The one consumer workflow on record (comment of 2026-11-12) is a test that every live view-model is owned. The recipe does it without patching: its 2 tests pass at `38e86db7` (scratch worktree), finding exactly the stray view-model and forgetting a disposed one.
- Lifecycle is already on the hub (`componentVMBase.ts:1286`), and ownership is already walkable (`langs/typescript/src/tree/walk.ts:10`). Both meet the issue's rule "Never infer ownership from arbitrary message history".
- Subscription counts are unavailable by design: the reactive libraries own the subscriptions in every flavor.
- A diagnostic contract would cost every view-model in five flavors, while the need appears in tests.

## 2. Decision

1. VMx adds no diagnostic API, instrumentation hook or cross-flavor diagnostic contract for ownership, lifecycle, subscriptions or pending work. The TypeScript DevTools bridge stays as shipped.
1. Each datum has one source class, recorded in a table in this ADR: lifecycle state is directly observed (the `ConstructionStatusChangedMessage` that each status change sends on the hub, `langs/typescript/src/components/componentVMBase.ts:1286`); ownership is owner-supplied (`walk` from the application's roots); pending work is owner-supplied (`AsyncResourceVM.state`, `AsyncRelayCommand.isExecuting` at `langs/typescript/src/commands/asyncRelayCommand.ts:68`); active subscriptions are unavailable (no flavor counts them).
1. Ownership is never inferred from message history; the application names its roots.
1. An application that must prove every live view-model is owned compares the hub's live set with a walk from its roots, as the checked TypeScript recipe in `typescript.md` §7.4.7.1 shows. Other flavors apply the same rule with their hub and `walk`.
1. A consumer that wants a diagnostic view in DevTools supplies it through `SnapshotSource` (`langs/typescript/src/devtools/types.ts:31`).

Data sources, rule 2:

| Datum                | Source class      | How                                                                                                         |
| -------------------- | ----------------- | ----------------------------------------------------------------------------------------------------------- |
| Lifecycle state      | Directly observed | The `ConstructionStatusChangedMessage` that each status change sends on the hub (`componentVMBase.ts:1286`) |
| Ownership            | Owner-supplied    | `walk` from the application's roots (`tree/walk.ts:10`)                                                     |
| Pending work         | Owner-supplied    | `AsyncResourceVM.state` and `AsyncRelayCommand.isExecuting` (`asyncRelayCommand.ts:68`)                     |
| Active subscriptions | Unavailable       | No flavor counts them: the reactive library owns each subscription                                          |

> **Note (corrections since this ADR).** `componentVMBase.ts:1286` was the line of the status
> message when this ADR merged. The message is sent in `_setStatus` of
> `langs/typescript/src/components/componentVMBase.ts`.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- The TypeScript guide gains §7.4.7.1.

## 4. Rejected alternatives

- A cross-flavor diagnostics contract (ownership graph, subscription registry, pending-work view): every view-model would pay for registry entries or counters on every path in five flavors, for a need that a test meets.
- Counting subscriptions: subscriptions belong to rxjs, reactivex, Combine, System.Reactive and the Rust streams; VMx does not see them.
- Ownership snapshots built into the DevTools bridge: `SnapshotSource` already lets the consumer send any snapshot.
- Patching `ComponentVMBase.prototype` in tests (the consumer workflow in the comment of 2026-11-12): the hub already carries the lifecycle, so no patch is needed.
