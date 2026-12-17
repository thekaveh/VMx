# ADR 0386 — Navigation stays an application concern; routes and leave guards are documented over DiscriminatorVM

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md), [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), [ADR-0201](0201-notes-showcase-interaction-and-theme-policies.md), #403, #94, #143, #404.

## 1. Context

Spec chapter 00 §2 lists navigation routing as an application concern, and ADR-0051 §2.6 repeats it. Closed
#94 rejected router binding in core. `DiscriminatorVM` holds one active key and a modal stack, and it owns no
routes (spec chapter 22). No example in the repository depends on a router package or reads browser history.
The four flagship apps and the Rust TUI discard a draft on a note switch with no prompt, by decision (ADR-0201
§2.2). The private Vue consumer's navigation request messages stay application messages, and that recipe has
shipped (`services-messages-dispatching.md` §6.6.3.1). The issue asked for a navigation design or a recorded
rejection.

## 2. Decision

1. VMx ships no navigation type, router adapter or navigation package in any flavor.
1. An app composes navigation from three parts: its host router (history and URLs), a `DiscriminatorVM` that
   holds the active route key, and application request messages.
1. A leave guard asks the dialog service before `setActiveKey` when a form is dirty. A denial changes neither the
   key nor the router.
1. The app's route table owns the route view-models. The discriminator owns none.
1. The question reopens only when two consumers each show guarded-transition code that the recipe does not cover,
   with a code pointer per consumer. Then compare an adapter package, never core.

## 3. Consequences

- One docs section and one TypeScript test. No API, spec or conformance change.
- #403 closes. #143 and #404 are independent.

## 4. Rejected alternatives

- A VMx-owned navigation stack: duplicates host routers, whose history, back and deep-link semantics differ per platform, and reverses spec 00 §2.
- A router adapter package: no consumer in the repository uses a router with VMx, so a package would have no pilot.
- Transition commands with five states (requested, denied, cancelled, failed, committed): no consumer evidence; the recipe's boolean result covers the denied and committed cases.
