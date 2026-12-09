# ADR 0309 — `ChangeSet<TKey>` coalesces keyed change marks until the host takes them

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 21 §8 and §10; chapter 12 `COL-088`..`COL-092`)
- **Related:** [ADR-0082](0082-message-hub-transactions.md),
  [ADR-0098](0098-dynamic-aggregate-change-stream.md),
  [ADR-0219](0219-scheduler-contract-delayed-task-and-rust-timers.md), #1658, #79,
  #2498.

## 1. Context

VMx has no helper that turns many changes into one host action, such as one
redraw. Hosts hand-write a dirty flag, and the sites that do so disagree on what
happens to a change made during the flush.

- The "Coalescing Host Refresh" recipe in the services messaging docs
  (`docs/content/primitives/services-messages-dispatching.md`) clears its flag in
  `finally`, after the listeners run. A change made during the refresh sees the
  flag still set, so the recipe loses it.
- The React store clears its flag first, so a change made during the refresh is
  kept. It bumps a snapshot for each change.
- Two aws-tui widgets hand-write the same flag.

The message hub delivers every message, and `hub.batch(...)` defers delivery but
never merges it (chapter 03 §3.3). A real-time strategy study (2026-12-03, 2,000
units, Rust) needs added and removed marks, coalesced across ticks and independent
of any one hub. Per-change messages cost 0.23 ms per tick there, and one set taken
per tick costs 0.015 ms. Per-change messages also reach the 10,000-message
development drain bound (chapter 03 §3.3, ADR-0268).

## 2. Decision

Decided in the readiness revision of 2026-12-03; the owner confirms or changes it
in the ADR review. Chapter 21 §10 adds `ChangeSet<TKey>`, a standalone helper in
all five flavors.

1. `MarkAdded`, `MarkChanged` and `MarkRemoved` record a keyed mark. Marks of one
   key coalesce by the table in §10.1, so each key holds at most one pending
   kind. A key keeps its position when its kind changes.
1. `Take()` returns the pending `Added`, `Changed` and `Removed` lists, each in the
   set's order, and leaves the set empty. A mark made after `Take` returns belongs
   to the next take, so a change made during a flush is never lost.
1. `Pending` is a hot stream. It emits when a mark makes an empty set non-empty.
   The host chooses the flush (§10.3, §10.5). A user interface schedules one flush
   per emission with `DelayedTask` (chapter 11 §6.3).
1. `Dispose` clears the pending changes and completes `Pending`. After disposal, a
   mark does nothing and `Take` returns three empty lists (§10.4).
1. The set publishes nothing on a hub, observes no source, and keeps no values or
   history. The hub stays lossless (chapter 03 §3.3, ADR-0082).

Each flavor spells the members in its idiom (ADR-0006):

- C#: `ChangeSet<TKey>` with `MarkAdded`, `MarkChanged`, `MarkRemoved`, `Count`,
  `IsEmpty`, `Pending` (`IObservable<Unit>`), `Take()` and `Dispose()`; and
  `ChangeSetDiff<TKey>` with `Added`, `Changed` and `Removed`.
- Python: `ChangeSet[K]` with `mark_added`, `mark_changed`, `mark_removed`,
  `count`, `is_empty`, `pending`, `take()` and `dispose()`; and a frozen dataclass
  `ChangeSetDiff[K]` with `added`, `changed` and `removed` tuples.
- TypeScript: `ChangeSet<TKey>` with `markAdded`, `markChanged`, `markRemoved`,
  `count`, `isEmpty`, `pending`, `take()` and `dispose()`; and `ChangeSetDiff<TKey>`
  with `added`, `changed` and `removed` arrays.
- Swift: `ChangeSet<Key: Hashable>` with `markAdded`, `markChanged`, `markRemoved`,
  `count`, `isEmpty`, `pending: AnyPublisher<Void, Never>`, `take()` and
  `dispose()`; and an `Equatable` struct `ChangeSetDiff<Key>`.
- Rust: `ChangeSet<K>` with `new()`, `mark_added`, `mark_changed`, `mark_removed`,
  `count()`, `is_empty()`, `pending() -> ValueStream<()>`, `take()` and
  `dispose()`, each taking `&self`; and `ChangeSetDiff<K>` with public `added`,
  `changed` and `removed` vectors.

## 3. Consequences

- The change is additive. No existing member, hub message or conformance ID
  changes, and the hub is unchanged.
- The rules are normative, and five IDs, `COL-088`..`COL-092`, state them. Every
  catalog-complete flavor tests them.
- A mark is explicit, carries no value and keeps no history. The set covers only
  what the host marks, which answers the reasons that closed #79.
- The services docs recipe moves onto the set in a follow-up (#1658, sub-issue 1).
  The React store keeps its flag, because it needs no keys.

## 4. Rejected alternatives

- **A latest-value sampler.** The host reads current values at take time. A stored
  copy would add a staleness rule.
- **A `FramePulse` type.** `DelayedTask` (chapter 11 §6.3) is the pulse.
- **Bit flags per mark.** The earlier sketch encoded each mark as bits. No consumer
  needs more than three kinds.
- **A merging hub option.** It breaks chapter 03 §3.3 and ADR-0082.
- **A recipe only.** The sites already diverge on the late-change rule, so a recipe
  would leave the divergence in place.
