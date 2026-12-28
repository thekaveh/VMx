# 22 — `DiscriminatorVM<TKey>`

A small **single-active-key coordinator**. Use it when a VM needs one source of
truth for an active slot, pane, route, mode, or focus target.

## 1. Overview

`DiscriminatorVM<TKey>` owns one `ActiveKey` and emits changes when that key
changes. It is intentionally generic over the key type: strings, enums, and small
domain value objects are all valid as long as the flavor can compare them for
equality.

The primitive also includes modal precedence helpers. Opening a modal pushes the
current active key and activates the modal key; closing restores the prior key in
last-in-first-out order. An ordinary non-modal active-key transition abandons
all saved modal history. [ADR-0075](ADRs/0075-discriminator-vm.md) defines the
type, and [ADR-0128](ADRs/0128-release-discriminator-modal-history.md) adds the
release of modal history.

## 2. Shape

```
DiscriminatorVM<TKey>:
    ActiveKey     : TKey
    ActiveChanged : observable<TKey>
    ModalDepth    : integer

    IsActive(key: TKey) -> bool
    SetActiveKey(key: TKey) -> void
    ModalOpen(modalKey: TKey) -> void
    ModalClose() -> void
    ClearModals() -> void
    Dispose() -> void
```

Per-flavor names follow ADR-0006 (`active_key` / `activeKey`,
`set_active_key` / `setActiveKey`, etc.).

In Rust, `active_changed()` returns a `MessageStream` whose messages carry no
key. Rust consumers that need the new key subscribe to `active_key_changes()`,
a typed `ReadOnlyValueStream<K>`.

`ActiveChanged` does not replay the current key to a new subscriber; a
subscriber receives only later changes. In Rust, this holds for
`active_key_changes()`.

## 3. Semantics

- Construction sets the initial active key.
- `SetActiveKey` is a non-modal transition. It releases every saved modal frame
  before comparing keys.
- Setting the same key emits nothing but still releases modal history.
- Setting a different key updates `ActiveKey`, emits the new key, and leaves
  `ModalDepth == 0`.
- `ModalOpen(modalKey)` remembers the previous active key and activates
  `modalKey`; `ModalDepth` increases by one. It emits `modalKey` on
  `ActiveChanged` when `modalKey` differs from the previous key; opening the
  key that is already active saves a frame and emits nothing.
- `ModalClose()` restores the most recently saved key. Calling it with no open
  modal is a no-op; a successful close decreases `ModalDepth` by one. It emits
  the restored key when that key differs from the active key; a close that
  restores the active key emits nothing.
- Nested modal opens restore in LIFO order.
- `ClearModals()` releases every saved frame without changing `ActiveKey` or
  emitting through `ActiveChanged`.
- `Dispose()` releases saved frames, completes the change stream, and makes
  later mutations no-ops.
- An `ActiveChanged` subscriber may change the key while it receives a key. The new key is
  `ActiveKey` at once, and its emission waits until the key in progress has reached every
  subscriber, so every subscriber receives the keys in order (ADR-0509).
- A `Dispose()` inside such a delivery completes the change stream once and drops the key
  that waits. Rust keeps the order of its stream: a waiting key reaches the later
  subscribers before the completion (ADR-0509 §2).

This primitive does not own child VMs or routes. Consumers can store route
tables externally and ask `IsActive(routeKey)` when projecting behavior.

## 4. Conformance

Chapter 12 §28 holds the `DISC` IDs. The table maps each ID to the rules of
this chapter, and chapter 12 states the behavior of each ID.

| IDs                    | Rules                                         |
| ---------------------- | --------------------------------------------- |
| `DISC-001`..`DISC-009` | §3 semantics                                  |
| `DISC-010`             | §2 no replay, §3 modal emissions and disposal |
| `DISC-011`             | §3 order of a nested key change (ADR-0509)    |

Repeated disposal follows the invariant in chapter 01 §4: the change stream
completes at most once, and later mutations remain no-ops.
