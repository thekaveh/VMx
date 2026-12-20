# ADR 0426 — View state stays an application concern

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 00 §2)
- **Clarifies:** [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md) §2.6.
  Related: #143, #383, #404, #1704.

## 1. Context

Spec chapter 00 §2 lists navigation routing, persistence and serialization as application concerns.
It does not say what "persistence" covers. ADR-0051 §2.6 repeats the exclusion and defers a general
`IRepository<T>` port. The `FormVM` persister (spec 20 §1.1) is the only persistence seam.

View state is state a user expects back after a restart: a navigation target, a pane path, a
selection. It is not domain data. No flagship restores view state. Two consumers restore it with
hand-written capture and restore code:

- aws-tui captures only allowlisted current intent and resolves saved navigation off-screen
  ([`workspace_restore.py` L241-L248](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/workspace_restore.py#L241-L248)).
  A pane captures from its public state
  ([`workspace_panes.py` L19-L33](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/workspace_panes.py#L19-L33)).
- A private TypeScript consumer captures two view-models. It restores before it subscribes, writes
  on each change and ignores storage errors.

The theme proposal (`spec/proposals/2026-06-02-theme-vm-scenario.md` §7) named a separate
`IPreferencesService` port for theme persistence. No issue, flavor or consumer uses it.

#1704 plans a capture and restore of a graph viewport state, with storage left to the application.
Its owner comment asks this decision to cover that case. The neighboring topics are decided: draft
autosave is a recipe (#383, ADR-0367), URL state stays outside VMx packages (#404, ADR-0387), and
modal frames carry no payloads (#143).

## 2. Decision

1. "Persistence" in spec 00 §2 means storage, wire formats and a general capture and restore
   contract on view-models. VMx ships none of them in any flavor.
1. A primitive may expose its own state as ordinary readable and settable members that a host
   reads, stores and sets, such as a current key or the graph viewport value of #1704. That is
   state, not persistence.
1. The preferences port of the theme proposal is withdrawn. The theme host stores its theme values
   itself.
1. The patterns page states the host's rules as a recipe, "View State Across Sessions": capture
   plain data, version the stored value, restore before the writer subscribes, resolve saved ids
   against current data, restore through public members, catch and log storage failures, and
   throttle writes.

**Why:**

- What a user expects back is application-specific. aws-tui captures allowlisted intent, and the
  private consumer captures two view-models. A base-class contract would have to define which
  state, which types and which version rules for every view-model.
- The hard parts are ordering and error rules. A recipe states them without new API.
- This matches the decisions on draft autosave (#383), URL state (#404) and modal payloads (#143).

## 3. Consequences

- Spec 00 §2 states the reading. The theme proposal names no port. The patterns page gains the
  recipe.
- #1704 may give its viewport a value type and setters, and cites this ADR.
- VMx ships no store, serializer or base-class capture method. No library code, public API,
  conformance ID, version or CHANGELOG changes in any flavor.

## 4. Rejected alternatives

- **An opt-in capture and restore contract with host-owned storage.** It needs surface in five
  flavors and new conformance IDs for state whose shape each application chooses.
- **A preferences port.** No consumer uses it. The theme host can store its three values itself.
- **Leaving §2 as is.** "Persistence" stays ambiguous for #1704 and the next proposal.
