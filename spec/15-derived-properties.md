# 15 — Derived properties

A **derived property** is a read-only-or-read-write value computed from one
or more source observables via a pure transform function. It recomputes when
any source emits a new value, publishes its own change notifications, and is
disposable.

Derived properties are the modern equivalent of the 2012 VMx
`TransformationProperty<S,P,V>` (which hard-capped at 5 sources). Per
ADR-0011, the contract supports **N sources** (with N ≥ 5 required of
every flavor).

## 1. Shape

```
DerivedProperty<TValue>:
    Value : TValue                              # current value; raises before the first value (§2.1)
    ValueChanged : Observable<TValue>           # emits each later distinct value; never the first value
    Values : Observable<TValue>                 # replays the current value, then emits each later one (§4.3)

    CanSet(value: TValue) : bool                # validator; false without a validator or after Dispose
    SetValue(value: TValue) : void              # raises if CanSet returns false; else calls the write-back, if any (§5)

    Dispose() : void                            # tear down source subscriptions
```

`Value` is recomputed whenever any source emits. The recomputed value is
emitted on `ValueChanged` **only if** it differs (by `==` semantics per
language) from the previous value (distinct-until-changed).

## 2. Construction

A derived property is built from:

- **Sources** — one or more `Observable<TSrc>` instances. The number of
  sources is unbounded in the spec; every flavor MUST support ≥5.
- **Transform** — a pure function `(s1, s2, …, sN) -> TValue` that produces
  the derived value from the latest values of the sources.
- **(Optional) Validator** — a `Func<TValue, bool>` that gates `SetValue`. If
  omitted, the property is read-only and `CanSet` returns false for all
  inputs.
- **(Optional) Write-back action** — an `Action<TValue>` invoked by
  `SetValue` after the validator passes. Use this to propagate the value
  back to the originating source(s) (e.g., set a model field).

A factory per flavor provides the canonical build entry point. The factory
takes a sequence of sources and a transform; validator and write-back are
passed as additional factory arguments (optional `canSet` / `setAction`
parameters in C# / Python, an options-bag field in TS, and the optional
`canSet:` / `setAction:` arguments in Swift). Rust supplies them through the
separate `with_write_back` and `from_sources_with_write_back` constructors.

### 2.1 Value before the first value

C#, Python, TypeScript and Swift join the sources with `combineLatest`, which
computes nothing until every source has emitted at least once. Until then the
property has no value (ADR-0272, `DPROP-014`):

- A read of `Value` raises: `InvalidOperationException` in C#, `RuntimeError`
  in Python, `Error` in TypeScript and `DerivedPropertyError.noValueYet` in
  Swift.
- The first computed value is stored without a `ValueChanged` emission, also
  when it arrives after a subscriber attached. `ValueChanged` emits only the
  later distinct values (§6, `DPROP-009`).

A Rust property always has a value. `DerivedProperty::new` and
`with_write_back` take it as an argument, and the `from_*` constructors compute
it from the current values of their sources (each a `ValueStream` or a
`ReadOnlyValueStream`, ADR-0399).

An empty source list is an error. C# raises `ArgumentException`, Python
`ValueError` and TypeScript `Error`. Swift `fromSources` traps, and
`fromSourcesResult` returns `.failure(.noSources)` (ADR-0009 §2.34). Rust
`from_sources` panics.

## 3. Source semantics

Sources are plain `Observable<T>` instances. A common pattern is to derive a
source from the message hub with the value helper of chapter 03 §7.1:

```
source = PropertyValueChangedMessagesFor(hub, sourceVm, "ModelField")
```

A Rust source is a `ValueStream` or a `ReadOnlyValueStream` (ADR-0399);
chapter 03 §7.1 names the Rust alternatives.

The spec does not prescribe how sources are created; it only requires that
the transform receive each source's most recent value at the moment any
source emits.

## 4. Lifecycle

A derived property holds one or more subscriptions to its sources. These
remain active until `Dispose()` is called. The owning VM disposes it by the
rule of chapter 02 §2.2 and §2.3 (ADR-0272):

- A property that lives as long as its VM is registered with the
  owned-resource helper (`Own` in C#, `_own` in Python, `own` in TypeScript,
  Swift and Rust). The helper disposes it when the VM disposes, not when it
  destructs.
- A property that the VM creates in its construct hook (`OnConstruct`,
  `_on_construct`, `_onConstruct`, or the closure given to Rust
  `on_construct`) is disposed in the matching destruct hook.

When `Dispose()` is called:

- All source subscriptions are unsubscribed.
- `ValueChanged` completes, and then `Values` (§4.3).
- Subsequent reads of `Value` return the last-computed value, or
  raise the §2.1 no-value error when no value was computed.
