# ADR 0411 — VMx.Notifications accepts only the VMx major it was built against

- **Status:** Accepted (§2 rule 2 amended by ADR-0486)
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (no normative change)
- **Amends:** [ADR-0280](0280-notification-hub-delivery-wait-joins-the-wait-for-graph.md) §2 item 3.
- **Related:** [ADR-0013](0013-notification-service.md), #2779, #1877, #56.

## 1. Context

ADR-0280 §2 item 3 lets the C# `VMx.Notifications` assembly call four `internal` members of `VMx`
through `InternalsVisibleTo`: `WaitForGraph.Shared`, `TryBeginWait(object, int, int)`, `EndWait(int)`
and `ReleaseWaiters(object, int, int, IReadOnlyDictionary<int, int>?)`. Because the package packed with
`VMx >= 3.30.0`, the ADR kept their signatures until the next VMx major. Nothing enforced the end of
that rule. The dependency had no upper bound, so NuGet could pair `VMx.Notifications` with a later VMx
major. If that major changed a member, `Post`, `Resolve` and `Dispose` would fail at run time, for
example with `MissingMethodException`. The C# public API analyzers do not track internal members, so
no build warns. No `VMx.Notifications` version is on NuGet yet, and a published package keeps its
dependency range.

## 2. Decision

Owner decision, 2026-12-13: cap the dependency range.

ADR-0280 §2 item 3 is amended by two rules:

1. `VMx.Notifications` packs its `VMx` dependency as a range that ends before the next VMx major,
   `[<core version>, <core major + 1>.0.0)`, in every framework group. For core 3.30.0 the range is
   `[3.30.0, 4.0.0)`. The project file computes the bound from the `VMx` project version at pack
   time, and `tools/check-nuget-package.py` rejects any other `VMx` dependency for the package.
1. Each VMx major needs a `VMx.Notifications` release built against it. Within a major, the four
   members keep their signatures, because a `VMx.Notifications` release accepts every later minor
   and patch of its major.

`VMx.Extensions.DependencyInjection` calls no internals. It keeps the core version as a minimum.

Rejected:

- Freezing the four members in every major: the internal surface becomes a permanent contract that
  only a reflection test guards.
- Making the members hidden public API: it reverses ADR-0280 §4, which rejects a public
  `WaitForGraph`.

## 3. Consequences

- NuGet no longer resolves `VMx.Notifications` to a later VMx major on its own. A project that
  references a later major directly gets restore warning NU1608, not a run-time failure.
- A VMx major release also needs a `VMx.Notifications` release, even when the notification API does
  not change.
- The four `WaitForGraph` members may change in a VMx major. The comment on each names this ADR.
- The public API does not change.
