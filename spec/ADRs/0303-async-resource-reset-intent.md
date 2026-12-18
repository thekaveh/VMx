# ADR 0303 — `AsyncResourceVM` gains a `reset` intent that returns it to `Idle`, with no command

- **Status:** Accepted (publication rule amended by ADR-0410)
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 23 §1, §4, §5, §6, §9 and §11; chapter 12 `ARES-016` and `ARES-017`)
- **Extends:** [ADR-0100](0100-async-resource-vm.md). Related:
  [ADR-0228](0228-discard-retry-cancel-restores-the-stable-state.md),
  [ADR-0238](0238-owner-declared-keyed-resource-driver.md),
  [ADR-0244](0244-async-resource-start-refused-from-disposed-observer.md),
  [ADR-0302](0302-async-resource-refresh-and-ensure-loaded.md), #1622.

## 1. Context

ADR-0100 gives `AsyncResourceVM` a `load` intent, admitted only from `Idle`, and
a `cancel` intent that is effective only while `Loading` and restores the saved
stable state (chapter 23 §4, §5 and §7). No intent returns a `Ready` or `Error`
resource to `Idle`. A consumer that wants to clear the value must either dispose
the resource and build a new one, or hand-roll the state machine that
`AsyncResourceVM` exists to replace.

aws-tui's `IcebergPreviewVM.bind` takes the first option, and its comment says
so: it rebuilds the resource "because `AsyncResourceVM` has no reset". The
rebuild costs lifecycle messages, scheduler hops and subscription re-wiring on
every selection change
([`iceberg_preview_vm.py`](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/glue/iceberg_preview_vm.py#L311-L345)).
A second aws-tui view-model, whose target changes clear its value, keeps a
hand-written revision counter for the same job
([`job_run_detail_vm.py`](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/emr_serverless/job_run_detail_vm.py#L102-L168)).

Every step of a reset already exists in the dispose path of each flavor: the
identity advance, the cancellation of the current operation and both async
commands, and the release of the accepted value through `CleanupValue`
(chapter 23 §10). A reset reuses those steps without the teardown.

The decision was taken in the readiness review of #1622 on 2026-12-03.

## 2. Decision

1. **A `reset` intent with no command.** The names follow ADR-0006: C# `Reset`,
   and `reset` in Python, TypeScript, Swift and Rust. No `ResetCommand` exists in
   any flavor. The three commands and their predicates keep their meaning.

1. **Effect from `Loading`, `Ready` or `Error`.** Reset advances the operation
   identity (chapter 23 §6), cancels the current operation and both async
   commands, releases the accepted or retained value through `CleanupValue`
   exactly once (chapter 23 §9), and installs `Idle` as both the visible and the
   stable state. It publishes one `State` property-change, which also invalidates
   the three command predicates. A value-bearing `Error` and a value-less `Error`
   behave alike.

1. **No-op from `Idle` and after disposal.** A reset from `Idle` and a reset
   after disposal publish nothing and never call the loader. The check is the
   inert check that a start uses (ADR-0244).

1. **In-flight work is stale.** The identity advances without starting an
   operation, so every completion of the superseded operation is stale (chapter
   23 §6). A stale value is cleaned by the existing stale-success path and is
   never installed. An awaited `Load` or `Reload` that a reset supersedes
   completes normally, and no command error is emitted.

1. **Never throws.** Like `Cancel`, `reset` does not throw.

## 3. Consequences

- `ARES-001` to `ARES-015` keep their meaning. `Load`, `Reload`, `Cancel` and
  disposal keep their rules, and their tests pass unchanged.
- After a reset the stable state is `Idle`, so a later `Cancel` of a new load
  restores `Idle` (ADR-0228).
- A seeded resource (#2178) resets to `Idle`, not to its seed.
- The public surface grows by one member in each flavor. As ADR-0302 §3 notes for
  `refresh` and `ensureLoaded`, a Python or TypeScript subclass that already
  declares `reset` conflicts with the base class.

## 4. Rejected alternatives

- **Keep dispose and rebuild.** Each re-bind pays for lifecycle messages,
  scheduler hops and subscription re-wiring, and every consumer repeats the
  rebuild.
- **Let `Cancel` reach `Idle` from `Ready` or `Error`.** `Cancel` restores the
  saved stable state (chapter 23 §7, ADR-0228), and `ARES-005`, `ARES-006` and
  `ARES-013` depend on that rule.
- **A `ResetCommand`.** A reset is owner policy on a context change, not a user
  gesture. A command adds a predicate and public surface in five flavors. A view
  that needs a button wraps `reset()` in a `RelayCommand`.
- **The keyed driver (ADR-0238).** The driver has no rule that clears a value,
  it starts a load when its key changes, and an unkeyed resource such as
  aws-tui's still needs a reset.

## 5. Relations

- **ADR-0100.** This ADR extends it. Chapter 23 §5 gains the `Reset` rows.
- **ADR-0228 and ADR-0238.** This decision agrees with both. The reset changes
  no keyed-driver state (`startedKey` or `outdated`). A later key change starts
  a load with `load()` from `Idle` (ADR-0238 §2.2, rule 6).
- **ADR-0244.** The reset uses the same inert check as a start.
- **ADR-0302.** After a reset the status is `Idle`, so `refresh` and
  `ensureLoaded` both start a load.

## 6. Pilot

This pilot is not pushed to aws-tui. It is the rewrite of `IcebergPreviewVM.bind`
that the new intent enables, shown beside the current method at
[fed196ea](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/vm/glue/iceberg_preview_vm.py#L311-L345):

```python
def bind(self, location: str | None, *, profile: str | None, region: str) -> None:
    """Bind to a table location. Resets to an unloaded, empty pane."""
    self._location = location
    self._profile = profile
    self._region = region
    self._requested_snapshot_id = None
    self._limit = ROW_LIMIT_STEPS[0]
    self._load_requested = False
    self._resource.reset()  # no-op when Idle or disposed
    for name in ("snapshot_id", "limit", "columns", "rows", "error_text", "state"):
        self._notify(name)
```

The rewrite removes the Idle and disposed guard, the rebuild (`_release_resource`,
the `_new_resource` call and `construct`), the subscription re-wiring and the
docstring rationale. It keeps the field resets and the six notifications.

## 7. Evidence

The Python prototype of this decision (#1622, not pushed) was checked under both
retention policies, as recorded in #1622. From `Idle`, no notification and no
loader call. From `Ready`, both `Error` forms and `Loading`, the state became
`Idle` with one `state` notification, only `load_command` was executable, each
value was cleaned once, a late value was cleaned and not installed, and the
awaited reload raised nothing. After `dispose()`, nothing happened. The record
reports 52 `ARES` tests and `mypy --strict` passing.
