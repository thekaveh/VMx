# ADR 0457 — No dense numeric column or entity table; large entity sets use a store and a `ChangeSet`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0005](0005-drop-virtualization-from-core.md),
  [ADR-0093](0093-explicit-modeled-component-republish.md),
  [ADR-0309](0309-change-set-keyed-coalescing.md),
  [ADR-0440](0440-rust-streams-sample-with-delayed-task.md), #1608, #1658, #1660,
  #1687, #2498, #2509.

## 1. Context

A view-model holds one object. No flavor has a type that holds the numbers of many objects
in one block of memory. #1660 asked for one of two results: an optional table of dense
numeric columns, or a documented boundary. It waited for a real workload.

The study of real-time strategy games (#2498) supplied the workload:

- OpenD2K has 1,000 object slots per side, and up to 10,000 with its "unlimited" rule.
- OpenD2K runs 20 ticks per second and OpenRA 25. OpenD2K can run up to 10 ticks for one
  rendered frame.
- In the study's reference crate, about 20 % of the units move in each tick.

No game in the study keeps a dense column with a stable slot per object. The renderers walk
the visible entities. The ground clutter of OpenD2K packs its visible instances into a new
buffer for each frame. Units join and leave every few ticks, so a column with stable slots
would get holes.

The renderers do need the keys that changed since the last frame. `ChangeSet` (ADR-0309)
gives them. The game view layer page already recommends a plain store with one change set per
tick, and shows its cost beside one view-model per entity. It had no store or buffer code.

## 2. Decision

1. VMx ships no dense numeric column, no keyed entity table and no optional package for
   either one.
1. The keyed changes between two frames are a `ChangeSet`.
1. The boundary is the recipe "Large Entity Sets" on the integration page: a store in the
   application, a packed buffer in the renderer, and one take per rendered frame.
1. A slot belongs to the renderer. A removal moves the last entity into the freed slot, so
   no other code keeps a slot number.
1. The bulk view is the renderer's own typed array. The changed ranges are the slots that a
   diff touched. A write sends no hub message.
1. The store and the buffer belong to the simulation thread. In the flavors with threads,
   `ChangeSet` is safe from any thread (chapter 21 §10.4), but the rows of the application
   are not. For a renderer on another thread, the simulation thread takes the diff and copies
   the rows that it names. #2509 covers the handover.
1. Reopen this decision when a consumer shows code that keeps a dense numeric column with a
   stable slot per object.

## 3. Consequences

- The integration page gains a checked TypeScript recipe, and the game view layer page links
  it.
- The application writes the row type, its equality and the upload call.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A dense numeric column in chapter 21.** No known consumer keeps stable slots. Each
  flavor would need its own bulk view type, such as `Float32Array` or
  `ReadOnlySpan<float>`, and a rule for a view that is no longer valid.
- **A keyed entity table with rows, an equality check and a diff.** It is about 30 lines over
  a map and a `ChangeSet`. The row type and its equality belong to the application.
- **An optional package for either one.** It has no second consumer. #1687 also plans no
  scene package.
- **One view-model per entity.** In the study's reference crate, 2,000 units took 0.31 to
  0.50 ms per tick with one view-model and one hub each. The store with its presenter took
  0.10 to 0.12 ms. Both were measured before #1608 made each Rust view-model cheaper.
