# ADR 0310 — A subscription made after disposal completes, for every VMx-owned stream

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 01 §4 and §5, chapter 12 `DISP-015`)
- **Extends:** [ADR-0197](0197-notification-state-stops-at-resolution-and-hub-dispose.md)
  (the §2.3 late-subscription rule, to every VMx-owned stream). Related:
  [ADR-0084](0084-cross-cutting-disposal-invariant.md), #1839, #1072.

## 1. Context

A subscription made after a VMx object is disposed had three outcomes. The C#
message hub sent `ObjectDisposedException` to `OnError`. Other C# streams and
every Python stream raised at the subscribe call, or sent `DisposedException`
to `on_error`. TypeScript, Swift and Rust completed the subscriber.
ADR-0197 §2.3 gave `NotificationHub.Pending` completion only, after the same
split between flavors.

C# and Python complete and then dispose their subjects at teardown, and a
disposed subject throws on subscribe. Several teardown tests used that throw as
the proof that a subject had been released. The release can be checked
directly, through `SubjectIsDisposed` in C# and `is_disposed` in Python, so the
raise is not needed as evidence (#1072).

## 2. Decision

1. A subscription made after its owner's `Dispose` has returned, to any stream
   the owner completes at disposal, receives completion only: no value, no
   error, and the subscribe call does not raise. A subscription that races a
   dispose on another thread MAY first receive a value, as ADR-0197 §2.3
   allows.
1. Disposal still disposes (releases) the C# and Python subjects. Only the
   subscribe path changes.
1. A failure raised by the subscriber itself on a live stream is not absorbed.
   The guard checks that the subject is disposed, so a live stream still
   delivers the subscriber's exception to the caller.
1. Scope: the VMx-owned streams that an owner completes at disposal. Not in
   scope: method calls after disposal (ADR-0084), and `Pending`, which already
   follows the rule.

## 3. Consequences

- Every VMx-owned stream gives a late subscriber completion only, in all five
  flavors. A view that binds during teardown no longer has to handle an error
  or a raise for a normal situation.
- C# and Python callers that caught the raise or the disposed-object error now
  see completion instead.
- C# and Python each add one internal guard helper: `LateSubscription` in C#
  and `completes_after_dispose` in Python. The C# message hub's late-subscribe
  path changes from `OnError` to `OnCompleted`.
- Chapter 01 §4 states the rule. The per-type results in the Disposal Contract
  keep their wording; the new paragraph there names this rule.

## 4. Rejected alternatives

- **An error to the error handler for every stream.** Three flavors would need
  a new error path, and a view that binds during teardown has to handle an error
  for a normal situation.
- **A documented result per type (the chapter 01 §4 wording before this ADR).**
  It keeps three outcomes and the C# and Python raise.
