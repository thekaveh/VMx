# ADR 0408 — A deferred batch Reset's failure on a failure path takes the stream-fed route

- **Status:** Accepted (clarified by ADR-0483)
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 06 §4.1, chapter 07 §5, chapter 03 §3.6 rule 4; `COMP-066` and `GRP-019`)
- **Amends:** [ADR-0266](0266-batch-reset-and-nested-publication.md) §2 item 7.
- **Related:** [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md) §2.4,
  [ADR-0200](0200-each-lifecycle-failure-reaches-one-reporting-route.md),
  [ADR-0279](0279-python-subscriber-failure-log-contract.md), #2592.

## 1. Context

A batch `Reset` that completes while a membership transaction is open waits until that transaction
ends (ADR-0266). The end of the transaction receives a flag that is true only when the operation
succeeded, and it raises the failure of the deferred `Reset` only when the flag is true. When the
operation that ends the transaction fails, C#, Python and TypeScript drop that failure: the
operation's own failure is raised, and the `Reset` failure reaches no caller and no log. ADR-0266
§2 item 7 records this as a known silent drop and asks for a decision under ADR-0200, which says
that each failure reaches exactly one reporting route.

A Python `Reset` subscriber that raises during a failed `add` is the example: the `add` raises the
construct hook's error, and the subscriber's error disappears. In TypeScript a local subscriber's
failure already goes to rxjs `config.onUnhandledError`, so the drop applies to a failure of the
publication itself, such as a hub `send` that throws. Rust re-raises a deferred publication's panic
after the transaction window closes, and Swift subscribers cannot fail.

## 2. Decision

Owner decision, 2026-12-13: report the failure on each flavor's stream-fed route.

1. When the operation that ends the transaction failed, its own failure stays the one raised
   (ADR-0200 §2.1). A failure of a `Reset` deferred behind that transaction goes to the stream-fed
   route of chapter 03 §3.6 rule 4. When the operation succeeded, the `Reset` failure is raised as
   before.

1. Python logs the failure with `log_stream_fed_failure` (ADR-0279), at level `ERROR` with
   `exc_info`. The record's `vmx_channel` is the container's channel:

   | `vmx_channel`                    | Failing delivery                                      |
   | -------------------------------- | ----------------------------------------------------- |
   | `CompositeVM.collection_changed` | a deferred batch `Reset` of a failed composite change |
   | `GroupVM.collection_changed`     | a deferred batch `Reset` of a failed group change     |

1. TypeScript reports the failure through rxjs `config.onUnhandledError`, with the internal
   `reportUnhandled` helper.

1. C# discards the failure, which is its stream-fed route (ADR-0191 §2.4). Rust keeps re-raising
   the panic of a deferred publication after the transaction window closes, and Swift subscribers
   cannot fail. These three flavors change no code.

1. The rule covers the deferred batch `Reset` of `CompositeVM` and `GroupVM`. A deferred disposal's
   failure on a failure path follows the same flag and is not changed here.

Rejected:

- Keep the drop as the rule. A `Reset` subscriber failure on a failure path stays invisible in C#
  and Python, against ADR-0200.
- Throw both failures together. The thrown type changes, so each flavor would need a major
  version.

## 3. Consequences

- Chapter 06 §4.1 and chapter 07 §5 state the route. `COMP-066` and `GRP-019` cover it in all five
  flavors.
- ADR-0266 §2 item 7 no longer describes a silent drop for the deferred `Reset`.
- The Python channel list in the flavor guide names the two new channels.
- No public API changes. A Python application that filters `vmx` log records sees records on two
  new channels; a TypeScript application sees the failure in `config.onUnhandledError`.
