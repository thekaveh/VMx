# ADR 0267 — An externally cancelled async execution stays in flight until its body ends

- **Status:** Accepted
- **Date:** 2026-12-05
- **Spec version:** 3.30.0 (chapter 04 §10.2; `CMD-022`)
- **Extends:** [ADR-0056](0056-v3-async-command-cancellation.md) (async cancellation; the awaiter's cancellation after the body ends)
- **Related:** [ADR-0195](0195-command-task-faults-reach-the-completion-observer.md) (task faults, §10.4), #1618, #731.

## 1. Context

In Python, an externally cancelled run cleared its in-flight state while its body could still run.
`can_execute()` then returned `True`, and a second call started a second body against the same state.
C#, TypeScript and Swift already wait for the body before they clear the flag.

## 2. Decision

1. An execution stays in flight until its body has ended, for every cancellation origin.
1. On an external cancellation, the awaiter waits for the body to end, forwards any further cancellation
   request to it, and then re-raises the cancellation (§10.3).
1. Rust has no external cancellation. Its conformance test drops the `JoinHandle` and checks the same
   in-flight conditions.

The decision was recorded on #1618 in its readiness revision of 2026-12-03, under the owner's standing
instruction to proceed with the recommended options.

## 3. Consequences

- A body that ignores cancellation keeps the awaiter waiting until it ends. This matches C#, TypeScript
  and Swift.
- No public signature changes in any flavor.

## 4. Rejected alternatives

- **Release the awaiter at once, and finish the run from a done callback on the body task.** This adds a
  second path that clears the state, and a completion-notification failure would have no caller (§10.4).
- **Leave the order unspecified.** §10.2's no-double-run guarantee is the main promise of the command.
