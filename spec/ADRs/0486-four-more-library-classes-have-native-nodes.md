# ADR 0486 — The filtered view, tree selection, modal and notification classes have native nodes

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rows when the
  flavors land)
- **Clarifies:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md)
  §2.5 rule 4.
- **Amends:**
  [ADR-0411](0411-notifications-accepts-only-the-vmx-major-it-was-built-against.md) §2 rule 2.
  Related: #3105, #2168.

## 1. Context

A library property that announces its changes on a library channel is a native node: a computed
follows it like registered state
([proposal](../proposals/2026-11-15-registered-reactive-state.md) R15.1). The table of R15.1 did
not name four classes, and the flavors differed. Rust and Python tracked `FilteredCompositeVM` and
`TreeSelection`, and C#, TypeScript and Swift did not. No flavor tracked `ModalVM`. With native
tracking on, a computed over the number of visible items showed 1 while the view had 2.

## 2. Decision

1. All five flavors have the same native nodes for these classes, and the table of R15.1 names
   them:
   - `FilteredCompositeVM`: `visible`, which `visibleCount` and iteration also read, and
     `current`;
   - `TreeSelection`: `current`;
   - `ModalVM`: `isDismissed`, which `result` also reads;
   - `NotificationVM` and `ConfirmationVM`: `isResolved`, and the remaining time, which `opacity`
     also follows.
1. The Rust `ModalVm` has no `dismissed` stream. It commits the node before its completion
   resolves.
1. A disposal that changes a value commits its node before it drops the node.
1. In C#, `VMx.Notifications` reaches the reactive layer only through the internal class
   `NotificationNodes` and the internal interface `INativeNodeSource`. Both keep their members
   within a VMx major, as the four `WaitForGraph` members of ADR-0411 do.

## 3. Consequences

- Native tracking is an internal switch, off by default, so no released behavior changes. The
  public API does not change, and no conformance ID is added.
- With the switch on, more mutations are refused inside an evaluation frame, as R5.7 asks: those of
  `FilteredCompositeVM` in Swift, of `TreeSelection` in C#, TypeScript and Swift, of `ModalVM` in
  C#, Python and Swift, and of the notification classes in C# and Swift.
- `NotificationHub.pending` stays a node in Rust only: the other flavors publish the pending list
  as a stream and not as a property.

## 4. Rejected alternatives

- **Leave the nodes out and list the difference in ADR-0009.** A computed over a filtered list
  would be wrong without a message in three flavors.
- **Let `VMx.Notifications` call the reactive layer directly.** About seven internal members of a
  layer that still changes would then have to keep their signatures within the major.
