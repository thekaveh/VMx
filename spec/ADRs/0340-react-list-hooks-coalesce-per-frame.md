# ADR 0340 — The React list hooks copy once per render and can render once per frame

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (no normative change; `@thekaveh/vmx-react` only)
- **Related:** [ADR-0026](0026-granular-observable-list.md),
  [ADR-0304](0304-observable-list-collection-changed-stream.md), #1662, #1658.

## 1. Context

`@thekaveh/vmx-react` (`packages/react/`, unreleased 0.1.3) is the React adapter
of the TypeScript flavor. `useObservableList` and `useVmCollection` subscribe to
one `collectionChanged` stream each (ADR-0304). Before this change each event
bumped a version, and the next read copied the whole collection. A burst of 1000
pushes therefore copied 500,500 elements, and a producer that appends one item
per socket message or timer tick rendered once per message.

## 2. Decision

1. Both hooks read their snapshot through one internal hook. It copies the
   collection once per version, so a burst of changes is copied once, in the
   next render.
1. Both hooks take `options?: UseCollectionOptions`, whose `schedule` is
   `"sync"` or `"frame"`. `"sync"` (the default) re-renders after each change, as
   before. `"frame"` re-renders at most once per `requestAnimationFrame`, and a
   render reads the current collection, so no item is lost. Without
   `requestAnimationFrame` the option acts as `"sync"`. A pending frame is
   cancelled on unmount and on a source change.
1. `createVmxStore`, `useVm` and the other hooks take no such option.

## 3. Consequences

- The change is additive. The API baseline gains the exported type
  `UseCollectionOptions` and the optional second parameter of both hooks. The
  default behavior, array identity and VM order do not change.
- A `"frame"` consumer sees the state at the next frame. Changes within one frame
  are not painted separately.
- A microtask schedule would add nothing after React's batching, because each
  task drains its own microtasks. A frame boundary coalesces across tasks.
- The option lives in one internal hook. The core needs no change, and #1658's
  rule that the host chooses the flush holds: the React adapter is that host.
  Adapters for other frameworks (#394 to #396) would copy the option if they need
  it.
- C#, Python, Swift and Rust ship no React adapter, so they are unaffected.

## 4. Rejected alternatives

- **A microtask schedule:** no gain over React's batching once the copy is
  fixed.
- **A millisecond interval:** a timer per hook and a number every caller must
  tune. A frame is the display's own rate.
- **An option on `createVmxStore` or `useVm`:** a hub store serves every selector
  of an app, and a per-store frame delay would slow form input and command state
  with it.
- **No option, recipe only:** each streaming application would rewrite the hook,
  as a private production client did for a live chart.
