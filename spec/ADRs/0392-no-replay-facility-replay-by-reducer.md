# ADR 0392 — No replay facility; replay folds a pure reducer over recorded actions

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (no normative change)
- **Related:** #409, #406, #323, #79, #2498, #2511.

## 1. Context

- The issue's own condition: "defer if explicit action/effect boundaries are absent". #406 supplies them as a recipe, and then replay is a fold. The prototype test at `38e86db7` records 5 actions (2 of them effect results), replays to a state equal to the live model, replays the first 3 to the failure state, and runs no effect during replay.
- Hub messages carry no values: `PropertyChangedMessage` has `sender`, `senderName` and `propertyName` only (`langs/typescript/src/messages/propertyChanged.ts:11-13`). The TypeScript guide already puts replay and time travel out of scope for DevTools (`docs/content/flavors/typescript.md:249-251`).
- The RTS games record player orders and replay the simulation, never UI commands; the study's crate replays below the view-models (comment of 2026-12-03). The game guide #2511 already plans "Commands Push Orders". A command journal in VMx would duplicate the host's order queue.
- No consumer asked for a replay testkit.

> **Note (corrections since this ADR).** The cited lines of `typescript.md` were stale at
> merge. The sentence that puts replay and time travel out of scope is in §7.4.8 "DevTools
> Observability" of `docs/content/flavors/typescript.md`.

## 2. Decision

1. VMx ships no replay facility, recording format, replay transport or command journal. The DevTools bridge stays observation-only (`langs/typescript/src/devtools/redux.ts:66-67`).
1. Replay covers state that changes only through a pure reducer (the #406 recipe). The application records the actions the reducer accepts, effect results included, and replays by folding the reducer over them from the initial state.
1. Replay runs no effect and executes no command.
1. Determinism is the application's duty: the reducer reads no clock and no random source; such values arrive inside actions.
1. The application bounds and redacts its recordings.
1. A host that replays gameplay records its orders below the view-models and replays its simulation; VMx commands only push orders (#2511).

## 3. Consequences

- No library, spec chapter, conformance or API baseline change.
- `state-reactive-helpers.md` gains §6.5.5.6, and the DevTools section of the TypeScript guide links it.

## 4. Rejected alternatives

- A replay testkit with a fixture format in five flavors: fixture versioning, portability checks and spy transports around a fold that is one expression once a pure reducer exists.
- A `CommandJournal<T>` that wraps commands (RTS study sketch): the host already queues command parameters as orders and owns the tick stamp and transport; a VMx journal would duplicate that queue without the stamp.
- Replay or time travel through the Redux DevTools bridge: hub messages carry no values to restore, and acting on incoming messages would let an inspector run code.
- Re-executing recorded commands: commands run live effects.
