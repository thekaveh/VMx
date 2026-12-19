# ADR 0323 — Sender-keyed hub route for the sender-scoped helpers

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 03 §3.7, §7, §8; chapter 12 `HUB-016` and `HUB-017`)
- **Extends:** [ADR-0032](0032-property-value-changed-messages.md),
  [ADR-0095](0095-cross-flavor-subscribe-value.md). Related:
  [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md),
  [ADR-0233](0233-sender-filter-helpers-match-the-canonical-identity.md), #1608,
  #2499.

## 1. Context

The sender-scoped helpers of chapter 03 §7 each subscribe to `Messages` and compare
the sender of each message in their own callback. A `Send` therefore runs one
predicate for every such subscription, whichever sender sent the message, so the cost
of a send grows with the number of subscriptions on the hub. The send cases of
chapter 12 §12.3 (0, 1 and 100 subscribers) filter nothing, so the benchmark suite
did not show the cost.

The maintainer check of 2026-11-15 measured about 40 ns per listener per send in
TypeScript: 37–55 µs per write at 1,000 senders, against 0.49–0.58 µs for a keyed
lookup. The RTS study (#2498) estimates 52–88 ms per tick at 2,000 bound units in
Rust, against a 40 ms budget. Three consumers built their own router instead.

## 2. Decision

Each library `MessageHub` gets a sender-keyed route. For each message, the route
delivers the message only to the keyed subscribers of its sender. Chapter 03 §3.7
states the rules. The flavors choose the internal shape (see the paragraph after the
table). The public entry point of each flavor, and how a custom hub is served, is:

| Flavor     | Public entry point                                                                                                                     | Custom hubs                                                                                                                                                                                                                                  |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| C#         | `MessagesFrom(this IMessageHub hub, object sender)` in `MessageHubExtensions`                                                          | Falls back to filtering `Messages` unless the hub implements the internal `ISenderRoutedMessageHub`, which only `MessageHub` does. `IMessageHub` is unchanged: the library targets `netstandard2.0`, which has no default interface members. |
| Python     | `MessageHub.messages_from(self, sender: object) -> Observable[Message]`; `NullMessageHub.messages_from` returns `rx.empty()`           | `MessageHubProto` is unchanged. The helpers call `messages_from` when the hub has it, and otherwise filter `hub.messages`.                                                                                                                   |
| TypeScript | optional `messagesFrom?(sender: object): Observable<IMessage>` on `IMessageHub`; `NullMessageHub` returns `EMPTY`                      | An optional member breaks no implementer. The helpers use `hub.messagesFrom` when present, and otherwise filter `hub.messages`.                                                                                                              |
| Swift      | `messages(from sender: AnyObject) -> AnyPublisher<any Message, Never>` in an extension of `MessageHubProtocol`                         | The extension uses the route when the hub conforms to the internal `SenderRoutedMessageHub`, which only `MessageHub` does. No protocol requirement is added.                                                                                 |
| Rust       | `MessageHub::subscribe_sender<F>(&self, sender_id: usize, handler: F) -> Subscription`, with `F: Fn(&Message) + Send + Sync + 'static` | Rust has one concrete hub. `NullMessageHub::hub()` is a disposed hub, so it returns an inert subscription, as `subscribe` does.                                                                                                              |

The entry point resolves the canonical ownership identity (chapter 09 §1, ADR-0233)
once, when it is called, and the route compares that identity with the sender of each
message. The sender-scoped helpers subscribe through the route and keep their filters.

The internal shape is the flavor's choice, and the rules are the same in each. C#,
Python and Swift attach one router to the hub's messages while the route has entries,
and detach it when the last entry is removed. C# and Python also gate each keyed
subscriber by the delivery it joined in. TypeScript and Rust hold no router: the hub's
delivery takes a snapshot of the sender's keyed subscribers, and TypeScript delivers
them before the `messages` stream. In every flavor a subscriber added during a delivery
does not receive that message (§3.7 rule 4), and HUB-016 pins it.

The route changes no existing contract. Chapter 03 §3.6 already leaves the order of
the subscribers of one delivery open, so the place of the route in that order is not
normative (§3.7 rule 3). A custom hub keeps its released contract: each entry point is
an extension method or an optional member, and a helper filters `Messages` when the
route is absent.

## 3. Consequences

- A `Send` costs one keyed lookup per message, whatever the number of sender-scoped
  subscriptions of other senders.
- A router flavor (C#, Python, Swift) holds one hub subscription while the route has
  entries, and detaches it when the last entry is removed (§3.7 rule 5). A lookup
  flavor (TypeScript, Rust) holds no extra subscription.
- No hub interface gains a required member, so no released custom hub breaks.
- The helpers keep their identity resolution and filters. VM activation that
  #2132–#2135 add to the helpers stays in the helpers.
- The case `hub.filtered/senders=1000` in chapter 12 §12.3 measures the change in each
  harness (§5).

## 4. Rejected alternatives

- **No change.** The growth is linear and measured, and three consumers rebuilt the
  route.
- **A required member** on `IMessageHub`, `MessageHubProto` or `MessageHubProtocol`.
  It breaks released custom hubs.
- **A fixed order** that puts keyed subscribers before unkeyed ones. It makes the
  route's place normative.
- **Moving `useVm` here.** #2171 owns `useVm`.

## 5. Measurements

Each harness ran `hub.filtered/senders=1000` once before the route (the helpers filter
`Messages`) and once after it (the helpers use the route), on one machine with the
same harness source on both trees, using `--only hub.filtered`. Medians are ns per
operation; `rel_mad` is the relative median absolute deviation of the samples. The
runs did not include a `hub.send` case, so no ratio to it is recorded. The routed
median is lower than the pre-route median in every harness.

| Flavor     | Run    | Median       | `rel_mad` |
| ---------- | ------ | ------------ | --------- |
| Python     | before | 148,217.8 ns | 0.9%      |
| Python     | after  | 2,252.8 ns   | 0.9%      |
| TypeScript | before | 32,471.9 ns  | 1.1%      |
| TypeScript | after  | 640.5 ns     | 2.9%      |
| Rust       | before | 2,422.0 ns   | 1.3%      |
| Rust       | after  | 106.8 ns     | 0.5%      |
| C#         | before | 7,312.5 ns   | 0.3%      |
| C#         | after  | 297.6 ns     | 1.5%      |
| Swift      | before | 191,394.2 ns | 1.7%      |
| Swift      | after  | 509.0 ns     | 3.5%      |

Rust's timed loop includes setup and teardown, so its routed figure is conservative.
C# ran on the .NET 10 runtime with `DOTNET_ROLL_FORWARD=Major`, because its target is
net8.0. Each tree ran once, and other processes were busy during some runs.
