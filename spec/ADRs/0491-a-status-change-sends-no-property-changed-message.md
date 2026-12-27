# ADR 0491 — A `Status` change sends no hub `PropertyChangedMessage`

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (chapter 03 §2.1 and §4; no normative change)
- **Related:** #1759.

## 1. Context

Chapter 03 §4 named "Status changes" as a source of `PropertyChangedMessage`. No flavor sends
that message. In all five flavors a `Status` transition sends one
`ConstructionStatusChangedMessage`, and then notifies `Status` and `IsConstructed` on the VM's
local property-change channel. A subscriber that filtered `PropertyChangedMessage` for `Status`
received nothing.

The same paragraph said that a VM MAY dispatch the emission to the foreground. Chapter 11 §3
owns that rule and states it in other words.

## 2. Decision

1. Chapter 03 §2.1 says that `Status` and `IsConstructed` send no `PropertyChangedMessage`, and
   names what a `Status` transition sends.
1. Chapter 03 §4 points to chapter 11 §3 for the thread of a notification and states no rule of
   its own.

## 3. Consequences

No behavior, public API or conformance ID changes.
