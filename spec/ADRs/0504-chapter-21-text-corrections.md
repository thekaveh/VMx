# ADR 0504 — Chapter 21 and four catalog entries say what the collections do

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 21 §2.5, §3.3, §5.1 and §6.1; `COL-028`, `COL-071`,
  `COL-072` and `HUB-006`)
- **Related:** [ADR-0060](0060-swift-collections-divergences.md),
  [ADR-0220](0220-failing-subscriber-skips-no-later-collection-notification.md),
  [ADR-0304](0304-observable-list-collection-changed-stream.md), #1784.

## 1. Context

Seven statements contradicted other text or the code, or left out a rule:

- `COL-028` said that every refreshed page that matches the head leaves the accumulator as it is.
  A shorter page that is empty or terminal replaces it (`COL-065`).
- `COL-071` said that Rust has no local dictionary event. Rust has `collection_changed()`.
- §2.5 cited `COL-072` for a C# rule that the entry did not state.
- `HUB-006` spoke of a surviving subscription. The scenario has one subscriber.
- ADR-0060 relies on the literal name `"Count"` in every flavor. §3.3 did not say so.
- §2.5 listed the notification steps without an order, and the order differs per type.
- §5.1 and §6.1 left out the page size and the page-equality hook with its defaults.

## 2. Decision

1. The four catalog entries state the rule that their tests check.
1. §2.5 has a table with the order of the notification steps per collection type.
1. §3.3 says that `"Count"` is the one literal notification name of chapter 21.
1. §5.1 and §6.1 show the constructor options, and §6.1 lists the page-equality default of each
   flavor.

## 3. Consequences

- No behavior, public API or conformance ID changes.
- The Rust `COL-071` test also subscribes to both key views. The Python `HUB-006` test reads the
  `unsubscribe_after_first` field of the fixture.

## 4. Rejected alternatives

- **Rename `"Count"` to the flavor idiom.** That changes behavior in four flavors.
