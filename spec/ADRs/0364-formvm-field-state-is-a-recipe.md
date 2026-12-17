# ADR 0364 — FormVM ships no per-field dirty, touched or draft state; a field-state recipe covers it

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no spec text change, no conformance ID)
- **Related:** [ADR-0040](0040-iproperty-not-adopted.md), [ADR-0048](0048-v3-form-vm-semantics.md),
  [ADR-0071](0071-form-validation.md), #380, #411, #593, #323.

## 1. Context

`FormVM` has one whole-model `IsDirty`, which is `Model != Snapshot` (spec chapter 20). No flavor
has a per-field dirty, touched or text-draft state. The public members are `snapshot`, `isDirty`
and `fieldError` in every flavor. A deny publishes `FormRevertedMessage`, and an approve runs the
`onApproved` hook.

Forms with numeric or formatted inputs need field-level feedback. nnx-studio staged a field-draft
type in its own repository after 17 view files parsed numbers by hand. The #411 lens pilot
recommended no public field-path abstraction for FormVM and a short recipe instead, and ADR-0040
rejected wrapped backing fields.

## 2. Decision

1. `FormVM` gets no field descriptor, per-field dirty, touched or draft API in any flavor.
1. Field dirty compares one field of `model` and `snapshot`. Touched is set only by an explicit view
   call. A text draft writes only parsed values into the model.
1. The validator keys are the one key space for a field's errors, dirty, touched and draft state.
1. An approve or a deny ends the session: touched clears and drafts reseed.
1. The FormVM docs page shows this as a checked recipe ("Field Dirty, Touched And Draft State").
1. The question reopens when a second consumer ships the same field-draft type, with its code.

**Why:**

- The shipped surface is enough: `model`, `snapshot`, `fieldError`, `onApproved` and
  `FormRevertedMessage` exist in every flavor. The recipe test passes five cases: a changed and
  restored field is clean, a programmatic edit marks nothing touched, unparsed text stays out of
  the model, a deny ends the session, and an approve moves the baseline.
- One consumer does not settle parser, reseed and commit policies for five flavors. The recipe gives
  that consumer the shape in about 30 lines.
- A touched set driven by model notifications would mark fields that the user never touched when
  a program calls `setModel`.

## 3. Consequences

- No library code, public API, spec chapter, conformance ID, version or CHANGELOG changes in any
  flavor.
- The recipe runs in the TypeScript unit suite.

## 4. Rejected alternatives

- **A field layer on `FormVM` (`FormVM.fields()` handing out drafts).** One consumer, five flavors,
  and parser and reseed policy in the library.
- **A touched set driven by model notifications.** A programmatic `setModel` would mark fields the
  user never touched.
- **Dirty by reflection over nested paths and collection indices.** ADR-0040 and the #411 pilot
  reject it.
- **Draft text in the domain model.** Text that does not parse would reach validators and the
  persister.
