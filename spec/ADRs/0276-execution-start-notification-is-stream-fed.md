# ADR 0276 — The execution-start notifications of a run are stream-fed

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6, chapter 04 §10.2, chapter 20 §5.3, chapter 23; chapter 12 `CMD-023`)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md). Related: [ADR-0143](0143-formvm-single-flight-approval.md), [ADR-0216](0216-formvm-failed-sends-nested-registration-and-dirty-comparisons.md), #1909, #1882.

## 1. Context

`AsyncRelayCommand` raises `CanExecuteChanged` when a run starts. `AsyncResourceVM`
publishes `Loading` when a load starts. An outermost `FormVM` approval raises its
admission `CanExecuteChanged` before the persister runs. In C# and Python, a
`CanExecuteChanged` observer that failed on one of these notifications rolled back
the run, the load or the approval: the task, loader or persister did not run. One
faulty logging observer therefore disabled a command, a load or an approval.
TypeScript, Swift and Rust already let the run continue. ADR-0275 resolved the same
fault class for `ExpandableState.IsExpandedChanged` by making that stream stream-fed.

## 2. Decision

The notifications that a run raises for itself when it starts are stream-fed
(chapter 03 §3.6, rule 4): the `AsyncRelayCommand` execution-start
`CanExecuteChanged`, the `AsyncResourceVM` `Loading` publication, and the
`CanExecuteChanged` of an outermost `FormVM` approval admission. An observer failure
is discarded in C# and logged with `logger.exception` in Python, and the task,
loader or persister runs.

The call-fed entry "a `RaiseCanExecuteChanged` call" means a consumer's call, so it
stays call-fed. The completion notification, nested form approvals (ADR-0216) and
every other route stay as they are.

## 3. Consequences

- C# and Python change code. TypeScript, Swift and Rust already meet the rule, so no
  divergence entry is needed.
- One faulty logging observer no longer disables a command, a load or an approval.
- An observer that fails on every notification still raises its failure from the
  completion notification, which stays call-fed.
- Known cost: a bound control whose start observer failed may show a stale enabled
  state until the completion notification reaches it.

## 4. Rejected alternatives

- The cancel route: list the three notifications as call-fed with a rollback, and
  record TypeScript, Swift and Rust in ADR-0009. It contradicts chapter 03 §3.6
  rule 3, lets one observer block every run, and adds a divergence.
