# ADR 0315 — Rust `FormVm` gets typed error streams and one deny sender name

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0. The spec version does not move.
- **Related:** [ADR-0103](0103-rust-owned-hot-stream-facade.md),
  [ADR-0120](0120-rust-id-based-message-senders.md),
  [ADR-0137](0137-rust-typed-command-error-stream.md), #1858.

## 1. Context

Spec 20 gives `FormVM` an `Errors` map of field errors (§2), an
`ErrorsChanged` stream of those maps, and an `ApproveErrors` stream of
persister failures (§8.2). C#, Python, TypeScript and Swift deliver the map and
the error value on both streams.

Rust exposes the map as `error_map()`, but its change and approve streams were
name-only hub messages: `errors_changed()` and `approve_errors()`. A subscriber
could count a change or a failure but could not read the map or the `VmxError`.
ADR-0137 fixed the same loss for Rust commands.

A Rust deny also sent `FormReverted` under the sender name `"FormVm"`, while the
model `PropertyChanged` message carried the form component's name. One deny
therefore carried two sender names.

## 2. Decision

- **Error map.** Rust keeps `errors() -> Vec<String>` unchanged. The spec's
  `Errors` map is Rust `error_map() -> BTreeMap<String, String>`. The docs
  table and the parity ledger (§12.17) record this mapping.
- **Errors changed.** `error_map_changes(&self) -> ValueStream<BTreeMap<String, String>>` is a hot stream with no replay (ADR-0103). Each value is a copy of
  the map that the update committed. It is sent at the same point as the
  `errors_changed` hub message, in the same publication scope.
- **Approve errors.** `approve_error_stream(&self) -> CommandErrorStream` delivers
  the persister's original `VmxError`, the same type ADR-0137 gives commands.
- **Deprecations.** `errors_changed()` and `approve_errors()` carry
  `#[deprecated(since = "0.37.0", ...)]`. They keep sending their name-only
  messages.
- **Deny sender.** `FormReverted` takes the form component's name, the same name
  the model `PropertyChanged` message carries. The spec's diagnostic name
  "typically equals" the VM's `Name` (chapter 03). A form built with
  `FormVm::builder()` is named `"FormVm"`, so it still sends `"FormVm"` on both
  messages.

The accessors use the `*_changes` suffix that Rust typed streams already use
beside the hub `*_changed` (`value_changes`, `expansion_changes`,
`active_key_changes`). `error_map_changes` names what is sent and matches
`error_map()`. `errors_changes` would read as the plural of "errors".

## 3. Consequences

- The Rust `FormVm` gains two public accessors and two deprecations. Nothing is
  removed, and the deprecated hubs keep sending. Removing them is a later change.
- Spec 20 §2 gets one sentence naming the Rust members. The FORM-041 Rust note in
  chapter 12 is deleted, because the Rust nested-update test now reads the map
  from the stream payload.
- Spec 20 §8.1 is unchanged. It describes `sender_name` as "per-flavor: type name
  of sender", which still matches the other flavors. For Rust, a form built with
  `with_options` now sends its component name, not `"FormVm"`. Chapter 03's
  diagnostic-name rule governs that case.

## 4. Rejected alternatives

- **`errors()` returns the map.** It breaks every caller for no new information.
  The mapping note costs nothing.
- **Remove the two hubs now.** ADR-0137 kept the command hubs deprecated first,
  and this record follows the same order.
- **Send `"FormVM"`, the other flavors' type name, on both Rust messages.** It
  changes the sender name on every Rust model message, not only on deny.
- **A new Rust-only error type for the approve stream.** `CommandErrorStream`
  already carries the same `VmxError` for the same job.
