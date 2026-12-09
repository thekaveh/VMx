# ADR 0311 — Every concrete command notifies `CanExecuteChanged` once at disposal

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 04 §5, §10.2, §11 and `CMD-025`)
- **Amends:** [ADR-0222](0222-command-wrappers-notify-once-at-disposal.md)
  (the relay-clause sentence) and
  [ADR-0068](0068-disposed-relay-commands-are-inert.md) (the disposal
  notification sentence). Related:
  [ADR-0056](0056-v3-async-command-cancellation.md), #1849.

## 1. Context

Disposing an idle `AsyncRelayCommand` makes it report `CanExecute == false`, but
no flavor sent a `CanExecuteChanged` notification for that change. A C# control
bound to the command therefore stayed enabled. `RelayCommand` and
`RelayCommand<T>` already sent exactly one notification at disposal in all five
flavors, and the three command wrappers did so under ADR-0222.

Chapter 04 §5 left the relay notification optional (MAY), and §10.2 stated no
disposal rule for the async command. Before this ADR, the async command's
disposal behaved as follows:

- C# raised no event. Its `RaiseCanExecuteChanged` returned early after
  disposal.
- Python and TypeScript completed the change stream without a value. Swift
  finished its subject without a value.
- Rust disposed the change hub only.

A C# event has no completion, so a notification is the only way a bound control
learns the disabled state. ADR-0222 adopted the same rule for the wrappers for
exactly this reason.

## 2. Decision

1. Disposing a live `AsyncRelayCommand` MUST send exactly one `CanExecuteChanged`
   to its subscribers, after the command is inert (a subscriber reads
   `CanExecute == false`) and before its streams complete or are disposed. A
   repeated disposal sends nothing.
1. The rule is the same for a command disposed while in flight: one notification
   at disposal, and the §10.2 completion notification of the cancelled run is not
   sent afterwards. All five flavors already drop it after disposal.
1. The chapter 04 §5 relay clause changes from MAY to MUST, for `RelayCommand`
   and `RelayCommand<T>`. Chapter 04 §10.2 states the async rule. The wrapper rule
   of §8.4 (ADR-0222) does not change.

**Why:**

- A C# event has no completion, so a notification is the only way a bound control
  learns the disabled state. ADR-0222 adopted the wrapper rule for exactly this
  defect.
- The relay commands of all five flavors already notify once. The async command
  is the only concrete command without it, so a MUST costs one line per flavor.
- One rule for idle and in flight needs no branch. The in-flight completion
  notification is already dropped after disposal, so today the last signal is the
  start notification.

## 3. Consequences

- Every flavor's `AsyncRelayCommand` sends one more notification at disposal.
  Code that counted async-command notifications sees one at disposal.
- A control bound to a disposed async command re-reads `CanExecute` and shows the
  disabled state in every flavor.
- The relay clause of chapter 04 §5 and the disposal sentence of ADR-0068 change
  from MAY to MUST. The catalog gains `CMD-025`.

## 4. Rejected alternatives

- **MAY, the wording of chapter 04 §5 before this ADR.** It leaves the C# bound
  control defect that ADR-0222 rejected for the wrappers.
- **No notification.** It contradicts the relay commands of all five flavors and
  ADR-0222.
- **No notification for an in-flight disposal.** It needs a branch, and the
  `IsExecuting` change to `false` at the end of the cancelled run is then never
  announced.
