# ADR 0293 — A raising predicate makes CanExecute false, and the consumer chooses throwing cancellation

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 04 §2, §4.1, §9.1, §10.3; chapter 12 `CMD-024`)
- **Clarifies:** [ADR-0056](0056-v3-async-command-cancellation.md). Related: [ADR-0050](0050-v3-parent-member-messaging-and-selection-clarifications.md), [ADR-0029](0029-dialog-service-in-core.md), [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md), #1762.

## 1. Context

Chapter 04 §2 said a flavor "MAY treat the result as `false`" when a predicate raises. Every flavor already
returns `false` and propagates nothing, and no conformance ID tested it. Chapter 04 §10.3 and ADR-0056 §2.3
said a flavor MAY opt into a throwing cancellation mode, but all five builders ship the option, so the
consumer chooses it. Chapter 04 §9.1 named no dialog-service form, though four flavors ship one, and §4.1
taught a hand-written hub filter that chapter 03 §7.2 says `whenPropertyChanged` replaces.

## 2. Decision

- A predicate that raises MUST NOT propagate: `CanExecute` returns `false` and the caller receives no exception.
  A Swift predicate is `() -> Bool` and cannot throw. `CMD-024` tests the rule in each flavor.
- The throwing cancellation mode is the consumer's choice, through the builder's `ThrowOnCancel()`.
- Chapter 04 §9.1 names the dialog-service helpers of the four flavors that ship them; Rust has none.
- Chapter 04 §4.1 uses `whenPropertyChanged` as the trigger and gives a Rust hub form.

**Why:** a tested rule cannot be optional, and every flavor already ships the behaviour. Consumers choose
throwing cancellation because all five builders offer it. The helpers and the recipe name what ships.

## 3. Consequences

- No behaviour change; the spec now states what the code does, and `CMD-024` pins the predicate rule.
- ADR-0056 §2.3 is clarified: the throwing mode is a consumer's choice.

## 4. Rejected alternatives

- Keep "MAY" for the predicate rule. A rule that tests exactly one behaviour cannot be optional.
- Make the throwing mode a flavor's choice. All five builders already ship the option, so the consumer decides.
