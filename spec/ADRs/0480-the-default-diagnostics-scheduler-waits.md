# ADR 0480 — The default diagnostics scheduler of C#, Python and Rust waits 100 ms

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rule when the
  flavors land)
- **Clarifies:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md)
  §2.7 rule 1. Related: #3103, #2158, #2159, #2169.

## 1. Context

Some development diagnostics of registered reactive state run one *later task* after the
misuse, on the diagnostics scheduler
([proposal](../proposals/2026-11-15-registered-reactive-state.md) R19.12). The default of
C#, Python and Rust is a timer thread, and the task had no delay. So a check could run
between two statements of the caller and report correct code. In Rust, 200 rounds of a state
write, a pause of 20 µs and `construct()` gave 55 and 78 false reports of R19.7 in two runs.

## 2. Decision

1. While no diagnostics scheduler is set, a later task runs 100 ms after it is scheduled in
   C#, Python and Rust.
1. On a scheduler that a host or a test sets, it stays a zero-delay action.
1. Swift keeps the main queue, and TypeScript keeps one macrotask.
1. The delay is an internal constant. A host that wants another delay sets its own
   scheduler.

## 3. Consequences

- A short pause between two statements gives no report. A pause that is longer than the
  delay, such as a breakpoint, still can.
- One task makes every check that waits when it starts. A check that joins a scheduled task
  late waits less than 100 ms, so a false report stays possible when the task starts in that
  short window.
- Swift code that runs off the main thread can still get a false report.
- The tests set a virtual-time scheduler, so they do not change. No conformance ID is added.
- Rust changes now. The C# and Python diagnostics (#2158, #2159) start with the delay.

## 4. Rejected alternatives

- **A second check that confirms the first.** It needs more state for each node.
- **Keep no delay and document the false reports.** People stop reading a diagnostic that
  reports correct code.
