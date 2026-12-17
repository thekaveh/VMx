# ADR 0380 — No Angular adapter package or recipe until an Angular consumer exists

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #397, #394, #323.

## 1. Context

VMx has no Angular recipe and no Angular package. The integration index lists React, Vue, Svelte and
SolidJS for TypeScript, and says Rust has no recipe page. Angular is built on RxJS, and the TypeScript
core already exposes RxJS observables: the hub's `messages`, a view-model's `propertyChanged` stream,
`whenPropertyChanged` and `subscribeValue`. ADR-0101 §2.2 names these as the interop surface. No Angular
consumer is known: the repository mentions Angular only in two proposals, and an issue search finds only
roadmap and gate tickets. A checked Angular recipe would add a framework dependency tree and CI work for
no known user. A package has a fixed cost: release jobs, an npm environment and an API baseline. The
issue asked for a pilot, consumer evidence and a gate decision before committing either.

## 2. Decision

1. VMx publishes no Angular package.
1. VMx ships no Angular recipe and no Angular dependency in the repository. The integration index says
   that Angular has no recipe page and that Angular code subscribes to the existing RxJS seams.
1. Angular code uses the RxJS seams of ADR-0101 §2.2 and releases each subscription when its component
   is destroyed.
1. The question reopens when a named Angular consumer outside this repository shows its binding code.
   A package also needs the evidence bar that the Vue package (#394) meets.

## 3. Consequences

- The integration index gains the Angular note.
- No CI, release or API baseline change.

## 4. Rejected alternatives

- **An Angular package now.** There is no consumer to pilot it.
- **A checked Angular recipe now.** It adds a framework dependency tree and CI work without a user, and
  the index note covers the guidance gap.
- **A signal-first helper (Angular `signal` and `toSignal` wrappers) in VMx.** ADR-0101 keeps RxJS as the
  TypeScript primitive and keeps adapters at the host edge, and no consumer asked for it.
