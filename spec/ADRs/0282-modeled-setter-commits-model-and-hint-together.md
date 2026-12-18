# ADR 0282 — A modeled setter commits Model and ModeledHint together, then notifies

- **Status:** Accepted (rule 4 amended by ADR-0396)
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 05 §3, §3.2; chapter 12 `CVM-013`)
- **Related:** [ADR-0144](0144-formvm-failure-atomic-model-updates.md) (the prepare-then-commit precedent in `FormVM`), #1879.

## 1. Context

The setter of a modeled leaf committed `Model`, published `"Model"`, and only then
recomputed `ModeledHint` and called `OnModelChanged`. So a `"Model"` observer read the
previous model's hint; a throwing hinter left the model committed with a stale hint and no
repair; and a re-entrant assignment from a `"Model"` observer ended with a superseded hint
and a superseded `OnModelChanged` call.

## 2. Decision

The setter of a modeled leaf:

1. Returns when disposed (unchanged), and when the candidate equals the model (unchanged).
1. Runs the hinter on the candidate first. A hinter failure propagates and changes nothing.
1. Commits `Model` and `ModeledHint` together, and increments a private model generation.
1. Publishes `"Model"`; then, when the hint differs from the previous one, `"ModeledHint"`;
   then calls `OnModelChanged` with the new model.
1. After the `"Model"` notification, if the generation changed (a nested assignment ran),
   the outer call skips its `"ModeledHint"` notification and its `OnModelChanged` call. The
   nested assignment already did both for the newer model.
1. A failure from the local property-change channel is held; the remaining steps run; the
   first failure is then raised (the call-fed route of chapter 03 §3.6). TypeScript reports
   it through rxjs and does not raise it; Swift and Rust are unaffected.

`RepublishModel` (`CVM-010`) runs no hinter and no callback.

**Why:** preparing the hint first keeps one consistent pair of values in every observer's
view, and a hinter failure needs no rollback. The generation check is the one Rust already
keeps. Holding the local failure follows the call-fed route, which finishes the steps and
then rethrows the first failure.

## 3. Consequences

- A `"Model"` observer reads the new hint.
- A failing hinter leaves the VM as it was.
- `OnModelChanged` runs once for each accepted value that is not superseded during its own
  notification.

## 4. Rejected alternatives

- Commit, then recompute before any message. A hinter failure then needs a rollback of
  `Model`, which the hub may already have seen in a nested send.
- The status quo, with documented partial states. It leaves a stale hint with no repair.
