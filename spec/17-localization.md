# 17 — Localization hooks

VMx ships a minimal localization contract — `ILocalizer` — plus a null-default
implementation that returns input keys unchanged (see ADR-0019 for the
design rationale and the "absorb the convention, drop the satellite shells"
decision). The actual localized strings are out of scope for the core spec;
per-application localizers map keys to their host platform's idiomatic i18n
(e.g., `IStringLocalizer<T>` on .NET, `gettext` on Python, `i18next` on
web).

The 2012 VMx predecessor shipped 9 satellite assemblies (de/es/fr/it/ja/ko/ru/
zh-Hans/zh-Hant) as empty resource shells. VMx 2.0 absorbs the *convention* (a
pluggable localizer hook) without the satellite shells.

## 1. Contract

```
ILocalizer:
    Localize(key: string) : string
    Localize(key: string, args: Iterable<object>) : string    # format with positional args
```

A caller may omit `args` in every flavor.

Rust has no method overloading, so its `Localizer` trait names the args form
`localize_with_args(key: &str, args: &[&dyn Display])`. Its default
implementation ignores `args` and returns `localize(key)` (ADR-0206).

The members that a custom localizer writes differ by flavor:

| Flavor     | Members an implementer writes                                  |
| ---------- | -------------------------------------------------------------- |
| C#         | both `Localize` overloads; the interface has no default        |
| Python     | one `localize(key, args=None)`                                 |
| TypeScript | one `localize(key, args?)`                                     |
| Swift      | `localize(_:_:)`; a protocol extension supplies `localize(_:)` |
| Rust       | `localize`; `localize_with_args` has a default (ADR-0206)      |

Semantics:

- `Localize(key)` returns a string. Implementations MAY return the localized
  text for `key`, the input `key` itself (passthrough), or an empty string
  for unknown keys.
- The default null-localizer (`NullLocalizer`) returns the input `key`
  unchanged for both overloads.
- The localizer is stateless from VMx's perspective: implementations may
  cache internally, but the contract surface is referentially transparent
  for a given key.

## 2. Null variant — `NullLocalizer`

Per the convention from ADR-0017, `NullLocalizer` is the null-object variant:

- `Localize(key)` returns `key` verbatim.
- `Localize(key, args)` returns `key` verbatim (no formatting applied).

`ILocalizer` and `NullLocalizer` are application-level services. The framework
does not inject a localizer, and no VMx component consumes one. An application
that needs localized user-visible text (notification messages, command labels)
supplies its own `ILocalizer` to its own viewmodels and resolves the text there.
`NullLocalizer` is the null-object choice when the application has no localizer.

## 3. Per-flavor distribution

The contract ships in each flavor's core package: C# `VMx`, Python `vmx`,
TypeScript `@thekaveh/vmx`, Swift `VMx` (the SwiftPM library product) and Rust
`vmx-rs` (imported as `vmx`). Consumers may bridge to platform-specific i18n
libraries via a thin adapter; VMx does not depend on any platform localizer.

## 4. Conformance

Chapter 12 §23 holds the `LOC` IDs. The table maps each ID to the rules of this
chapter, and chapter 12 states the behavior of each ID.

| IDs                  | Rules              |
| -------------------- | ------------------ |
| `LOC-001`, `LOC-003` | §1 contract        |
| `LOC-002`            | §2 `NullLocalizer` |
