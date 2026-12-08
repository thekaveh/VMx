# ADR 0290 — A FormVM deny sends its hub messages before CanExecuteChanged

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 20 §5.4, §5.5 and §8; chapter 12 `FORM-046`)
- **Related:** [ADR-0092](0092-form-model-hub-publication.md), [ADR-0180](0180-nested-formvm-updates-notify-at-the-outermost-update.md), [ADR-0196](0196-form-and-notification-command-enablement.md), #1772.

## 1. Context

Chapter 20 gave one notification order: the `SetModel` order of §5.2 (errors, then `CanExecuteChanged`,
then the model message). §5.4 rule 3 and §5.5 applied that order to every update. Every flavor sends a
deny's notifications in another order: `ErrorsChanged`, `FormRevertedMessage`, the model message, then
`CanExecuteChanged`. The `FORM-041` nested-deny scenario expects that order, and chapter 20 §8 listed the
deny's two hub messages without a place for `CanExecuteChanged`.

## 2. Decision

A deny that commits sends, in every flavor: `ErrorsChanged` (when the error map changed), then
`FormRevertedMessage`, then the model `PropertyChangedMessage`, then `ApproveCommand.CanExecuteChanged`
(when ADR-0196 requires it). `SetModel` keeps its §5.2 order: errors, then `CanExecuteChanged`, then the
model message.

**Why:** all five flavors and the second `FORM-041` scenario already use this order, so nothing changes for
a consumer. ADR-0196 §2 picks the simplest option that is uniform across the five flavors; both options
are uniform, and this one changes no code. A deny commits its state before it sends any notification
(§5.4), so a hub subscriber reads the settled `CanExecute()` in either order; only the position of the
event differs.

## 3. Consequences

- No behavior or API change. `FORM-046` pins the deny order in every flavor.
- Chapter 20 §5.4 rule 3, §5.5 and §8 state the order; §5.2 is unchanged.

## 4. Rejected alternatives

- Raise `CanExecuteChanged` before the deny's hub messages. It changes five flavors, the `FORM-041`
  expectations and the order that existing consumers observe, and no observer gains a settled value from it.
- Leave the order unstated. An implementer who follows §5.2 for a deny fails `FORM-041`.
