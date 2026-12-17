# ADR 0376 — No activation lease API; host adapters count the views of a view-model

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0067](0067-swift-notes-showcase-flagship.md), #392, #323, #340, #391, #618.

## 1. Context

The SwiftUI recipe constructs an owned view-model once and disposes it when SwiftUI releases the
adapter, never on disappearance (#340). No flavor has a lease API, and no view-model runs only while
a view shows it. Two views of one view-model have no rule for which view destructs it. The issue
asked for a lease design with pilots or a recorded rejection.

## 2. Decision

1. VMx ships no activation lease type in any flavor. Construct and destruct stay reversible; dispose
   stays terminal and belongs to the owner.
1. A host adapter that runs a view-model only while a view shows it counts the views: the first
   appearance constructs, the last disappearance destructs.
1. The counter destructs only a view-model that it constructed. A view-model that its owner or parent
   constructed stays constructed.
1. A construct failure, or a disposed view-model, throws to the host from the acquire call and takes
   no lease. A release is idempotent.
1. The checked TypeScript recipe in `docs/content/integration/index.md` §9.1.11 shows rules 2 to 4.
   The SwiftUI adapter keeps its owned and borrowed modes. A SwiftUI app pairs `.onAppear` and
   `.onDisappear` with the same counter.

**Why:**

- Ownership is already explicit in the SwiftUI recipe. The missing piece is a counter, not a type.
- The recipe test covers the first and last view, overlapping leases with one construct and one
  destruct publication, no destruct of a parent-constructed child, a construct failure that takes no
  lease, a disposed view-model that throws, and command eligibility across leases.
- Each host places acquire and release differently (SwiftUI modifiers, Vue `onMounted`, React
  effects). One cross-flavor API would fit none of them better than the counter.

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- The integration overview gains §9.1.11, and the SwiftUI page links it.

## 4. Rejected alternatives

- **A lease API in five flavors.** It adds new API and conformance IDs for about thirty lines that each
  host adapter places differently.
- **Pilots in the Swift NotesShowcase and the Textual `notes_showcase`.** Neither app needs activation
  scoped to appearance; their view-models live for the window. A pilot without a need measures nothing.
- **Destruct on every `.onDisappear` in the SwiftUI recipe.** Two views of one view-model would destruct
  it while the other still shows it.
