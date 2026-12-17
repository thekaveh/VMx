# ADR 0354 — DecoratorCommand keeps the inner failure; no async finalization wrapper

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (chapter 04 §8.2 and §8.4; chapter 12 `CMDD-023`)
- **Extends:** [ADR-0134](0134-disposed-command-wrappers-are-inert.md). Related:
  [ADR-0062](0062-swift-forms-commands-hub-divergences.md),
  [ADR-0145](0145-confirmation-awaits-async-inner.md),
  [ADR-0184](0184-disposing-hub-batch-and-swift-non-throwing-inner-command.md), #370, #323.

## 1. Context

When a `DecoratorCommand`'s inner command throws and its post-action then also throws,
C#, Python and TypeScript report the post-action's error and lose the inner one. Rust
loses the inner panic. The error a caller sees should name the cause, and a cleanup bug
in a post-action should not hide the real failure. Chapter 02 §7 already preserves the
first failure in disposal ("Later failures do not replace it"). Chapter 04 §8.4 said only
that exceptions from an admitted pair propagate unchanged, so the four flavors disagreed
with chapter 02 when both steps failed. The roadmap also asked for a `usingAsync` /
`ensureAsync` wrapper (E05).

## 2. Decision

1. **Error precedence.** When the inner command fails and the post-action then fails,
   the inner failure propagates and the post-action's failure is discarded. The
   post-action still runs exactly once. When only the post-action fails, its failure
   propagates.
1. **Synchronous decorator.** `DecoratorCommand` stays synchronous. For an asynchronous
   inner command, `inner.Execute()` returns when the work has started, so the
   post-action runs before the work completes (§8.2).
1. **No acquire-use-release wrapper.** Async busy state uses the async command's
   `IsExecuting` (§10.2). Async cleanup uses `try`/`finally` (C#, Python, TypeScript),
   `defer` (Swift) or a drop guard (Rust) inside the async task.

**Why:**

- Chapter 02 §7 sets the first-failure rule for disposal. Chapter 04 §8.4 now states the
  same rule for admitted pairs.
- Async busy state already exists, and `try`/`finally` inside the task is await-aware in
  every flavor. It needs no new type. A `usingAsync(acquire, use, release)` wrapper saves
  about two lines against `const lease = await acquire(); try { await save(lease); } finally { await release(lease); }`, and it would need five-flavor rules for partial
  acquisition, nesting order, cancellation and a secondary error route.
- No consumer case was cited, and no flavor has an async finalization helper.

**Rejected:**

- **`usingAsync` / `ensureAsync` (roadmap E05).** Native `try`/`finally` covers it; the
  contract surface is large.
- **An awaiting `DecoratorCommand.ExecuteAsync`**, as in ADR-0145's confirmation path.
  It changes the wrapper's contract in five flavors for no evidenced need.
- **Post-action error wins** (the C#, Python and TypeScript behavior before this ADR).
  It contradicts the chapter 02 first-failure rule and hides the cause.
- **A secondary error route** (an `errors` stream or an aggregate exception) for the
  discarded post-action failure. No consumer needs it, and chapter 02 discards later
  failures too.

## 3. Consequences

- C#, Python, TypeScript and Rust change one error path: when both the inner command and
  the post-action fail, the caller receives the inner failure. The CHANGELOGs record it.
- Swift is unchanged: neither the inner command nor the post-action can throw (ADR-0184).
- A caller that relied on seeing the post-action's error when both fail now sees the
  inner error.
- The behavior of `CMDD-004`..`CMDD-006`, `CMDD-013`, `CMDD-020`..`CMDD-022` and
  `CMD-011` is unchanged.

## 4. Rejected alternatives

The alternatives are listed under Decision. The two-line `try`/`finally` comparison
above is the reason for rejecting `usingAsync`.
