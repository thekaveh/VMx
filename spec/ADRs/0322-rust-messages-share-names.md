# ADR 0322 — Rust messages share the sender name and borrow a literal property name

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 21 §2.4 Rust message shape)
- **Amends:** [ADR-0120](0120-rust-id-based-message-senders.md) §2. Related:
  [ADR-0206](0206-rust-public-surface-parity.md), #2501.

## 1. Context

A view-model (VM) sends one `PropertyChangedMessage` to its message hub
(chapter 03) and then raises the same change on its local stream (chapter 05
§2.1). The RTS-scale study (#2498) found that one game tick can change thousands
of VM properties, so the fixed cost of each notification decides how many
entities fit in the tick budget.

Rust's message fields own their text. Each property change therefore builds
three `String`s: the conversion of the property name, a copy of the VM's name
for `sender_name`, and a copy of the property name for the message. A
counting-allocator run of Rust measured four allocations and 280 ns per
notification on a VM with its own hub, and three allocations and 112 ns on a
null hub. Each unit view-model in a 2,000-unit game gets `set_model` every tick,
which notifies `"model"`, so that one property costs 6,000 short-lived strings
per tick.

The other flavors pay a fixed cost per change in the local notification path
instead. C# allocates a closure and two delegates, Python a closure and two
lambdas, and Swift copies its local subscriber array. TypeScript pays only for
the message. ADR-0120 §2 records Rust's owned diagnostic `sender_name: String`
as the ownership-safe form of sender identity. The public `String` fields force
the copies, so the field types themselves must change.

## 2. Decision

1. Every Rust message that carries a sender name holds `sender_name: Arc<str>`.
   The VM keeps its name as an `Arc<str>`, and each message clones that `Arc`.
   The public `name()` accessors still return `String`.
1. `PropertyChangedMessage` and `CollectionChangedMessage` hold
   `property_name: Cow<'static, str>`. A literal property name is borrowed, and
   an owned `String` is kept as it is.
1. `ComponentCore::notify_property_changed` and its public wrappers take
   `property_name: impl Into<Cow<'static, str>>`.
1. `sender_id: usize`, the `Message::Custom` name, the payloads, the message
   names and the order of the two notification halves do not change. The C#,
   Python and Swift internal changes keep their public shapes and need no spec
   change.
1. The release route of CONTRIBUTING.md §2.8 applies. `vmx-rs` stays at
   `0.37.0` and `spec/VERSION` at 3.30.0, because the version is already bumped
   past the last release. This change does not edit the Rust baseline revision,
   so the `public API (cargo-semver-checks)` check fails by design, and the
   follow-up pull request moves the baseline to this change's merge commit. No
   `rust-v*` tag exists, so no published user breaks. If a `rust-v0.37.0` tag
   exists when the pull request lands, the version moves to 0.38.0 instead. The
   Rust CHANGELOG records each break under 0.37.0 `Changed`. The check passed on
   the pull request and on its merge commit, so no bypass was needed.

The decision was settled in the readiness revision of 2026-12-05. The owner
confirms or changes it when reviewing this ADR in the pull request.

## 3. Consequences

- A Rust property change no longer allocates for its sender name, and a literal
  property name allocates nothing. The notification costs one `Arc` clone plus
  the message.
- Rust code that compares `sender_name` with `==` writes
  `&*message.sender_name == "x"`, because `Arc<str>` has no `PartialEq<&str>`.
  Code that passes a non-`'static` `&str` to `notify_property_changed` passes an
  owned `String` instead, and code that binds `sender_name` as `String`
  converts it. A message built with `.into()` from a literal or a `String`
  still compiles.
- Each notification still sends one hub message and then one local
  notification, in that order (chapter 05 §2.1). The Rust lock holds are
  unchanged: by code reading, about seven lock pairs per notification remain.
- Chapter 21 §2.4 names the new field types. Chapter 03 names the fields without
  types, so it is unchanged. ADR-0120 §2's owned `sender_name: String` is
  amended by this ADR.

## 4. Rejected alternatives

- **Bump `vmx-rs` to 0.38.0 now.** It gives a version to an unreleased crate,
  which CONTRIBUTING.md §2.8 does not do. The bump applies only when a
  `rust-v0.37.0` tag exists (§2 item 5).
- **An additive `notify_property_changed_static` beside the old field types.**
  The copies come from the public `String` fields, so they stay unless the
  fields change.
