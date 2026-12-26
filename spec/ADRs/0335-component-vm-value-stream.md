# ADR 0335 — Typed property stream of one view-model property

- **Status:** Accepted (extended by ADR-0478)
- **Date:** 2026-12-13
- **Spec version:** 3.30.0 (chapter 03 §7; chapter 05 §2.4 and §9; chapter 12 `CVM-014`..`CVM-016`)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md) (§2.45),
  [ADR-0032](0032-property-value-changed-messages.md),
  [ADR-0083](0083-dual-channel-property-notification-helper.md),
  [ADR-0095](0095-cross-flavor-subscribe-value.md), #2176, #2166.

## 1. Context

Code that observes one property of one view-model filters the VM-local
property-change stream (chapter 05 §2.1) by name, reads the property by hand and
adds the current value itself. The notes showcase does this in TypeScript and
Swift (`GlobalSearchVM`), so each application rebuilds the same few lines.

No existing helper covers the need.

- `propertyValueChangedMessagesFor` (chapter 03 §7.1) emits a value only when a
  hub message arrives. It has no start value, and its value is untyped
  (`unknown` in TypeScript, `Any` in Python).
- `subscribeValue` (chapter 03 §7.4) starts with the current value, but it is a
  callback, not a stream.
- `reaction` (proposal R12.4) serves code inside a VM. This need is code outside
  a VM, and it needs no registered state.

The per-instance surface of §2.1 is the preferred binding target for a single
VM, and it needs no hub subscriber. The need reads that surface.

## 2. Decision

Chapter 05 §2.4 specifies a typed property stream. Each flavor ships one entry
point that returns the value stream of one property of one VM. The stream starts
with the current value and then emits each changed value. The rules are in §2.4
and are summarized here.

1. **It reads the VM-local surface.** The helper attaches to chapter 05 §2.1,
   not to the hub. It registers nothing on the VM, and the caller owns the
   subscription (rule 6).
1. **It starts with the current value.** The value is emitted before the
   subscribe call returns. Each subscription has its own baseline (rules 1 and 4).
1. **It emits each changed value.** An equal value emits nothing. A different
   value becomes the baseline and is emitted. Another property's name emits
   nothing and reads nothing (rules 2 and 3).
1. **Completion follows disposal** of the source. A subscription made after
   disposal completes at once (rule 5).
1. **Errors end the subscription** in C#, Python and TypeScript. Swift key paths
   cannot fail. Rust propagates a panic at the first read from `subscribe`
   (rule 7).
1. **The value type comes from the name or accessor**: a `keyof` name in
   TypeScript, an expression in C#, a key path in Swift, and a getter in Python
   and Rust.
1. **Equality is the default of chapter 03 §7.4**, unless the caller passes a
   custom equality.

The entry points are TypeScript `observeProperty(source, propertyName, options?)`,
C# `source.ObserveProperty(property, equalityComparer?)`, Python
`observe_property(source, property_name, getter=None, *, equality=None)`, Swift
`observeProperty(source, propertyName, keyPath)` as a free function with an
`isEqual:` overload, and Rust `observe_property(source, property_name, get)` with
`observe_property_with` for custom equality.

Chapter 12 gives the behavior three IDs: `CVM-014` for rules 1 to 3, `CVM-015`
for rules 2 and 4, and `CVM-016` for rules 5 and 6.

**Why:**

- The hub helpers cannot serve the need without a change. §7.1 has no start
  value and is untyped, and §7.4 is a callback. Changing either would change
  shipped API (ADR-0032, ADR-0095), so the need gets its own helper.
- Reading the VM-local surface needs no hub subscriber, and the surface is
  already the preferred binding target for one VM (chapter 05 §2.1).
- The value type comes from what the caller names, so the compiler checks it in
  TypeScript, C# and Swift, and the getter checks it in Python and Rust. A plain
  string name returns `unknown` or `Any`.

## 3. Consequences

- Chapter 05 §9 maps `CVM-014`..`CVM-016` to §2.4, and chapter 12 §7 holds the
  three IDs.
- Chapter 03 §7 gains one cross-reference sentence. `propertyValueChangedMessagesFor`,
  `whenPropertyChanged` and `subscribeValue` keep their behavior.
- ADR-0009 §2.45 records the flavor differences: the C# completion, the Python
  optional getter, the Swift key path and free function, and the Rust getter and
  result type.
- Each catalog-complete flavor implements the helper and marks one test for each
  new ID.
- When chapter 24 lands (#2166), rule 1 also activates the VM by trigger R4.2 (b).
  The helper needs no code for that.

## 4. Rejected alternatives

- **A start value and a type on `propertyValueChangedMessagesFor`.** It would
  change the shipped §7.1 helper (ADR-0032) and keep the hub dependency.
- **A start value on `subscribeValue`.** It stays a callback. The need is a
  stream that composes with each flavor's reactive type.
- **One baseline shared by all subscribers.** Each subscriber needs its own start
  value (rule 4), so a late subscriber would otherwise miss its first value.
- **`reaction`, or a registered-state helper.** `reaction` serves code inside a
  VM, and registered state is not implemented in any flavor (ADR-0234).
- **A stream of several properties.** One property per stream keeps the value
  type exact. A multi-property stream is a later decision.