- `CanSet` returns false for every value, so `SetValue` raises the §5 rejection
  error (Rust `set_value` returns `VmxError::InvalidArgument`).

### 4.1 Failing `ValueChanged` subscribers

`ValueChanged` follows chapter 03 §3.6 (ADR-0191). The property stores the new
`Value` before it delivers the change. A failing subscriber does not stop the
delivery to the other subscribers and detaches neither itself nor the
property's own source subscription. The next distinct source value therefore
updates `Value` and reaches every subscriber. Delivery is stream-fed, so the
failure never reaches the code that made the source emit. Swift `ValueChanged`
has the failure type `Never`, and its subscribers cannot fail.

A failing transform or source follows §4.2.

### 4.2 Failing transform or source (ADR-0358)

A transform that fails (throws, raises or panics) stops that recompute only. `Value`
keeps its current value and instance, `ValueChanged` publishes nothing, and the property
stays subscribed to its sources, so the next source value recomputes as usual. The failure
takes the stream-fed route of chapter 03 §3.6: it never reaches the code that made the
source emit. C# discards it, Python logs it, TypeScript reports it through rxjs
`config.onUnhandledError`, and Rust catches the panic.

When the first computation fails, the property has no value, as before its sources emit.
The next computation that succeeds stores the first value without a `ValueChanged`
emission (`DPROP-009`). A Rust factory computes the first value inside the call, so a
panic there reaches the caller and no property is created.

A failing source ends that source, and in a property with several sources it ends every
later recompute. The property keeps its last value, the failure takes the same route, and
`ValueChanged` stays open until `Dispose()`. A source that completes changes nothing.
Swift sources have the failure type `Never` and Swift transforms cannot throw; a Rust
`ValueStream` carries no error.

### 4.3 The `Values` stream (ADR-0450)

`Values` lets a consumer follow the property with one subscription. It is named
`values` in Python, TypeScript and Swift, and `values()` in Rust.

1. **Replay.** A new subscriber receives the current value during the subscribe call, when
   the property has one. It then receives each value that the property stores later. That
   includes the first value, which `ValueChanged` does not emit (`DPROP-009`).
1. **Order in one recompute.** The property stores `Value`, delivers `ValueChanged`, and then
   delivers `Values`.
1. **Order for one subscriber.** A subscriber receives the stored values one at a time, in the
   order in which the property stored them, and each value once. When a subscriber of either
   stream changes a source during a delivery, the new value follows the one that is being
   delivered. So a subscriber never receives an older value last, and a subscription made
   during a delivery starts with the current `Value`. The rule holds for `ValueChanged` too:
   a change that a `ValueChanged` subscriber causes during a delivery waits until the change
   being delivered has reached every subscriber (ADR-0509).
1. **Failures.** A failing `Values` subscriber follows §4.1. A failing or completing source
   leaves `Values` open (§4.2).
1. **Sources.** `Values` adds no subscription to a source.
1. **Disposal.** `Dispose()` delivers the values that are already stored and then completes
   each subscriber once. The stream then holds no value, and a later subscription receives
   completion only (chapter 01 §4). A `Dispose()` inside a `ValueChanged` delivery drops the
   changes that wait and completes `ValueChanged` once; Rust keeps the order of its streams
   (ADR-0509 §2).

A Rust property always has a value, so each subscriber receives one at once. The Rust
`values()` and `value_changes()` share one stream. ADR-0009 §2.49 describes it and its
differences.

## 5. Write-back

`SetValue(v)`:

1. Calls `CanSet(v)`. If false, raises the idiomatic rejection
   (`InvalidOperationException` in C#, `ValueError` in Python, `Error` in
   TypeScript, `DerivedPropertyError.cannotSet` in Swift, or
   `VmxError::InvalidArgument` in Rust).
1. Otherwise, invokes the write-back action with `v`, if one is configured.

The write-back action is responsible for propagating `v` to the source(s).
The next emission from that source flows through the transform and updates
`Value`. The derived property does NOT short-circuit the source path.

Each configuration has this outcome (ADR-0272):

| Validator | Write-back | `SetValue(v)`                                                         |
| --------- | ---------- | --------------------------------------------------------------------- |
| yes       | yes        | Validates, then calls the write-back with `v`.                        |
| yes       | no         | Validates: raises when the validator refuses, otherwise does nothing. |
| no        | yes        | `CanSet` is false, so `SetValue` raises.                              |
| no        | no         | Read-only (`DPROP-006`): `SetValue` raises.                           |

Rust builds only the first and last forms: `with_write_back` and
`from_sources_with_write_back` take both parts.

## 6. Distinct-until-changed

Emission on `ValueChanged` is gated by equality. The exact semantics:

- C#: `EqualityComparer<TValue>.Default.Equals(prev, next)`
- Python: `prev == next` (built-in equality)
- TypeScript: `Object.is(prev, next)` (matches `distinctUntilChanged` default)
- Swift: the `valueEquals` closure; the `fromSources` factories supply `==`
  (`TValue: Equatable`)
