# ADR 0285 — Disposed containers refuse membership changes

- **Status:** Accepted
- **Date:** 2026-12-07
- **Spec version:** 3.30.0 (chapter 06 §4.4; chapter 07 §1.2)
- **Related:** [ADR-0187](0187-membership-changes-never-wait-for-another-thread.md), [ADR-0218](0218-container-rollback-errors-walk-resumption-and-single-start.md), #1800.

## 1. Context

`docs/content/primitives/disposal-contract.md` §6.8.5 states that a disposed
composite or group refuses `add`, `remove`, `clear` and `move`, and gives each
flavor's channel. No chapter and no conformance ID stated it. Rust tested the
refusal under `COL-033`, a forward-move ID. The C# and TypeScript `COMP-045` and
`GRP-012` tests wrapped a late `add` in a `try`/`catch`, so they passed whether
the disposed container refused or accepted. A flavor that started to accept
members would have passed CI.

## 2. Decision

Chapter 06 §4.4 states the refusal and the per-flavor channel. Chapter 07 §1.2
states that a disposed group follows it. The refused call changes no member,
order, parent link or `Current`, and publishes no message. `COMP-057` tests it in
all five flavors. `insert`, remove by index, replacement and selection after
disposal stay in the disposal contract and are not part of `COMP-057`.

## 3. Consequences

- No library code changes. Every flavor already refuses as §6.8.5 states.
- The four tolerant tests (C# and TypeScript `COMP-045` and `GRP-012`) now assert the refusal.
- Rust moves its two disposed-container tests from `COL-033` to `COMP-057`.

## 4. Rejected alternatives

- Accept a late member after disposal and publish it. It would contradict the
  disposal contract and the cascade rules of chapter 01.
- Leave the behavior unnamed in the spec and keep the tolerant tests. A flavor
  could then change its refusal without any test failing.
