# ADR 0493 — Every aggregate construct runs the population transaction

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 08 §2, §4 and §8; chapter 06 §2.1 and §5; chapter 07; `AGG-010`)
- **Extends:** [ADR-0125](0125-specify-aggregate-reconstruction-transactions.md). Related:
  [ADR-0224](0224-failed-population-disposes-unowned-candidates.md),
  [ADR-0226](0226-rust-refused-population-disposes-fresh-candidates.md),
  [ADR-0299](0299-containers-start-factory-children-during-population.md), #1766.

## 1. Context

Chapter 08 §2 described a population slot by slot, with a restore of the earlier slots when a
later one fails. §4 stated the transaction of ADR-0125 for `reconstruct()` only. The flavors run
that transaction in every `construct()`: they check all candidates first, dispose the previous
slots, and then commit the candidates. So a slot instance read before `destruct()` is `Disposed`
after the next `construct()`. No conformance ID covered that.

Three more sentences were wrong:

- Chapters 06 §5 and 08 §2 cited ADR-0008 for a synchronous child `construct()`. A child with
  `Background(true)` returns at once, and the container waits on its status.
- Chapters 06 §5 and 08 §2 said or implied that containers drive their children sequentially,
  against ADR-0299.
- The introduction of chapter 07 said that a group has no selection commands. It keeps the four
  commands of the `IComponentVM` baseline.

## 2. Decision

1. Chapter 08 §2 states the population transaction for every `construct()`. §4 refers to it, and
   its rules hold for every population that has previous slots. In Rust, the transaction covers
   the lazy slots only (ADR-0226).
1. `AGG-010` checks that a `construct()` after `destruct()` disposes the slot instances that it
   replaces.
1. Chapters 06 and 08 say how a container waits for a child with and without `Background(true)`,
   and that composites and groups start factory-populated children during population.
1. Chapter 06 §2.1 and the introduction of chapter 07 name the members that they mean.

## 3. Consequences

- No behavior or public API changes. Each flavor gets one conformance test.
- The text of ADR-0299 names chapter 08 §2, and its rejected alternative stands on its own.

## 4. Rejected alternatives

- **Keep the transaction in §4, for `reconstruct()` only.** The text would then hide that a plain
  `construct()` disposes the old slots.
