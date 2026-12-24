# ADR 0450 — `DerivedProperty` gains `Values`, a stream that replays the current value

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 15 §1, §4 and §4.3; chapter 03 §3.6; `DPROP-018` to
  `DPROP-020`)
- **Extends:** [ADR-0011](0011-derived-properties.md). Related:
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0191](0191-subscriber-failures-do-not-stop-delivery-or-detach.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md),
  [ADR-0310](0310-late-subscription-after-dispose-completes.md), #364, #323.

## 1. Context

A `DerivedProperty` stores its first value without a `ValueChanged` emission (`DPROP-009`).
Before that value arrives, a read of `Value` raises in C#, Python, TypeScript and Swift
(`DPROP-014`). A binding that reads `Value` and then subscribes to `ValueChanged` therefore
misses a first value that arrives later. Three Python example adapters documented this gap,
and the React hook uses an internal signal of the library to close it.

A first implementation used the replay subject of each reactive library. It failed when a
subscriber changed a source during a delivery. The next table shows a property whose value goes
from 1 to 2, where the first subscriber that receives 2 makes the source emit 3.

| Delivery order                | Library                          | Failure                                                                  |
| ----------------------------- | -------------------------------- | ------------------------------------------------------------------------ |
| `ValueChanged`, then `Values` | System.Reactive, reactivex, rxjs | A `Values` subscriber receives 3 and then 2, although `Value` is 3.      |
| `ValueChanged`, then `Values` | System.Reactive, reactivex, rxjs | A `Values` subscription made in a `ValueChanged` callback starts with 1. |
| `Values`, then `ValueChanged` | System.Reactive, reactivex, rxjs | A `ValueChanged` subscriber receives 3 and then 2.                       |
| `Values`, then `ValueChanged` | rxjs                             | The second `Values` subscriber receives 3 and then 2.                    |

A view that shows the last value it received then shows an old value.

## 2. Decision

1. `DerivedProperty` gains `Values` in all five flavors, with the rules of chapter 15 §4.3. It
   replays the current value to each new subscriber and then delivers each value that the
   property stores, the first value included. `ValueChanged` does not change.
1. A recompute puts the new value into a queue for each `Values` subscriber when it stores
   `Value`. It then delivers `ValueChanged`, and then empties the queues. One call at a time
   empties a queue. A subscriber therefore receives the values in the order in which the
   property stored them, also when a subscriber changes a source during a delivery.
1. `Values` completes at disposal, after it has delivered the stored values. A later
   subscription receives completion only (ADR-0310). The stream then no longer holds a value.
1. `Values` subscribers follow the failure rules of chapter 03 §3.6. In Python the log channel
   is `DerivedProperty.values`.
1. In Rust, `values()` and `value_changes()` are two views of one stream, and the stream
   delivers each value to the `value_changes()` subscribers first. ADR-0009 §2.49 records the
   differences that follow.
1. Chapter 15 §4 now also states that a read of `Value` after disposal raises the no-value error
   when the property never had a value.
1. The Python examples bind to `values`. The React hook keeps its internal signal, because it
   supports versions of `@thekaveh/vmx` that have no `values`.

## 3. Consequences

- One subscription closes the gap for a widget binding, for a derived property over another
  one, and for a TypeScript binding without React.
- `Value`, `ValueChanged` and the native node of `Value` (ADR-0234) behave as before. The node
  is committed before either stream delivers.
- C#, Python, TypeScript and Swift each gain one internal stream class. Rust changes the
  subscribe path of its value stream.
- In Swift, `values` respects the demand of a Combine subscriber. A subscriber that has not
  asked for more values keeps only the newest one, as with `CurrentValueSubject`.

## 4. Rejected alternatives

- **The replay subject of each library.** It cannot store a value without delivering it, so
  §1 applies to it in either order.
- **Deliver only the current value to each subscriber.** This needs no queue, but a subscriber
  can then miss a value that `ValueChanged` delivers.
- **Make `ValueChanged` replay or emit the first value.** This breaks `DPROP-009` and each
  consumer that counts emissions.
- **A `ReadValue` call or an adapter type.** A read followed by a subscription can miss a value
  between the two calls.
- **`toDerivedProperty()` on streams.** A one-source factory over `Values` already gives a
  derived property that has a value at once.
- **Replay the last value after disposal.** ADR-0310 gives completion only.
