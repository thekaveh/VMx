# ADR 0279 — The Python subscriber-failure log records carry a stable channel name

- **Status:** Accepted
- **Date:** 2026-12-06
- **Spec version:** 3.30.0 (chapter 03 §3.6)
- **Extends:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md) (§2.4). Related: [ADR-0171](0171-failing-local-subscriber-does-not-suppress-the-hub-message.md), [ADR-0257](0257-notification-vm-timer-failures-are-contained.md), #1636, #1761.

## 1. Context

Python logs each stream-fed subscriber failure with `logger.exception`, which writes the
message text and the traceback. No record carries a stable key, and no documentation
names the loggers. An application that keeps user data out of its logs (aws-tui) matches
one logger name and one message prefix, so it misses the other channels, and a change to
any message text silently disables its redaction. The message texts name ADRs and spec
sections that change over time.

## 2. Decision

Every stream-fed subscriber failure in Python goes through one private helper,
`vmx._subscriber_failures.log_stream_fed_failure`. It calls
`logger.exception(..., extra={"vmx_channel": channel})` on the module's `vmx.*` logger.
The record is at level `ERROR` with `exc_info`, and it carries `vmx_channel`, a stable
name of the failing channel:

| `vmx_channel`                           | Failing delivery                                              |
| --------------------------------------- | ------------------------------------------------------------- |
| `MessageHub.messages`                   | a hub subscriber                                              |
| `DerivedProperty.value_changed`         | a `DerivedProperty` subscriber (`isolated()`)                 |
| `SearchableState.filtered`              | a `SearchableState` subscriber (`isolated()`)                 |
| `SearchableState.filter`                | a `SearchableState` predicate                                 |
| `RelayCommand.can_execute_changed`      | a trigger emission                                            |
| `AsyncRelayCommand.can_execute_changed` | a trigger emission                                            |
| `AsyncRelayCommand.execution_start`     | the execution-start notification (ADR-0276)                   |
| `AsyncResourceVM.loading`               | the `Loading` publication (ADR-0276)                          |
| `FormVM.approve_admission`              | the approval admission notification (ADR-0276)                |
| `DelayedTask.action`                    | the scheduled action                                          |
| `NotificationVM.decay_tick`             | a decay tick (ADR-0257)                                       |
| `NotificationVM.auto_dismiss`           | the auto-dismiss at expiry (ADR-0257)                         |
| `ExpandableState.is_expanded_changed`   | a subscriber of the expansion stream (`isolated()`, ADR-0275) |

The message text stays informative and is not a stable interface. Chapter 03 §3.6 rule 4
states the contract.

## 3. Consequences

- A redaction filter matches `vmx_channel` and does not depend on a message text. A
  logger-level filter on `vmx` does not see records from child loggers; a handler filter
  does, and the docs recipe uses one.
- The helper is private, so the public API does not change, and no message text or logger
  name changes.
- The three sites that ADR-0276 added join the contract.

## 4. Rejected alternatives

- A process-global `vmx.set_subscriber_failure_handler(handler)`. It is global mutable
  library state that tests and co-hosted applications would fight over, and `logging`
  already provides redirection and redaction.
- A handler per hub. The `DerivedProperty`, `SearchableState`, command, `DelayedTask` and
  `NotificationVM` sites have no hub to ask.
- A cross-flavor seam. C# discards the failure, TypeScript uses rxjs
  `config.onUnhandledError`, Rust uses the panic hook, and Swift subscribers cannot fail.
  None has a redaction problem in evidence.
- Stable message texts. They name ADRs and spec sections that change; an attribute is the
  stable key.
