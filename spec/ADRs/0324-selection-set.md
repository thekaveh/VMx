# ADR 0324 — `SelectionSet<TKey>` holds a keyed multi-selection beside `Current`

- **Status:** Accepted
- **Date:** 2026-12-10
- **Spec version:** 3.30.0 (chapter 21 §8 and §11; chapter 12 `COL-095`..`COL-097`)
- **Related:** [ADR-0085](0085-shared-vm-collection-move.md),
  [ADR-0164](0164-tree-selection-helper.md), #1643, #593, #616, #2498.

## 1. Context

VMx has no state for a set of chosen items that a batch command acts on.
`CompositeVM` has one `Current` child, and `TreeSelection` (ADR-0164) holds one
current node. aws-tui keeps its marks by hand, in about 110 lines, and three RTS
games keep a selection set. No spec record describes a multi-selection: ADR-0259
uses "selection set" only as a verb phrase.

The filing condition of #593 is a second consumer and a stated relation to
`IsCurrent`. Both consumers have code: aws-tui (section 3) and the RTS study's
three games (the 2026-12-03 comment on #1643).

## 2. Decision

Decided in the readiness revision of 2026-12-03; the owner confirms or changes
it when reviewing the ADR in the pull request. Chapter 21 §11 adds
`SelectionSet<TKey>`, a standalone helper in all five flavors. It holds selected
keys in selection order, with `Items`, `Count`, `Contains`, `Add`, `Remove`,
`Toggle`, `AddRange` (union), `Replace`, `Retain(keep)`, `Clear`, a hot `Changed`
stream that emits the new `Items` once per effective operation, and `Dispose`.

The rules, one for each gate item:

1. **Relation to `Current`.** The set has no source and never changes `Current`
   or `IsCurrent`. It leaves `ICompositeVM` and `Current` unchanged, because
   ADR-0085 §4.1 keeps `Current` off the shared collection contract. `TreeSelection`
   is the precedent for composing a helper.
1. **Identity.** The set holds keys, not view-models. OpenD2K keys groups by slot
   and birth tick, so a recycled slot does not inherit a selection, and RTS views
   recycle view-model facades (the 2026-12-03 comment on #1643). A key also
   survives view-model disposal.
1. **Leaving and hidden members.** There is no fixed leave rule. OpenRA's
   selection drops actors that leave the world while its control groups keep
   them (the 2026-12-03 comment), and aws-tui once deleted hidden marked rows (the
   earlier body of #1643). `Retain(keep)` lets each host apply its own rule.
1. **Anchor and range.** There are none. A range is keys the host computes and
   passes to `AddRange` or `Replace`.
1. **Capacity.** There is none in the set. A capacity is a `Count` check in the
   command gate, with the blocked reason of #616.
1. **Trees.** Trees stay with `TreeSelection` (ADR-0164).
1. **One change per operation.** A box can select hundreds of units (OpenD2K:
   1,000 objects per side), and a command gate re-reads once per change, so each
   operation emits one change.
1. **Control groups.** A control group is a dictionary of sets, kept by the host.

## 3. Pilot

Each row names a consumer member and what the set provides in its place. The
members are those of aws-tui at `fed196ea` and of the RTS games.

| Consumer member (aws-tui `fed196ea`, RTS games)                                                                  | With `SelectionSet`                                   |
| ---------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------- |
| `EntryState.is_marked`, `EntryVM.is_marked`, `mark_glyph`                                                        | `marks.contains(entry_key)`; the glyph reads it       |
| `EntryVM.set_marked`, `toggle_mark`, `toggle_mark_command`; `toggle_mark_at`, `mark_at`, `_toggle_select_cursor` | `add`, `remove`, `toggle` on the row's key            |
| `set_marked_entries`; `_select_all`; `_clear_marks`                                                              | `replace(keys)`; `add_range(visible_keys)`; `clear()` |
| `marked_entries`                                                                                                 | `marks.items` intersected with the visible rows       |
| copy, move, delete commands; `delete_marked`                                                                     | gate `marks.count > 0`; trigger `changed`             |
| `_extend_selection` range handler                                                                                | the app computes the keys and calls `add_range`       |
| `is_multiselect_mode`, `_set_multiselect`                                                                        | gap: app state; leaving the mode calls `clear()`      |
| RTS box select, shift-box, shift-click                                                                           | `replace(ids)`, `add_range(ids)`, `toggle(id)`        |
| RTS per-tick pruning; control groups                                                                             | `retain(alive)`; a map from group number to a set     |

## 4. Consequences

- The change is additive in every flavor. `CompositeVM`, `ICompositeVM`,
  `Current`, `IsCurrent` and `TreeSelection` are unchanged, and no hub message
  changes.

- The rules are normative. Chapter 21 §11 states them, and `COL-095`..`COL-097`
  test them in every catalog-complete flavor.

- The set does not know what left the host's source. Until the host calls
  `Retain` or `Remove`, a key stays selected after its item has gone.

- A key outlives its view-model. A host that wants a selection to end with its
  view-model removes the key itself.

- Only the Rust helper is `Send + Sync` (chapter 21 §11.4). The other flavors use
  the helper from one thread.

- A `Dispose()` during a delivery is not pinned by a conformance ID. The delivery
  follows each flavor's delivery, as `TreeSelection` does (chapter 18 §10.3): a
  subscriber that has not yet received the value in progress may miss it.

## 5. Rejected alternatives

- **New members on `CompositeVM` (option C in #1643).** This is a source break
  for implementers, and it has no tree or key support.
- **A helper bound to a composite or filtered view as its source (option B in
  #1643).** It needs a leave rule per source, and the RTS and aws-tui rules
  differ.
- **An anchor and range operation.** aws-tui's comment and handler already
  disagree on the range rule, and RTS needs none.
- **A capacity with a refusal.** There is one consumer. A `Count` check and the
  blocked reason of #616 cover it.
- **A recipe only.** aws-tui's two rule defects show the cost of hand-written
  sets.
