# ADR 0383 — No Swift macros for now; registered-state property wrappers come first

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), [ADR-0326](0326-consumer-view-models-use-their-constructors.md), #400, #399, #2125, #2175, #323.

## 1. Context

Swift view-models are declared by hand. A consumer view-model has its own initializer (ADR-0326), and the
library types keep their builders. ADR-0234 adopted registered reactive state, whose Swift property
wrappers `@Observed` and `@Computed` (#2125) have not shipped and need no macro. Its rule 4 leaves code
generation as optional sugar behind this issue and the C# counterpart (#399). The only measured client is
a TypeScript (Vue) client, and no Swift consumer has measured the declaration lines that would remain. The
package declares no package-level dependency, and a macro would need a compiler-plugin target that depends
on the third-party `swift-syntax` package. The issue asked whether an optional Swift macro could remove
that boilerplate.

> **Note (corrections since this ADR).** "This issue" is #400.

## 2. Decision

1. VMx ships no Swift macro, compiler-plugin target, macro product or `swift-syntax` dependency now.
1. Swift consumer view-models keep their own initializers (ADR-0326), library builders stay, and the
   ADR-0234 wrappers are the Swift way to declare registered state once #2125 ships.
1. The question reopens, in a new issue that cites this ADR, only when all of these hold: (a) #2125 has
   shipped; (b) a Swift consumer outside the library, for example the #2175 pilot if it uses Swift,
   reports the per-view-model declaration lines that remain with the wrappers; and (c) the gate of
   `docs/content/specification-conformance.md` §10.5.3 is met: a separate ADR and two independent
   consumers.

## 3. Consequences

- No manifest, code, API baseline or CI change.
- ADR-0234 §2.2 rule 4 keeps naming #400, and this ADR is that gate's record.
- A later proposal opens a new issue that cites this ADR.

## 4. Rejected alternatives

- **Build a narrow `@ViewModel` macro now.** It would target wrappers (#2125) that have not shipped, and
  it would add a third-party build dependency with no consumer.
- **A macro over today's builders.** The command and member helpers of ADR-0235 and ADR-0236 plan to
  remove those chains by hand-written API, and the builders' `ModelBox` needs no generated code.
- **Keep this issue open as the gate.** An open gate blocks no work and suggests a macro is coming; the
  ADR records the reopen evidence instead.
