# ADR 0460 — No playback clock type; a tick clock reads the injected scheduler

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (no normative change)
- **Related:** [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md),
  [ADR-0225](0225-swift-notification-scheduler-parameter.md),
  [ADR-0440](0440-rust-streams-sample-with-delayed-task.md), #1694, #670, #2498, #2507.

## 1. Context

ADR-0219 made the injected scheduler the one clock for delayed work, and it rejected a second
clock interface (§4). #1694 asked for a playback clock with a position, a rate, seek and scrub,
and for a timeline view-model, both over that scheduler.

No known consumer implements playback. The RTS-scale MVVM study (#2498) has a consumer of a
related shape: a simulation with fixed ticks that draws frames between them. It reads the phase
between two ticks on each frame and publishes nothing for it.

## 2. Decision

1. VMx ships no playback clock, tick clock, timeline view-model or interpolated-value type in
   any flavor.
1. A checked TypeScript recipe on the state helpers page, "Ticks And Interpolation", shows a
   `TickClock` and a `Sampled<T>` value. The rules below hold in every flavor.
1. The ticks that are due and the phase `alpha` come from one number, the time since the start
   in ticks less the ticks already taken. So
   `alpha = clamp((now - lastDueAt) / tickLength, 0, 1)`, where `lastDueAt` is the scheduler
   time at which the last tick taken was due. No second timer exists.
1. `alpha` stops at 1 while the next tick waits, for example for lockstep orders. The tick stays
   due, and a view never draws past the model.
1. Nothing is published for a frame. A view reads `alpha` and the two samples when it draws. The
   presenter publishes only when a tick changes a value.
1. The simulation never reads `alpha` or a sampled value. Due ticks beyond a catch-up limit are
   dropped and counted. They do not run late.
1. A host owns time by injecting a scheduler that it advances, and a paused game stops advancing
   it. Timed states (#2507) read the same scheduler.
1. A scheduler can read the system clock, as the usual real-time schedulers of C#, Python and
   TypeScript do, and that clock can be set back. The tick clock then counts no time, and it
   goes on from the new time.
1. The difference of two scheduler times is a `TimeSpan` in C# (`IScheduler.Now`), a `timedelta`
   in Python (`SchedulerBase.now`), a number of milliseconds in TypeScript
   (`SchedulerLike.now()`) and a `Duration` in Rust (`Scheduler::now()`). Swift uses
   `NotificationScheduler.seconds(from:to:)` (ADR-0225).
1. Continuous playback (rate, seek, range, loop, scrub), a cursor over an index and a timeline
   with tracks get no recipe. A later recipe derives the position from an anchor,
   `position = anchorPosition + rate * (now - anchorTime)`, and publishes only on play, pause,
   seek and a change of rate.
1. Reopen this decision when a second consumer ships a tick clock of this shape, or when a
   consumer plays media or animation through VMx view-models. Either one shows its code.

## 3. Consequences

- The state helpers page gains the section, and the game view-layer page links to it. The recipe
  runs as `langs/typescript/tests/unit/tickClockRecipe.test.ts`.
- No library code, spec chapter, conformance ID or public API changes.

## 4. Rejected alternatives

- **A `PlaybackClock` helper in every flavor.** No consumer plays media or animation through
  VMx.
- **A tick-clock helper in every flavor.** It is small application code, and its only consumer
  has already written it. A type needs spec text, conformance IDs and five API baselines.
- **A clock that publishes each frame.** It floods the hub with messages that no view needs.
- **A phase that starts at the frame that ran the tick.** The study proposed it. That frame
  comes some time after the tick was due, so the drawn steps get uneven. With 20 ticks a second
  and a frame each 40 ms, a unit that moves 10 units per tick then moves 10, 10, 10, 8 and 2
  units in five frames instead of 8 each time.
