# ADR 0459 — No 3D scene package; scene hosts keep renderer state

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0013](0013-notification-service.md),
  [ADR-0036](0036-v2.4-platform-and-theming.md),
  [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md),
  [ADR-0100](0100-async-resource-vm.md),
  [ADR-0238](0238-owner-declared-keyed-resource-driver.md),
  [ADR-0423](0423-no-key-binding-table-package.md),
  [ADR-0426](0426-view-state-stays-an-application-concern.md), #1687, #1688, #1689, #1690,
  #1691, #1692, #1693, #1695, #1696, #1700, #1905, #2498.

## 1. Context

Eleven design gates of 2026-11-12 proposed a 3D scene family for VMx: an optional package with
`SceneNodeVM` and `SceneVM` (#1687), editor state (#1688), an asset library (#1689), the field
model of a property inspector (#1690), scene interchange records (#1691), a scene test kit
(#1692), camera and viewport view-models (#1693), a snapshot and patch document for other
processes (#1695), pick results (#1696), a demo with Blender and three.js (#1700) and device
input intents (#1905).

No known consumer needs them. No manifest in `examples/`, `starters/` or `packages/` names a 3D
library, and neither do the inspected consumers, aws-tui and a private TypeScript application.
No library source names a scene, a camera, a viewport or a pick.

The RTS-scale MVVM study (#2498) drove three renderers from one simulation with shipped VMx
primitives and a plain store. It needed no scene tree. Rules 2 to 4 below are its boundary
rules.

[Chapter 00 §2](../00-overview.md) leaves rendering, persistence and serialization to the host,
and [chapter 01 §6](../01-concepts.md) specifies no wire format for messages. ADR-0036 kept
`ThemeVM` out of the core library. ADR-0051 rejected a chapter for an example-app contract with
no new core types.

## 2. Decision

1. VMx ships no 3D scene package, spec chapter or scenario contract in any flavor. There is no
   `SceneNodeVM` and no `SceneVM`.
1. A scene view-model holds authored and chosen state: key, name, kind, parent and sibling
   order, local transform, the visible, locked and selectable flags, asset keys, the selection
   and the active tool. The renderer holds what it can compute again: world transforms, bounds,
   culling, evaluated geometry and loaded GPU resources.
1. Per-frame data stays in the host and never goes through the hub: pointer rays, hover
   candidates, interpolated transforms and camera motion. A renderer reads view-model state only
   after the update that changed it has returned.
1. Host answers (#1696) enter as plain data. A pick result is an entity key, or none, that the
   host passes to an ordinary command or model update. The view-model ignores a key that it no
   longer holds. Hover is a model value that the host writes only when it changes. A measured
   viewport size is a number in a model. A pick that a view-model
   starts and the host answers later is the loader of an `AsyncResourceVM`. Each pick calls
   `Refresh`, because `Load` starts only from `Idle`, and latest-start-wins
   ([chapter 23 §6](../23-async-resource-vm.md)) then drops a stale answer.
1. A scene tree that an application builds on `HierarchicalVM` keeps
   [chapter 18 §3](../18-hierarchical-vm.md): a node does not own its children. To remove a
   node, call `RemoveChild` on its parent, then dispose the subtree with the recipe of the
   hierarchical family page (§6.2.7.4). Several top-level nodes share a hidden root (ADR-0447).
1. Camera and viewport (#1693): no view-model family. Camera math and camera controllers stay in
   the host or its engine library. An application that saves views keeps a camera value as the
   model of a `ComponentVMOf` and bridges it to the engine as the imperative-bridge recipe shows
   (integration page §9.1.3).
1. Editor state (#1688): no tool-mode, operator or outliner types. The active tool is a
   `DiscriminatorVM` key. An operator is a modal frame on it, and the application keeps its
   restore data as ADR-0415 shows. A guard that refuses a tool change follows ADR-0386. It also
   refuses the change while an operator is open, because `SetActiveKey` releases every modal
   frame ([chapter 22 §3](../22-discriminator-vm.md)). A toolbar without operators can use a
   `ChoiceState` (ADR-0449). Outliner rows are the tree nodes of `walk_expanded`
   ([chapter 13 §5](../13-tree-utilities.md)), read again after a structure or expansion change.
1. Asset library (#1689): none. Keyed loading is the driver that ADR-0238 accepts (#366). Loads
   that share one request follow ADR-0371. Caching, leases and dependency readiness stay with
   the application (ADR-0100).
1. Property inspector (#1690): no field model. One target is a `FormVM`, and a new target is
   `Reset(initial)` (ADR-0332). Field state follows ADR-0364, and undo follows ADR-0368. Several
   targets and a mixed value stay application code.
1. Scene interchange (#1691): no snapshot record and no format mapper. An import attaches nodes
   with `AttachMany` and its key and parent-key selectors (hierarchical family page §6.2.7.5). A
   second import that must keep the existing nodes follows the reload recipe of ADR-0434.
1. Scene test kit and scene-sync fixture (#1692): none, because no scene package exists to test.
1. Mirroring across processes (#1695): no snapshot or patch document. A property message names
   the property and carries no value, and the hub keeps no replay buffer
   ([chapter 03 §2.1 and §3](../03-messages.md)). An application that mirrors state defines its
   own documents.
1. Reference demo (#1700): none. The Notes Workspace stays the only flagship scenario.
1. Input intents (#1905): none. Device input stays with the host, as key bindings do (ADR-0423).
   A host calls commands.
1. Reopen this decision when an issue names a consumer or an example application whose manifest
   declares a 3D library and that builds its scene on VMx view-models.

## 3. Consequences

- The integration page gains §9.1.3.1, which states rules 2 to 5 for users. The game view-layer
  page links to it.
- The rules also hold for a flat world of entities. The game view-layer page has checked recipes
  for that shape.
- This record settles the eleven gates. The playback clock (#1694) is a separate decision.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **An opt-in scene package in each flavor, as notifications have (ADR-0013).** It means five
  packages, API baselines and changelogs with no consumer.
- **A scenario contract under `spec/proposals/`.** No example application exists to implement
  it.
- **Keeping the gates open.** A 3D host needs the boundary rules now, and an open gate suggests
  that a package is coming.
