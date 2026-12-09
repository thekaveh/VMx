# ADR 0318 — Rust keeps the concrete message hub, with no hub trait

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 03 §3; no normative change)
- **Clarifies:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md).
  Related: [ADR-0120](0120-rust-id-based-message-senders.md),
  [ADR-0141](0141-rust-opt-in-bounded-hub-recorder.md),
  [ADR-0211](0211-rust-notifications-feature-hub-trait-and-no-snapshot-history.md),
  #1845, #673, #367.

## 1. Context

C#, Python, TypeScript and Swift declare a message-hub contract, and their
view-models accept any implementation of it. Rust has only the concrete
`MessageHub` struct (`langs/rust/src/messages.rs`), and every view-model and
builder takes that struct. No record named this difference, so an audit could
not tell a deliberate idiom from a gap.

| Flavor     | Hub contract                                            | How a view-model takes the hub                              |
| ---------- | ------------------------------------------------------- | ----------------------------------------------------------- |
| C#         | `IMessageHub`, `ITransactionalMessageHub`               | `IMessageHub hub`                                           |
| Python     | `MessageHubProto`, `TransactionalMessageHubProto`       | `hub: MessageHubProto[Message]`                             |
| TypeScript | `IMessageHub`, `ITransactionalMessageHub`               | `hub: IMessageHub`                                          |
| Swift      | `MessageHubProtocol`, `TransactionalMessageHubProtocol` | `hub: MessageHubProtocol`                                   |
| Rust       | none: `pub struct MessageHub`                           | `hub: MessageHub`, for example `ComponentVm::with_services` |

- The Rust `MessageHub` public methods are `new`, `record`, `subscribe`,
  `subscribe_with_completion`, `subscribe_value`, `send` and `batch`, plus the
  deprecated `history` (always empty since 0.31.0) and `dispose`.
  `NullMessageHub::hub()` returns a disposed `MessageHub`.
- The Rust `Message` enum is closed, with six variants. `Custom` carries a
  name and a sender identity but no payload (#673).
- The `NotificationHubApi` trait (`langs/rust/src/notifications.rs`, ADR-0211)
  is the notifications sub-package's own hub trait. It is not the message hub,
  and this ADR does not change it.
- The report that opened #1845 records that passing a wrapper struct to
  `ComponentVm::with_services` fails with `E0308` (expected `MessageHub`).

## 2. Decision

Rust keeps the concrete `MessageHub` struct and adds no message-hub trait.
View-models and builders keep taking `MessageHub`, and a Rust consumer does not
substitute its own hub implementation. The Rust extension points for a test or
decorating hub are:

- `MessageHub::record(capacity)`, the bounded recorder of ADR-0141, to observe
  what a view-model publishes;
- `subscribe`, `subscribe_with_completion` and `subscribe_value`, to observe or
  forward messages;
- `batch`, for transactions;
- the `Dispatcher` trait (`langs/rust/src/services.rs`), for delivery
  marshaling.

Decided in the readiness revision of #1845 on 2026-12-03.

## 3. Rationale

- **Cost.** `grep -rnE "pub fn [a-z_]+[^{]*MessageHub" langs/rust/src` prints
  56 public signatures in 17 files on 2026-12-09 (52 at `38e86db7`, when #1845
  was written). A hub type parameter would reach all of them and every
  view-model type. A defaulted type parameter does not guide expression
  inference, so `ComponentVm::new(name)` would need a separate impl block for
  the concrete hub.
- **No `dyn`.** `subscribe<F>` and `batch<F, R>` are generic, so a hub trait
  could not be a trait object without boxed handlers.
- **Little gain.** `Message` is closed, and `Custom` has no payload. A custom
  hub could carry nothing the concrete hub cannot.
- **Uses covered.** The other flavors use a hub interface mostly for recording
  and marshaling test doubles. Rust covers recording with `record` (ADR-0141)
  and marshaling with the `Dispatcher` trait.
- **Precedent.** ADR-0211 §2.2 kept `NotificationVm::with_hub` and
  `ConfirmationVm::with_hub` on the concrete notification hub.

## 4. Consequences

- Texts only: no code, public API, conformance ID or spec version changes.
  `spec/VERSION` stays at 3.30.0.
- Chapter 03 §3, the ADR-0009 divergence catalogue (§2.43) and the Rust parity
  ledger (§12.2.3) name the idiom. `AGENTS.md` and the Rust flavor page list it
  with the other retained Rust idioms.
- The other four flavors are unchanged.
- A later Rust hub trait needs a new ADR that reopens this decision.

## 5. Rejected alternatives

- **Option B: a `MessageHubApi` trait with a defaulted hub type parameter on
  each view-model.** The cost in §3, for no new capability while `Message` is
  closed.
- **A `dyn`-safe trait with boxed handlers.** An allocation per subscription and
  a second subscribe API, for the same limited gain.
- **Leave the difference unrecorded.** Audits cannot tell an idiom from a gap.

## 6. Reopen condition

Reopen with a new ADR if #673 gives `Message` an open payload, or if #367 adds a
cross-flavor testkit whose recording hub needs a Rust substitute.
