# ADR 0394 — Focus requests are an app-owned recipe, not a VMx intent type

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #413, #593, #1958, #2508.

## 1. Context

- Focus requests have two hosts, both TypeScript: nnx-studio (React and Electron; `FocusRequest` with `request`, `requested` and `consume`, #593 item 7) and a private Vue consumer (17 focus-request calls in 11 files and a fallback hook; supplied observation in the 2026-11-12 comment). No C#, Python, Swift or Rust host needs one: the Swift showcase uses only accessibility labels and traits.
- A portable protocol would need a spec chapter, conformance IDs and five implementations for a need seen in one language. The upstream-candidates plan already routes request-style needs to recipes (dispositions D1 and D11).
- Announcements have no production caller in the Vue consumer (same comment), so no evidence supports an announcer.
- A file picker opens only while the window has transient user activation (HTML Standard), so a deferred intent can arrive too late; the view must call the picker in its event handler. [#1958](https://github.com/thekaveh/VMx/issues/1958) owns the picker result.
- `ModalShell` already serves all three showcase modals (`ConfirmModal`, `NotifyModal`, `SaveFileModal`); extracting it removes no duplicate code, which the issue set as the condition for a helper.

## 2. Decision

### 2.1 No intent type

VMx ships no focus, announcement, file-pick or download intent type in any flavor or package. `ModalShell`
stays in the React showcase.

### 2.2 Focus-request rules

1. At most one pending request per owner, and a newer one replaces it.
1. A request names a semantic key, never a view element.
1. The matching mounted target takes it once.
1. A fallback owner takes a request that no target took, after the targets.
1. A detaching view clears it, and owner disposal drops it and completes the stream.
1. Persistent state such as validation errors stays queryable state and is never replayed as a request.

### 2.3 Announcements

No announcer. A live region binds persistent state.

### 2.4 File pick and download are not requests

The view calls them inside the user's event handler, because the browser requires transient activation.
#1958 owns the picker result.

### 2.5 Revisit gate

Reconsider a portable protocol only when a non-TypeScript host needs focus requests, shown with code, or when
one VMx adapter package would ship the same helper for two hosts. The protocol then defines ownership,
ordering, acknowledgment and disposal, and adds conformance IDs in all five flavors.

## 3. Consequences

- One docs section and one test file. No API change.
- The integration index gains §9.1.12.
- #413 closes. #2508 (typed one-shot event channel) is independent.

## 4. Rejected alternatives

- A portable intent protocol in all five flavors: one language of evidence; high upkeep.
- A TypeScript-only export in `@thekaveh/vmx` or a hook in `@thekaveh/vmx-react`: a flavor-only concept needs its own ADR support, and a React hook would not serve the Vue host.
- Extracting `ModalShell` into a package: one copy exists; nothing to deduplicate.
- An announcer: no caller.
