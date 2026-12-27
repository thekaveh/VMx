# ADR 0382 — No C# source generator for now; registered-state helpers come first

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), [ADR-0326](0326-consumer-view-models-use-their-constructors.md), #399, #400, #2123, #2175, #323.

## 1. Context

C# view-models are declared by hand. A consumer view-model has its own constructor (ADR-0326), and the
library types keep their immutable builders. ADR-0234 adopted registered reactive state, whose C#
helpers (#2123, #2138 and #2143) have not shipped. Its rule 4 leaves code generation as optional sugar
behind this issue and the Swift counterpart (#400). The only measured client is a TypeScript (Vue)
client, and no C# consumer has measured the declaration cost that would remain after the helpers. The C#
projects are `VMx`, `VMx.Extensions.DependencyInjection` and `VMx.Notifications`. Their only analyzer is
the build-time `Microsoft.CodeAnalysis.PublicApiAnalyzers`. The issue asked whether a narrow Roslyn source
generator could remove that boilerplate.

> **Note (corrections since this ADR).** "This issue" is #399. The three projects also run
> the SDK trim and AOT analyzers, which `IsAotCompatible` turns on for `net8.0`, so
> `Microsoft.CodeAnalysis.PublicApiAnalyzers` is not their only analyzer.

## 2. Decision

1. VMx ships no C# source generator, analyzer project or generator NuGet package now.
1. C# consumer view-models keep their own constructors (ADR-0326), library types keep their builders, and
   the ADR-0234 helpers are the C# way to declare registered state once #2123, #2138 and #2143 ship.
1. The question reopens, in a new issue that cites this ADR, only when all of these hold: (a) #2123 has
   shipped; (b) a C# consumer outside the library, for example the #2175 pilot if it uses C#, reports the
   per-view-model declaration lines that remain with the helpers; and (c) the gate of
   `docs/content/specification-conformance.md` §10.5.3 is met: a separate ADR and two independent
   consumers.

## 3. Consequences

- No code, API baseline or CI change.
- ADR-0234 §2.2 rule 4 keeps naming #399, and this ADR is that gate's record.
- A later proposal opens a new issue that cites this ADR.

## 4. Rejected alternatives

- **Build an `[Observable]` generator now.** It would target helpers (#2123) that have not shipped.
- **Generate today's builder chains.** The command and member helpers of ADR-0235 and ADR-0236 already
  plan to remove those chains by hand-written API.
- **Keep this issue open as the gate.** An open gate blocks no work and suggests a generator is coming;
  the ADR records the reopen evidence instead.
