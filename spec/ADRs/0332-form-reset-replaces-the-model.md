# ADR 0332 — FormVM reset replaces the model and the snapshot without persisting

- **Status:** Accepted
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 20 §2, §5.1 to §5.6, §8, §10 and §11; chapter 12 `FORM-047` to `FORM-050`)
- **Extends:** [ADR-0087](0087-formvm-reset-on-approved.md), [ADR-0092](0092-form-model-hub-publication.md). Related:
  [ADR-0143](0143-formvm-single-flight-approval.md),
  [ADR-0174](0174-formvm-queues-updates-during-approval-publication.md),
  [ADR-0215](0215-formvm-callbacks-run-with-no-form-lock.md),
  [ADR-0290](0290-formvm-deny-notification-order.md), #617, #593.

## 1. Context

Chapter 20 gives `FormVM` one way to replace the model after a successful
persist: `resetOnApproved` (ADR-0087, §5.1). A form whose target changes, such as
an editor that switches to another record, has no such path. Its application
disposes the form and builds a new one, together with its subscriptions. The
flagship apps build a new form for each bind and keep bookkeeping so that retired
forms still receive `OnApproved` (#617, comment of 2026-11-12).

A reset that runs without persisting needs one rule for a save that is still in
flight. A `SetModel` that races the persist is overwritten by `resetOnApproved`
(§5.1), which is right for a save of the same record. After a switch to another
record, the same overwrite would put the old record back when the late save
returns. A reset means "new target", so the late commit must not touch the new
state.

## 2. Decision

Decided in the readiness revision of 2026-12-03. The owner confirms or changes it
when reviewing this pull request.

`FormVM` gains `Reset(initial)`. It is a model update like `SetModel` and deny,
and it never persists. Chapter 20 §5.6 states these rules:

1. **Admission.** A disposed form ignores `Reset` before any callback (§10). A
   flavor with a null guard on `SetModel` rejects a null `initial` the same way
   (§5.2 step 2).
1. **Preparation.** The snapshotter runs twice on `initial`, giving an independent
   live model and snapshot. The validators run on the live model. In strict mode,
   the update computes the previous dirty state and the next one: two equality
   comparisons, as in a strict deny. Non-strict mode runs none (ADR-0216). No form
   state changes.
1. **Failure atomicity.** A failing callback propagates to the caller unchanged,
   and nothing is committed or published (§5.4).
1. **Commit.** `Model`, `Snapshot` and the error map are installed in one step.
   There is no equality short-circuit: a reset to an equal model still commits.
1. **Publication.** The §5.2 order applies: `ErrorsChanged` when the error map
   changed, then `ApproveCommand.CanExecuteChanged` once when `IsValid` changed or,
   in strict mode, `IsDirty` changed, then one model `PropertyChangedMessage`. A
   reset sends no `FormRevertedMessage`, makes no persister call, and sends nothing
   on `OnApproved` or `ApproveErrors`.
1. **Nesting and queues.** `Reset` is an update for the rules of §5.3, §5.4 and
   §5.5, as `SetModel` is. A reset from `resetOnApproved` or another callback of the
   post-persist commit is queued and replays after `OnApproved`. A reset from an
   `OnApproved` subscriber runs at once. A reset from a validator of another update
   commits at once, and the interrupted update commits nothing.
1. **In-flight approval.** A reset that commits after an approval's admission and
   before its settlement step 1 supersedes the post-persist commit. The approval
   skips `resetOnApproved` and the snapshot advance. It checks for the reset before
   it calls `resetOnApproved`, and again under the state lock at step 1. It still
   settles: it clears the in-flight mark, raises `CanExecuteChanged` once, and
   publishes `OnApproved(captured)` on success. A queued reset does not supersede,
   because it commits only after settlement.
1. **Disposal** during an approval keeps §10: settlement is suppressed whether or
   not a reset happened.

**Why:** the rules of §5.2 to §5.5 already cover disposal, failure atomicity,
nesting, queueing and cross-thread waits for `SetModel` and deny, so `Reset` reuses
them. A reset changes the baseline, so it is never a no-op, like a deny. Rule 7
keeps a late save from putting the old record back. Settling the superseded
approval, rather than cancelling it, tells its caller the outcome (§5.3 settles
each admitted approval exactly once), and a flagship can then keep one form.

The publication order follows §5.2, not the deny order of ADR-0290. A reset is not
a revert, so it sends no `FormRevertedMessage` and has no reason to follow the
deny order.

## 3. Consequences

- Each flavor adds `Reset`. The results of `FORM-001` to `FORM-046` do not change,
  including the deny order of `FORM-046` and the rule that `resetOnApproved`
  overwrites a racing `SetModel` or deny (§5.1).
- The persister signatures do not change (ADR-0087 rejected widening them).
- Chapter 20 §5.6 states the rules. Sections 2, 5.1 to 5.5, 8, 10 and 11 name
  `Reset` where the update rules apply. Chapter 12 adds `FORM-047` to `FORM-050`.
- The post-persist commit of each flavor gains one check beside its disposal
  check. `Reset` is the only new public member.
- Out of scope: a persister refusal reason (#365), a local change stream (#593
  item 4), and any change to `resetOnApproved`.

## 4. Rejected alternatives

- Reset as `SetModel` plus a snapshot write: two publications, and a dirty state
  between them.
- Letting `resetOnApproved` or the snapshot advance overwrite a reset (the
  `SetModel` race rule of §5.1): that puts the old record back after a switch.
- Cancelling or silencing the in-flight approval on reset: the persist already ran,
  and its caller must learn the outcome (§5.3 settles each admitted approval
  exactly once).
- A `FormRevertedMessage` on reset: that message means "reverted to the snapshot",
  which a reset does not do.
- A local `changed` stream (#593 item 4): §5.2 says FormVM adds no separate
  local property-change stream.
