# ADR 0377 — No Swift Observation bridge product; Observation apps use the ObservableObject adapter

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0067](0067-swift-notes-showcase-flagship.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md), #393, #323.

## 1. Context

The Swift flavor binds view-models to SwiftUI through a checked `ObservableObject` adapter recipe.
Apple's Observation framework (`@Observable`) starts at iOS 17, macOS 14, tvOS 17 and watchOS 10.
Both package manifests declare iOS 16, macOS 13, tvOS 16 and watchOS 9, and the Swift package has one
product, `VMx`. The SwiftUI recipe runs in the test target, and the showcase's view-model adapters are
`ObservableObject` classes in the app target. No Swift source, example or document uses Observation.
The issue asked whether VMx should ship an optional, availability-gated Observation bridge.

## 2. Decision

1. VMx adds no Swift package product for Observation, no `@available`-gated Observation API, and no
   dependency on the Perception backport.
1. The SwiftUI recipe's `ObservableObject` adapter (`ViewModelAdapter`) stays the supported binding. It
   stays a checked recipe in the test target, not a library type (ADR-0067 §4).
1. An app whose own models use `@Observable` binds a VMx view-model with that adapter, held in
   `@StateObject` when the view creates the adapter, or in `@ObservedObject` when a parent creates it
   and passes it in. SwiftUI accepts both kinds of model in one view tree.
1. The question reopens when either (a) VMx raises its Swift floors to iOS 17, macOS 14, tvOS 17 and
   watchOS 10, so that Observation needs no availability gate, or (b) a consumer reports measured extra
   redraws or code from the `ObservableObject` adapter in an Observation app.

**Why:**

- Observation starts above both floors, so every bridge API would need an availability gate, and the
  floors would not move.
- SwiftUI supports `ObservableObject` and `@Observable` in one app, and the migration moves one type at
  a time. Observation apps therefore have a supported path today.
- The planned Swift registered reactive state (ADR-0234) also avoids Observation: its proposal states
  that the Observation framework needs macOS 14 and iOS 17, above the package floor.
- A second product costs more than its code. Both manifests must change together, and the API break
  check covers only the `VMx` product.

## 3. Consequences

- No manifest, API baseline or CI change.
- The SwiftUI page gains §9.12.7.

## 4. Rejected alternatives

- **An optional `VMxObservation` product with gated APIs.** It has no consumer, and it is a second
  product to keep in two manifests and outside the API check.
- **A bridge on Perception (the Observation backport that The Composable Architecture uses).** It is a
  third-party dependency with a swift-syntax macro target, and its current release needs Swift tools
  6.0, above the tools 5.9 of both manifests.
- **Moving `ViewModelAdapter` into a SwiftUI product.** ADR-0067 §4 keeps the SwiftUI bridge out of the
  library, and nothing new outweighs that.
- **An availability-gated Observation recipe class in the test target now.** There is no consumer to
  shape it; reason (a) or (b) above reopens it.

## 5. Amendments

- **Correction (2026-12):** §2 rule 3 originally read "held in
  `@StateObject` (owned) or `@ObservedObject` (borrowed)". The property wrapper depends on who
  creates the adapter, not on who owns the view-model: the recipe's `NoteView` creates its adapter
  and holds it in `@StateObject` in both ownership modes.
