# ADR 0304 — `ObservableList<T>` gains one any-change stream under the collection-changed name of its sibling types

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 21 §3 and §8; chapter 12 `COL-082` and `COL-083`)
- **Extends:** [ADR-0026](0026-granular-observable-list.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0220](0220-failing-subscriber-skips-no-later-collection-notification.md), #1632.

## 1. Context

`ObservableList<T>` reports its changes on four granular streams: `ItemAdded`,
`ItemRemoved`, `ItemReplaced` and `Reset` (chapter 21 §3.1). A subscriber that
needs only "the list changed" must subscribe to all four. A `Count` subscriber
is not enough: a replace and a same-length `ReplaceAll` change no count, so they
send no `Count` notification. VMx's own pagers, React hook and Textual guide
each merge the four streams by hand, and a missed stream fails silently (#1071
fixed one such miss).

The sibling container types already expose one stream for this concept under a
collection-changed name. The list does not. A consumer that needs a
payload-free "something changed" signal has built a private hub per list as a
workaround.

The decision was taken in the readiness revision of #1632 on 2026-12-03.

## 2. Decision

`ObservableList<T>` gains one any-change stream. Each flavor names it with the
collection-changed name that its sibling types already use:

| Flavor     | Member                                                                      | Payload                                                                                                 |
| ---------- | --------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| C#         | the existing `CollectionChanged` event (no new member)                      | the platform `NotifyCollectionChangedEventArgs`, unchanged                                              |
| Python     | `on_collection_changed -> rx.Observable[CollectionChangedEvent]`            | always `CollectionChangedEvent("reset")` (no items, indexes `-1`)                                       |
| TypeScript | `get collectionChanged(): Observable<CollectionChangedEvent>`               | always `makeCollectionChangedEvent("reset")`                                                            |
| Swift      | `public var collectionChanged: AnyPublisher<CollectionChangedEvent, Never>` | always `CollectionChangedEvent(action: .reset, newItems: [], oldItems: [], newIndex: -1, oldIndex: -1)` |
| Rust       | `pub fn collection_changed(&self) -> MessageHub`                            | the existing local `CollectionChangedMessage` stream (`local_changes()`)                                |

The rules are the same in all five flavors:

1. **Once per effective change.** The stream fires once for each effective
   change: an `Add`, an `Insert`, a `Remove`, a `Replace`, an effective `Clear`
   and an effective whole-list replacement (chapter 21 §3.6). Nothing else
   fires it.
1. **Position.** It fires after the change's granular event and before its
   `Count` notification. This is today's C# order (`Notify`) and today's Rust
   order (`publish_messages`: local stream, shared hub, then `Count`).
1. **Batch.** Inside a batch scope it is suppressed, like the granular events.
   The outermost batch exit that mutated the list fires it once, with the
   batch-exit `Reset`, after that `Reset` and before any `Count` notification.
1. **No-op.** A call that changes nothing fires nothing. Two examples are a
   `Clear` of an empty list and an empty `ReplaceAll` on an empty list.
1. **Failing subscriber.** The chapter 21 §3.3 rule applies (ADR-0220): a
   failure skips no later step.
1. **Facade.** `ReadOnlyObservableList` forwards the stream of its source.

The contract that all five flavors share is the emission count and order of
rules 1 to 5. The payloads differ. Python, TypeScript and Swift reuse the
`CollectionChangedEvent` type of their `CompositeVM` and `GroupVM`, so one
member name and one type serve lists, containers and, after #1629, filtered
views. Those three always send the `reset` action, so a subscriber re-reads the
list. C# and Rust keep the payloads they already send. A portable subscriber
re-reads the list and does not depend on those payloads.

## 3. Why

- **The name already exists for this concept.** Python and TypeScript
  `CompositeVM`, `GroupVM` and `TokenPagedComposition` expose
  `on_collection_changed` and `collectionChanged`. Swift `CompositeVM`,
  `GroupVM` and `TokenPagedComposition` expose `collectionChanged`. Six Rust
  types expose `collection_changed() -> MessageHub`. The pagers already look
  for these names.
- **C# needs no member.** `CollectionChanged` already fires once per change,
  including the batch-exit `Reset`, between the granular event and `Count`
  (`ObservableList.cs`, `Notify`).
- **Rust needs only an accessor.** Rust already sends one local
  `CollectionChangedMessage` per change. The accessor is missing, because
  `local_changes()` is `pub(crate)`. As a `MessageHub` the stream goes straight
  into `RelayCommandBuilder::trigger`, so a consumer no longer needs a private
  hub per list.
- **A typed payload cannot hold rule 1 in Python and TypeScript.** Their
  `CollectionChangedEvent` has the actions `add`, `remove`, `move` and `reset`
  and no replace action, so a replace would need two events. A typed payload
  would also reopen ADR-0026's choice of typed granular streams.

## 4. Rejected alternatives

- **One stream of typed changes.** It reopens ADR-0026 and cannot hold rule 1
  in Python and TypeScript.
- **A new name, `changed` or `on_changed`.** It adds a third name for a concept
  that already has one. The Rust `changed()` of `FilteredCompositeVm` is a
  `ValueStream<()>`, a different type, so the name would also collide in
  meaning.
- **A new C# member.** It would duplicate `CollectionChanged`.
- **Anything new on the message hub.** Rust `with_hub` already publishes each
  change, and the other flavors' lists have no hub (ADR-0009 §2.32).

## 5. Consequences

- The public surface grows by one member in Python, TypeScript, Swift and Rust.
  C# adds none.
- The pagers subscribe to the new stream when their source has it, and loop
  over the four granular names only otherwise. One mutation therefore
  re-clamps the page once.
- The React hook subscribes once, to `collectionChanged`. Its
  `@thekaveh/vmx` peer floor moves from `^3.30.0` to `^3.31.0`, the TypeScript
  release that ships the member.
- If the read-only stream type of #1846 lands before the Rust member, the
  member returns that type instead of `MessageHub`.
- ADR-0009 §2.32 names the Rust accessor in its Hub bullet, in the pull request
  that implements this ADR.

## 6. Relations

- **ADR-0026.** This ADR extends it. The granular streams and their payloads do
  not change.
- **ADR-0220.** Rule 5 applies its failing-subscriber rule to the new stream.
- **ADR-0006 and ADR-0009.** The names follow ADR-0006. The Rust accessor is
  recorded in ADR-0009 §2.32.