- Rust: `PartialEq` (`prev == next`)

If equal, no `ValueChanged` emission is published and `Value` retains its
current instance (an equal-valued recompute is a no-op — the prior instance is
kept, not replaced). The semantics match the existing `PROP-002` rule for VM
properties, where setting a property to an equal value is likewise a no-op.

No factory takes a comparer (ADR-0358). To compare by another relation, drop equal values
before the factory with the reactive library's distinct-until-changed and a comparer (C#
`DistinctUntilChanged(comparer)`, Python `ops.distinct_until_changed(comparer=...)`,
TypeScript `distinctUntilChanged(comparator)`, Swift `removeDuplicates(by:)`), and pass
that stream to a one-source factory with an identity transform. The property never sees a
value that the comparer drops. In Rust, give the value type its own `PartialEq`. The
comparer must be a stable equivalence relation.

| Case                        | C#          | Python         | TypeScript          | Swift            | Rust             |
| --------------------------- | ----------- | -------------- | ------------------- | ---------------- | ---------------- |
| `NaN` after `NaN`           | no          | emits          | no                  | emits            | emits            |
| `-0` after `0`              | no          | no             | emits               | no               | no               |
| new instance equal by value | no (record) | no (dataclass) | emits (`Object.is`) | no (`Equatable`) | no (`PartialEq`) |

## 7. Fixture

`fixtures/derived-properties.json` encodes scenarios the `DPROP-NNN` tests
load. Each scenario has:

- `sources_initial`: an ordered list holding the initial value of each source.
- `transform`: a symbolic name resolved by the test runner (e.g., `"sum"`,
  `"concat"`).
- `mutations`: ordered `(source_index, new_value)` events.
- `expected_values`: the expected `Value` readings — one for the initial
  state, then one after each mutation (see DPROP-012).
- `expected_emissions`: the values published on `ValueChanged` after
  construction, in order (see DPROP-012). An equal recompute publishes
  nothing, so it adds no entry. At least one scenario contains a mutation
  whose recompute equals the previous value, so a `DerivedProperty` that
  omits the §6 gate fails DPROP-012.

## 8. Recipe: avoiding double-subscription on lazy initialization

A common pattern in pre-Rx ViewModel code is to manage a per-property `IDisposable`
token (an "initialization token") that is set on first access and disposed on
reinitialization. This pattern is **unnecessary** when using `DerivedProperty`.

`DerivedProperty` subscribes to its source observables **once**, in its constructor,
regardless of how many consumers later subscribe to `ValueChanged`. Internally it
routes source emissions through a single `Subject<TValue>` (or per-flavor equivalent)
that acts as a shared multicast channel — multiple subscribers to `ValueChanged` share
that one source subscription rather than creating independent ones.

If you find yourself wanting an init-token pattern:

- Use a `DerivedProperty<T>` instead. It memoizes the source subscription and shares
  value emissions across all consumers via its internal subject.
- Dispose the `DerivedProperty` as §4 states; its source subscriptions are released with it.

An `InitializationTokens` dictionary of such tokens is therefore unnecessary; replace it with `DerivedProperty` (the single-source-subscription / shared-multicast design that supersedes it is specified in [ADR-0011](ADRs/0011-derived-properties.md)).

## 9. Conformance

Chapter 12 §17 holds the `DPROP` IDs, and §30 holds the `DISP` IDs. The table
maps each ID to the rules of this chapter, and chapter 12 states the behavior
of each ID.

| IDs                      | Rules                                                                      |
| ------------------------ | -------------------------------------------------------------------------- |
| `DPROP-001`              | §2 construction                                                            |
| `DPROP-002`..`DPROP-005` | §1 shape, §3 source semantics                                              |
| `DPROP-006`..`DPROP-008` | §5 write-back                                                              |
| `DPROP-009`, `DPROP-010` | §6 distinct-until-changed (ADR-0009 row "`DerivedProperty` distinct-emit") |
| `DPROP-011`              | §4 lifecycle                                                               |
| `DPROP-012`              | §7 fixture                                                                 |
| `DPROP-013`              | §4.1 failing `ValueChanged` subscribers                                    |
| `DPROP-014`              | §2.1 value before the first value                                          |
| `DPROP-015`              | §4.2 failing transform                                                     |
| `DPROP-016`              | §4.2 failing or completing source                                          |
| `DPROP-017`              | §6 equality                                                                |
| `DPROP-018`..`DPROP-020` | §4.3 the `Values` stream                                                   |
| `DPROP-021`              | §4.3 order of `ValueChanged` (ADR-0509)                                    |
| `DISP-005`               | §4 repeated disposal                                                       |
