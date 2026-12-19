# ADR 0367 — VMx ships no draft persistence adapter; draft autosave is a recipe

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0030](0030-form-vm.md), [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md), #383, #94, #323.

## 1. Context

`FormVM` persists only through a consumer-supplied persister, and the spec keeps persistence and
serialization out of framework scope. Both consumers in the issue's comment autosave hand-written
documents, not a `FormVM`. They keep their own timer bookkeeping.

`DelayedTask` runs one action after a delay on an injected scheduler. It has no maximum wait and no
run-now step, but two tasks give a maximum wait, and cancel plus write gives a flush.

## 2. Decision

1. VMx ships no draft adapter, draft store type or codec in any flavor. `FormVM` construction
   performs no storage write.
1. Draft autosave belongs to the editor view-model over an application store: revision-checked
   writes, a quiet time and a maximum wait from two `DelayedTask`s, `flush()`, `restore()`, and
   removal when the form is clean.
1. The FormVM docs page shows this as a checked recipe ("Draft Autosave And Restore").
1. The question reopens when two consumers autosave a `FormVM` and show, with their code, a need
   this recipe cannot meet.

**Why:**

- The recipe test passes eight cases: quiet time, the maximum wait, flush, a deny that removes the
  draft, an approve with an edit during the save, restore, disposal dropping a pending write, and a
  store that refuses an older revision.
- Spec chapter 00 puts persistence and serialization out of scope. #94's closing comment asks for
  consumer evidence before an integration adapter, and the consumers here autosave without `FormVM`.
- A store, codec and conflict policy are application choices, so an adapter would fix them for
  every consumer.

## 3. Consequences

- No library code, public API, spec chapter, conformance ID, version or CHANGELOG changes in any
  flavor.
- The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **`attachDraftStore(form, { key, store, codec, debounce, resolveConflict })`.** No consumer
  autosaves a `FormVM`, and the store, codec and conflict policy are application choices.
- **A `DelayedTask` maximum-wait or run-now option.** Two tasks and cancel-plus-write meet the need.
  A separate proposal is the route if a consumer shows otherwise.
