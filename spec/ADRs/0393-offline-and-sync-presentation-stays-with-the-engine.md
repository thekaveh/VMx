# ADR 0393 — Offline and sync presentation stays with the storage engine and the application

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md), [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #412, #575, #383, #385, #386.

## 1. Context

The roadmap (#323, finding E48) asked for a prototype of an offline, pending-write or sync-conflict
presentation, or a rejection. The evidence on this date:

- Spec chapter 00 §2 lists persistence and serialization as application concerns. ADR-0051 §2.6 calls a
  flagship-owned repository port "by design" and defers a generic `IRepository<T>`.
- `examples/typescript/react/notes-showcase/src/models/noteRepository.ts`: `INoteRepository` has `loadAll`,
  `loadNotes`, `searchNotes`, `saveNote`, `deleteNote`, `addNotebook` and `export`. It has no sync or offline
  member. The flagship's only engine is `InMemoryNoteRepository` with simulated delays.
- `git grep -n -i -w -E "offline|crdt|savedLocally|synced" -- 'langs/*/src' langs/swift/Sources examples packages`
  prints only words that are not sync or offline code: comments about the list slice (`NotesViewVM.cs`), a
  Textual adapter variable named `synced` (`property.py`), and test strings such as "Edited offline"
  (`test_edge_cases.py`, `edgeCases.test.ts`). The TanStack recipe's test (#386) adds a rejection message
  "offline" in `tanstack-query.test.ts`. It is an error string and not sync code, so no decision changes.
- No consumer has shown offline or sync code that uses VMx. The connection-state recipe (§9.1.5) already
  shows how a view-model presents state that an external system pushes.

## 2. Decision

### 2.1 Decision

No VMx flavor or package owns offline state, a durable write queue, a sync protocol, a merge algorithm or a
conflict policy. No prototype is built.

### 2.2 App-owned presentation

The engine reports events: saved locally, uploading, synced with a revision, conflict, or failed. The app
reduces each report into one immutable status value held by a `ComponentVMOf`, as §9.1.5 does for a
connection. An equal report publishes nothing. A conflict is a value the view shows with app-defined commands
for the resolution. A remote change never overwrites an unsaved form draft without one. Disposing a
view-model never cancels a queued durable write.

### 2.3 Revisit gate

Reconsider only when all hold:

1. Two consumers, each with a pilot over a named engine, present sync state through VMx.
1. Both pilots need the same read-only projection and conflict callback.
1. A proposal names the package owner and the supported engine versions, and keeps persistence, retry and
   merging in the engine.

The result is a separately versioned package, never core.

## 3. Consequences

- No code, docs or conformance change.
- #412 closes. #383, #385 and #386 are independent.

## 4. Rejected alternatives

- **Build the prototype over a chosen engine now.** No consumer chose an engine, so the adapter's contract
  would be guessed, and every engine has its own retry and merge semantics.
- **A separately versioned adapter package.** The same missing evidence, plus package upkeep in every flavor
  that ships it.
- **A docs recipe for sync status.** The connection-state recipe covers the presentation shape; a second
  recipe adds nothing until a consumer shows a case it misses.
