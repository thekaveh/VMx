# ADR 0424 — No job item package; progress items follow a docs recipe

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (no chapter changes)
- **Related:** [ADR-0013](0013-notification-service.md), [ADR-0100](0100-async-resource-vm.md), [ADR-0199](0199-async-resource-loader-cancellation-restores-the-stable-state.md), [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #376, #389, #408, #1616.

## 1. Context

### 1.1 Background

- `AsyncResourceVM` (spec 23, ADR-0100) loads one value. Its state is `Idle`, `Loading`, `Ready` or `Error`, with
  no progress.
- The scheduler contract (spec 11 §6.1, ADR-0219) is the clock for delayed work. It has `now` and a cancellable
  `schedule`, and a consumer takes it at construction.
- A terminal state is a final state, such as succeeded, failed or cancelled.
- #1647 asked whether an optional package should ship a job item and a bounded job queue. Its readiness
  revision of 2026-12-03 decided no.

### 1.2 Current behavior

- No flavor has a job or progress view-model.
- Spec 23 §2 defines the four-status state. Spec 23 §7 restores the saved stable state on cancellation
  (ADR-0199).
- The `reset()` intent (ADR-0303) returns a resource to `Idle`. Cancellation still restores the saved stable
  state.
- The state-helpers docs page covers async resource state, delayed work, transient state and the return to
  `Idle`. It does not cover progress.

### 1.3 Consumer evidence

aws-tui (commit `fed196ea`) wrote a transfer item and a transfer queue by hand:

- [`transfer_vm.py` L163-L198](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/file_manager/transfer_vm.py#L163-L198):
  a finished item ignores a report that is not terminal.
- [`transfer_vm.py` L100-L127](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/file_manager/transfer_vm.py#L100-L127):
  the rate uses a 5-second sample window. The rate and the remaining time are absent below two samples or
  250 ms.
- [`transfers_vm.py` L259-L267](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/file_manager/transfers_vm.py#L259-L267):
  the queue keeps at most 100 finished items. It removes and disposes the oldest.
- [`operation_owner.py` L17-L100](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/operation_owner.py#L17-L100):
  a separate `OperationOwner` runs, cancels and drains the tasks of nine view-models.
- [`messages.py` L26-L34](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/messages.py#L26-L34):
  six transfer states.

A private TypeScript consumer has two more state sets (supplied observation in #1647). One view-model has seven
states and a per-row cancel flag. Another has four states and step progress.

## 2. Decision

### 2.1 No job item

VMx ships no job item, job queue or progress view-model, in core or in an optional package. The docs page
`docs/content/primitives/state-reactive-helpers.md` gains a "Progress And Job Items" recipe with six rules.

- The consumers disagree on the state set. aws-tui has six transfer states. The private TypeScript consumer has
  one view-model with seven states and a per-row cancel flag, and another with four states and step progress.
  A shared enum fits none of them without options.
- The ownership question is open elsewhere. aws-tui's item only presents progress, and a separate
  `OperationOwner` owns the tasks. An item that owns its work needs the awaitable drain of #1616. Streaming
  values are the subject of #389; ADR-0373 has since recorded that VMx ships no streaming resource type.
  Shipping an item before both are settled would fix one answer early.
- Existing primitives already compose the item. aws-tui's `TransferVM` wraps `ComponentVMOf`, and
  `TransfersVM` wraps `CompositeVM`. Cancel is a gated `RelayCommand`. The scheduler contract (spec 11 §6.1)
  gives `now` for a rate window.
- What consumers get wrong are rules, not types: late progress after a terminal state, a rate below two
  samples, and unbounded finished items. A recipe states the rules.
- `AsyncResourceVM` stays as it is. Spec 23 §7 restores the saved stable state on cancellation. That is the
  opposite of a visible cancelled outcome, so widening it is not an option.

### 2.2 Reopen condition

1. Reopen this decision only when #1616 and #389 are decided, and two applications in different flavors commit
   to one state set and one ownership model.

## 3. Consequences

- Applications compose a job item from a component view-model, a gated cancel `RelayCommand` and a
  `CompositeVM`, as aws-tui does.
- The docs recipe states the six rules: a terminal state is final, unknown totals stay unknown, the rate comes
  from the scheduler, finished items are bounded, the task owner is separate, and `AsyncResourceVM` is not
  reused for progress.
- No library code, conformance ID or API baseline changes. `spec/VERSION` stays 3.30.0.
- #1647 closes.

## 4. Rejected alternatives

- **An optional job package in five flavors, with new conformance IDs and an aws-tui pilot.** There is one
  public consumer, and the state sets conflict.
- **A progress field on `AsyncResourceVM`.** It changes the four-state shape and the cancellation rules of
  ADR-0100 and ADR-0199.
- **Deferring again.** The reopen condition makes the trigger testable.
