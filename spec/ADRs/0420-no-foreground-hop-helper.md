# ADR 0420 — No foreground-hop helper; the docs show the disposal-aware hop per flavor

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0195](0195-command-continuation-timing-order-and-thread.md), #1614, #1621, #1729, #1765.

## 1. Context

- VMx does not move a continuation back to the foreground after awaited work (spec 11 §3.1, ADR-0195). The
  consumer does it.
- The dispatcher schedules fire-and-forget work only. C#, Python and TypeScript expose Rx schedulers
  (`Foreground` and `foreground`). Swift has `scheduleForeground(_:)`. Rust has `Dispatcher::dispatch`, which
  takes a boxed closure.
- A view-model can be disposed before a scheduled hop runs. After `dispose()` its status is `Disposed`
  (spec 02). #1614 documents this status check.
- The immediate and null dispatchers run scheduled work inline (spec 11 §2, §5).
- The flagships write their own hops. At `4bacb6f8`, the C# Avalonia showcase has 12 `Foreground.Schedule(`
  sites. Some return early on a private flag (`NoteFormVM`) or on the protected `IsDisposed()` check
  (`WorkspaceVM`). Outside `ForegroundExecution.swift`, the Swift showcase has 21 calls to
  `performOnForeground`, `performThrowingOnForeground` and `runOnForeground`, and 10 direct
  `scheduleForeground` calls.
- No external consumer asks for a helper. The host-adapter issues #398, #401 and #402 do not ask for one.

## 2. Decision

1. VMx adds no foreground-hop helper, on the dispatcher or on the view-model, in any flavor.
1. The services page (`docs/content/primitives/services-messages-dispatching.md` §6.6.3.3) shows the hop
   per flavor. The view-model schedules its post-await state change on the foreground target. The work
   returns early when the view-model's status is `Disposed`.
1. Swift's awaitable bridge, `performOnForeground`, is a recipe. The page shows it as a checked snippet of
   the Swift flagship's `ForegroundExecution.swift`.
1. Spec chapter 11 and ADR-0195 do not change. So this decision does not conflict with #1729 and #1765,
   which rewrite chapter 11.
1. The question reopens when an external consumer in a second flavor shows the Swift-style bridge.

Reasons:

- The pattern is two lines in four flavors: schedule on the foreground target, then check the public
  status. C# subclasses reach `Dispatcher`. Python and TypeScript subclasses have `_dispatcher`. Rust code
  holds the dispatcher it built the view-model with.
- No single shape fits five flavors. C#, Python and TypeScript dispatchers are Rx schedulers. Swift and Rust
  take closures. Only Swift needs an awaitable bridge, because its view-models use `async` methods with an
  injected dispatcher. The Swift flagship avoids `MainActor` on VMx protocols on purpose.
- The only evidence is VMx's own flagships.

## 3. Consequences

- One docs section and snippet markers in one Swift example file. The markers are comments, so the code
  does not change.
- No API, spec chapter, conformance ID or CHANGELOG change. The C# showcase sites stay as they are.

## 4. Rejected alternatives

- **A dispatcher member (`runOnForeground`) in five flavors.** It adds public surface and `THR` IDs for a
  two-line pattern. It also needs an error route and rules for the null and immediate dispatchers.
- **A view-model member that skips disposed view-models.** The same cost, and it hides the status check
  that #1614 documents.
- **Promote C#'s private `ForegroundResumption`.** It serves the library's child walks, not consumers.
