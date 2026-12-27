# ADR 0399 — Rust private change channels return subscribe-only handles

- **Status:** Accepted (clarified by ADR-0483)
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (Rust mapping; no normative change)
- **Clarifies:** [ADR-0141](0141-rust-opt-in-bounded-hub-recorder.md)
- **Related:** [ADR-0103](0103-rust-owned-hot-stream-facade.md),
  [ADR-0137](0137-rust-typed-command-error-stream.md), #1846.

## 1. Context

A private change channel is a hub or typed stream that a type creates and
owns, such as the eligibility-change hub of a command or the value stream of a
derived property. ADR-0141 describes these hubs as ones "which applications
cannot reach".

Rust getters such as `RelayCommand::can_execute_changed()` and
`DerivedProperty::value_changes()` returned a clone of the owned `MessageHub`
or `ValueStream`. Both types are `Clone` over a shared `Arc` and have a public
`send` and `dispose`. A caller could therefore publish a message or value the
owner never committed, or end a channel that only the owner controls. A bound
control then showed a wrong state. The other four flavors give subscribe-only
access, for example TypeScript returns `asObservable()`.

The crate already had subscribe-only wrappers for one channel each:
`CommandErrorStream` (ADR-0137) and `LifecycleErrorStream`.

## 2. Decision

1. **Rule.** A getter of a private change channel returns a subscribe-only
   handle. A `hub()` getter is different: it returns the shared application hub
   that the caller injected, as a `MessageHub`, and stays unchanged.
1. **`MessageStream`.** The subscribe-only view of a `MessageHub`. It is
   `Clone` and has `subscribe`, `subscribe_with_completion` and `record`
   (ADR-0141), with the same signatures as the hub methods. It has no `send`
   and no `dispose`.
1. **`ReadOnlyValueStream<T>`.** The subscribe-only view of a
   `ValueStream<T>`. It is `Clone` and has `value`, `subscribe` and
   `subscribe_with_completion`, with the same signatures as the stream methods.
   It has no `send` and no `dispose`.
1. **Getters and trait methods.** Every private-channel getter that returned
   `MessageHub` returns `MessageStream`, and every one that returned
   `ValueStream<X>` returns `ReadOnlyValueStream<X>`. This includes the trait
   methods `Command::can_execute_changed`, `CommandOf<T>::can_execute_changed`
   and `NotificationHubApi::pending_stream`.
1. **Conversion route.** `MessageStream` implements `From<MessageHub>`, and
   `ReadOnlyValueStream<T>` implements `From<ValueStream<T>>`. An input that
   only observes a channel takes `impl Into<…>`, so it accepts either an owned
   hub or stream or a returned handle:
   - the `trigger` and `trigger_when` steps of the `RelayCommand`,
     `RelayCommandOf<T>` and `AsyncRelayCommand` builders take
     `impl Into<MessageStream>`;
   - `DerivedProperty::from_one` to `from_five` take
     `impl Into<ReadOnlyValueStream<S>>` sources, and `from_sources` and
     `from_sources_with_write_back` take `Vec<impl Into<ReadOnlyValueStream<S>>>`.
1. There is no public conversion from a handle back to a `MessageHub` or
   `ValueStream`. Only the crate reaches the owned hub of a handle.

Rejected:

- Documentation that asks callers not to call `send`: the old rustdoc did that,
  and nothing enforced it.
- One generic read-only wrapper for both types: a hub delivers `&Message` and
  offers a recorder, while a value stream holds a current value. Two types keep
  each surface exact.
- A public `into_hub()` or `into_stream()`: it would restore the writable
  handle that this decision removes.

## 3. Consequences

- A caller cannot forge a notification or end a private channel. Four
  `compile_fail` doc-tests on the two types pin this.
- Code that passes a returned handle to a trigger or a derived-property source
  keeps compiling. A helper that names the old type in a parameter changes it to
  `MessageStream` or `ReadOnlyValueStream<T>`.
- This is a breaking change of the unreleased vmx-rs 0.37.0. The `hub()`
  getters, the other four flavors and the conformance catalog are unchanged.
- Chapters 05, 06, 18 and 22 and the Rust docs name the new return types.
