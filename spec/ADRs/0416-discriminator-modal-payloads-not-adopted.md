# ADR 0416 — DiscriminatorVM modal payloads not adopted

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (teaching ADR; no code change)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0386](0386-navigation-stays-an-application-concern.md), #143, #131,
  #403.

## 1. Context

#143 asked for data per modal frame on the `DiscriminatorVM` modal stack (spec
chapter 22). It proposed a payload type parameter, `modalOpen(key, payload)`, a
`modalClose()` that returns the frame, and `peekModal(depth)`.

#131 shipped `modalDepth`, `clearModals()` and a draining `setActiveKey` in all
five flavors (`DISC-007`..`DISC-009`). That fixed the leaking stack without
payloads.

The maintainer comment of 2026-07-26 on #143 asked for "a concrete consumer
migration proving that one atomic key+payload stack is preferable to a
consumer-owned navigation state object". None arrived. Two consumers are on
record:

- Tableau keeps a payload array beside the stack. It is external, and the
  report is unverified.
- aws-tui (comment of 2026-11-12 on #143) opens one modal level. It keeps a
  shadow restore key beside the stack, because the key to restore can change
  while the modal is open. `setActiveKey(target)` already restores a different
  key in one emission.

## 2. Decision

### 2.1 Rules

1. The modal stack stays key-only in all five flavors. VMx adds no payload type
   parameter, no `modalOpen(key, payload)`, no frame-returning `modalClose()`
   and no `peekModal`.
1. A consumer that needs data per modal keeps its own frame array beside the
   discriminator. The array follows `modalDepth`: the consumer opens every modal
   through its wrapper and trims the array to `modalDepth` before each use.
1. To restore a different key when the only open modal closes, the consumer
   calls `setActiveKey(target)` instead of `modalClose()`.
1. Navigation history richer than this is navigation state above
   `DiscriminatorVM`. It belongs to the application (#403, ADR-0386).

### 2.2 Reasons

- No consumer migration shows that one key-and-payload stack beats a consumer
  frame array.
- A frame array that trims itself to `modalDepth` cannot outlive the frames of
  the stack. `setActiveKey`, `clearModals()` and `dispose()` empty the stack,
  and the next trim drops the frames. So the defect class of #131 needs no new
  API.
- A payload type parameter breaks C# and Swift sources. Neither language has
  default generic arguments: C# declares `DiscriminatorVM<TKey>` and Swift
  declares `DiscriminatorVM<Key: Equatable>`. The alternative is a second type
  in five flavors, plus new conformance IDs for frames, peek bounds, clear and
  disposal.
- Chapter 22 §3 already says that the primitive owns no child VMs or routes,
  and that consumers store route tables externally.

## 3. Consequences

- Chapter 22, every `DiscriminatorVM` member and every `DISC-*` test stay as
  they are. No conformance ID is added.
- The recipe in the DiscriminatorVM docs page (§6.2.9.3.7) is the supported
  pattern. `langs/typescript/tests/unit/discriminatorFramesRecipe.test.ts` runs
  it, and `make docs-check` keeps the page equal to the test.
- The recipe pushes a frame before `modalOpen` and pops it before
  `modalClose`. Every flavor changes its stack before it emits, so a handler of
  the change stream sees one frame per open modal.
- #403 owns richer navigation history. #143 closes as not planned.

## 4. Rejected alternatives

- A `TPayload` type parameter with `modalOpen(key, payload?)`: it breaks C# and
  Swift sources, or it needs a duplicate type in five flavors. No consumer
  migration was supplied.
- A `modalClose()` that returns the frame: it changes a `void` member in five
  flavors for the payload case only.
- `peekModal(depth)`: it exposes the stack layout. The consumer frame array
  gives the same read.
- Replacing a saved key in place (aws-tui input): `setActiveKey(target)` covers
  the one-level case. Nested retargeting is navigation state (#403).
