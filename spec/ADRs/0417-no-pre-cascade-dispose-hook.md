# ADR 0417 — No hook before the dispose cascade; members and construct-scoped reaction teardowns cover the need

- **Status:** Rejected
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (no chapter change)
- **Related:** [ADR-0237](0237-construct-scoped-reactions.md),
  [ADR-0084](0084-cross-cutting-disposal-invariant.md),
  [ADR-0108](0108-best-effort-terminal-disposal.md),
  [ADR-0179](0179-foreign-dispose-publishes-disposed-first.md), #1613, #668.

## 1. Context

- A view-model has three subclass hooks: construct, destruct and dispose
  (spec 02 §2.2).
- A dispose that is not foreign runs in this order: the children, the members,
  the `Disposed` publication, the dispose hook, the owned resources in LIFO
  order, then stream completion (spec 02 §7, §7.1). A foreign dispose publishes
  `Disposed` first (ADR-0179). No subclass hook runs before the children and
  the members dispose.
- A parent that reacts to its children therefore has no hook that stops that
  work before the cascade. Consumers override the public `dispose()` instead.
- Six C# flagship view-models override the public `Dispose()` and tear down
  before `base.Dispose()`: `NoteFormVM`, `StatusBarVM`, `NotificationsVM`,
  `CapabilityActionsVM`, `NotesViewVM` and `GlobalSearchVM`, all under
  `examples/csharp/avalonia/NotesShowcase/ViewModels/`. #1610 kept them on
  purpose. Each starts with the repeat-dispose guard
  `if (_ownDisposed) { base.Dispose(); return; }`. Five carry a
  `kept in the hook:` comment that gives the order the teardown needs, for
  example before the members it feeds are disposed.
- A private TypeScript consumer overrides `dispose()` on its root group. This
  is a supplied observation, recorded in #1613.
- TypeScript `GroupVM.dispose()` returns early and defers during a membership
  transaction (`langs/typescript/src/groups/groupVM.ts`).
- ADR-0237 adds construct-scoped reactions: `effect`, `reaction` and
  `whileConstructed`. Dispose, from any status, tears down the started
  reactions first, in reverse order. The children and the members are still
  alive at that point (ADR-0237 §2.3 rule 3; proposal R13.3 step 2).
- For these teardowns, ADR-0237 answers each question that a new hook would
  raise: the position, the foreign dispose, repeated calls, failure isolation
  and the Rust form. The comment of 2026-11-21 on #1613 lists the answers. The
  proposal of ADR-0237 already declined a hook before the members destruct
  (`spec/proposals/2026-11-15-registered-reactive-state.md` §6 row 8).
- ADR-0237 is Accepted but not yet in the spec chapters or the flavors. #668
  integrates it.

## 2. Decision

VMx adds no hook that runs before the dispose cascade. No flavor gains
`OnDisposing`, `_on_disposing`, `_onDisposing` or `on_disposing`. The
supported routes are:

1. **A view-model that must dispose before the parent's `Disposed`.**
   Register it as a member with the member-disposal helper: `OwnMember` in C#,
   `_own_member` in Python, `ownMember` in TypeScript and Swift, and
   `own_member` in Rust (spec 02 §7.1). For a dispose that is not foreign, the
   members dispose before the parent publishes `Disposed`.
1. **A subscription or cancellation that must end before the children and the
   members dispose.** Declare it as a `whileConstructed` registration
   (ADR-0237). Its teardown runs at the `dispose()` call, before the children,
   the members and `Disposed`. It runs once, and a failing teardown is
   isolated. This route is available once #668 and the phase-6 flavor tickets
   ship it.
1. **Do not override the public `dispose()`, except with the interim guard of
   §2.1.** Code placed before the base call runs outside the base guards. A
   repeated `dispose()` runs that code again, because only the base call is a
   no-op (ADR-0084). TypeScript `GroupVM.dispose()` returns early and defers
   during a membership transaction. The teardown of an override then runs
   while the tree is still alive.

### 2.1 Interim pattern until #668 ships

1. Guard the override as the six C# flagship view-models do:
   `if (_ownDisposed) { base.Dispose(); return; }`. Then set the flag, tear
   down, and call the base.
1. The guard stops the repeated run. It does not help a TypeScript `GroupVM`
   that defers its dispose. Do not override `GroupVM.dispose()`.
1. After #668 ships, move such teardown to `whileConstructed`.

### 2.2 Reason

ADR-0237 already fixes a teardown point at the start of disposal. A second hook
at the same point would give two orders to specify and test in five flavors.

## 3. Consequences

- No spec chapter, flavor, API baseline, example or CHANGELOG changes. No
  `LIFE` ID is added.
- Every dispose order of spec 02 §7 holds. Every `LIFE` test keeps its meaning.
- `docs/content/primitives/disposal-contract.md` §6.8.3 gains one bullet that
  names the routes.
- The six guarded C# overrides stay until #668 ships `whileConstructed`.
  Moving them is later work.
- #2174 documents the reactions. Its dispose-order text should link this ADR.

## 4. Rejected alternatives

- A new pre-cascade hook (`OnDisposing`) in five flavors. It duplicates the
  `whileConstructed` teardown point. It adds surface in five flavors and new
  `LIFE` IDs.
- The same hook with a deferred-dispose rule, so that it runs when a deferred
  container dispose runs, such as a TypeScript `GroupVM.dispose()` during a
  membership transaction. It removes the `GroupVM` hazard of route 3, but it
  is still a second teardown point. It also needs a deferred-dispose order in
  five flavors, and no rule names that order yet.
- Keeping #1613 open until #668 ships. The decision does not depend on the
  ship date. Routes 1 and 3, with the interim guard, hold today.
