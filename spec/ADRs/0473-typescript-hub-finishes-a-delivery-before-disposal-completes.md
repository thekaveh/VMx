# ADR 0473 — The TypeScript hub delivers the current message before a disposal completes the stream

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 03 §3.8 and §8; chapter 12 `HUB-018`)
- **Amends:** [ADR-0466](0466-hub-and-async-command-disposal-rules.md) (Decision rule 4). Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0310](0310-late-subscription-after-dispose-completes.md),
  [ADR-0323](0323-sender-keyed-hub-route.md), #1756, #3153.

## 1. Context

When a subscriber disposed the hub while it received a message, TypeScript completed the
stream inside `dispose()`. An rxjs `Subject` stops its subscribers when it completes, so the
subscribers that had not received the message got completion and not the message. The keyed
subscribers of [chapter 03 §3.7](../03-messages.md) never got it, because `dispose()` also
cleared their entries. C#, Python, Swift and Rust delivered the current message to every
subscriber first. ADR-0466 recorded the difference and left the change to its own issue.

## 2. Decision

1. When a subscriber disposes the hub during a delivery, every flavor delivers the current
   message to the remaining `Messages` and keyed subscribers, and then completes the stream.
1. `dispose()` still drops the queued messages at once, and a later `send` reaches nobody.
1. In TypeScript, the running drain completes the stream when `dispose()` is called inside a
   delivery. A disposal outside a delivery, also inside a batch body, completes the stream
   before it returns.
1. `HUB-018` tests the rule in every flavor. ADR-0009 no longer lists the difference.

## 3. Consequences

- In TypeScript, a `dispose()` call inside a delivery returns before the stream completes.
  Code that relied on the completion before that return now sees it after the delivery.
- A `messages` subscription made after such a call receives its completion when the delivery
  ends. It receives no message, as ADR-0310 requires.
- C#, Python, Swift and Rust change no library code.

## 4. Rejected alternatives

- **Keep the recorded difference.** One flavor would then lose a message that the other four
  deliver, for no gain.
