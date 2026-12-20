# ADR 0423 — No key-binding table package; key bindings stay in the host

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (no chapter changes)
- **Related:** [ADR-0013](0013-notification-service.md), [ADR-0211](0211-rust-notifications-feature-hub-trait-and-no-snapshot-history.md), #593, #616, #1644, #1650.

## 1. Context

### 1.1 Background

- VMx has one specification in `spec/` and five flavors: C#, Python, TypeScript, Swift and Rust.
- A key chord is the text form of one key press with modifiers, such as `ctrl+k`.
- A key-binding table maps action ids to chords.
- An overlay is user configuration that changes some chords.
- A scope limits where a chord is active.
- An optional package is code a consumer enables apart from core. The notifications package is one (ADR-0013, chapter 16). In Rust it is a Cargo feature (ADR-0211).
- #1646 asked whether an optional VMx package should own the key-binding table as data. It stayed deferred with no path to closure.

### 1.2 Current behavior

- At commit `38e86db7`, no flavor or spec chapter has a key-binding or keymap type.
- The command contract has no id. A VMx command has `CanExecute`, `Execute` and `CanExecuteChanged` only ([chapter 04 §1](../04-commands.md)).
- Two consumer applications each keep their own table.

aws-tui is a terminal application. At commit `fed196ea`, its `KeymapStore` has these rules:

- The file has 256 lines and 85 default entries. Seven entries have no key.
- Single characters keep their case: `t` and `T` are different keys ([L49-L74](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/infra/keymap_store.py#L49-L74)).
- It has no scopes. It approves seven same-key pairs by name instead ([L103-L113](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/infra/keymap_store.py#L103-L113)).
- Its overlay replaces an action's keys instead of merging them. It refuses three cases: an unknown id, a malformed token and a new same-key pair ([L210-L233](https://github.com/thekaveh/aws-tui/blob/fed196eafa82c5bc567ac7cd9c73c5fa18d5a8fa/src/aws_tui/infra/keymap_store.py#L210-L233)).

A private TypeScript consumer keeps one gesture per command. It has two scope rules, no overlay and no collision check. This is a supplied observation from #1646.

## 2. Decision

1. VMx ships no key-binding table, keymap, chord grammar or command-id registry, in core or in an optional package. Key bindings stay in the host application, next to its own action ids.
1. Reopen condition: two applications, in different flavors, commit to the same chord grammar, overlay rule and scope model, and VMx has accepted a command-id design.

Rule 1 has five reasons:

- No command ids exist to key the table. A VMx command has `CanExecute`, `Execute` and `CanExecuteChanged` only (spec 04 §1). The readiness revision of #1644 declines a shipped labelled record with an id. A table keyed by application ids is application data.
- #593 item 2 declined key gestures, platform key labels, text-field routing and modal suppression in core. The [upstream-candidates plan](../proposals/2026-10-20-upstream-candidates-plan.md) confirms it (V17, "declined in core"). A chord grammar is the first step of that same work: it must define a platform-neutral primary modifier and key names.
- The two consumers disagree on the core rules. aws-tui keeps case for single characters, replaces instead of merging overlays, has no scopes and approves seven same-key pairs by name. The private TypeScript consumer keeps one gesture per command with two scope rules, no overlay and no collision check. One shared rule set would fit neither without options.
- [Spec 00 §2](../00-overview.md) puts UI bindings on the host. [Spec 01 §6](../01-concepts.md) excludes UI-framework specifics.
- The pilot cost has one public consumer. The pilot needs five flavors, a new package, new conformance IDs and an aws-tui branch.

The readiness revision of #1646 on 2026-12-03 made this decision.

## 3. Consequences

- Applications keep their keymaps beside their action ids.
- A view binds keys to VMx commands through the host toolkit.
- VMx documentation does not prescribe a chord grammar.
- No spec chapter, `spec/VERSION`, code, docs page or conformance ID changes. #1646 closes.

## 4. Rejected alternatives

- An optional data-only table package with chord grammar, overlay, refusals and scopes: no command ids exist to key it, and the consumers' rules conflict.
- A Python-only package for aws-tui: a new published package with one consumer. aws-tui's 256-line store already works.
- Deferring again: the facts above do not change without a new consumer. The reopen condition in rule 2 makes the trigger testable.
