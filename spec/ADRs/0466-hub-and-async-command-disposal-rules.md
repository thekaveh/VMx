# ADR 0466 — Hub disposal and the disposal of an in-flight `AsyncRelayCommand`

- **Status:** Accepted (Decision rule 4 amended by ADR-0473)
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 03 §3.8, chapter 04 §10.6; no normative change)
- **Clarifies:** [ADR-0084](0084-cross-cutting-disposal-invariant.md). Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0184](0184-disposing-hub-batch-and-swift-non-throwing-inner-command.md),
  [ADR-0310](0310-late-subscription-after-dispose-completes.md),
  [ADR-0311](0311-every-concrete-command-notifies-once-at-disposal.md), #1756.

## 1. Context

`DISP-002` and `DISP-003` are cross-cutting disposal IDs
([chapter 12 §30](../12-conformance.md)). Two chapters did not state the rule that such an ID
tests:

- [Chapter 04](../04-commands.md) did not say what disposal does to an execution in flight.
  Its conformance table sent `DISP-002` to the whole of §10.
- [Chapter 03](../03-messages.md) stated hub disposal only inside a transaction and a
  borrowed scope. Its conformance table had no row for `DISP-003`.

An implementer of a new flavor or a custom hub had to read flavor code to learn both rules.

A probe in each flavor checked every clause of the new text. The flavors agree, except in one
case. When a subscriber disposes the hub during a delivery, C#, Python, Swift and Rust first
deliver the current message to the remaining subscribers. TypeScript completes the stream at
once, so those subscribers miss the message.

## 2. Decision

1. Chapter 04 §10.6 states the disposal of an execution in flight: one cancellation request
   through the command's own channel, how the awaited call settles, and the inert command
   that remains.
1. Chapter 03 §3.8 states hub disposal: one completion, a dropped queue, inert sends,
   completion only for a late subscription, and a `Batch` that still runs its body.
1. The two conformance tables map `DISP-002` and `DISP-003` to these sections.
1. ADR-0009 §2.51 records the TypeScript difference. This ADR does not change it.

## 3. Consequences

- No behavior, test, conformance ID or public API changes.
- The [disposal contract page](../../docs/content/primitives/disposal-contract.md) stays as it
  is. It already lists both types.
- A change that makes TypeScript deliver the current message first needs its own issue. It
  then removes ADR-0009 §2.51 and the sentence in chapter 03 §3.8.

## 4. Rejected alternatives

- **Leave the two IDs without a rule in the chapter that owns the type.** The spec is the
  source of truth, and the only other sources are the tests and the code.
- **State hub disposal without the TypeScript difference.** The text would then describe four
  flavors only.
