# ADR 0339 — `ExpandableState` sets the expansion by value

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (chapter 05 §8 and §9; chapter 12 §22; `EXP-010`)
- **Extends:** [ADR-0015](0015-expand-collapse-state.md)
- **Related:** [ADR-0159](0159-expandable-state-commands.md)

## 1. Context

`ExpandableState` (ADR-0015, chapter 05 §8) has `Expand()`, `Collapse()` and
`ToggleExpansion()`, but no call that sets a given value. An owner that receives
a Boolean from the view must branch to pick `Expand()` or `Collapse()`. A
private production client does this by hand (study report, not public).

The §8 contract stays as it is: `IsExpanded` is read-only and changes only
through the verbs. The §8.1 commands (ADR-0159) use the change stream as their
trigger, so a value-taking path must reach that stream through the same verbs.

## 2. Decision

`ExpandableState` gains one method in every flavor, `SetExpanded(value)`.

1. `SetExpanded(true)` has the same effect as `Expand()`; `SetExpanded(false)`
   the same effect as `Collapse()`.
1. A call with the current value changes nothing: no `IsExpandedChanged`
   emission and no `CanExecuteChanged` on the §8.1 commands.
1. An effective call emits the new value once on `IsExpandedChanged` (Rust:
   `expansion_changes()` and the `expanded_changed()` hub). The §8.1 commands
   raise `CanExecuteChanged` once through their existing trigger.
1. After `dispose()` the call does nothing, as the verbs do.
1. `IsExpanded` stays read-only. The method is not a property setter.
1. `IExpandable`, `ICollapsible` and `IExpansionTogglable` do not change, and no
   new command is added.

The names follow ADR-0006:

| C#                                       | Python                                           | TypeScript                             | Swift                                       | Rust                                         |
| ---------------------------------------- | ------------------------------------------------ | -------------------------------------- | ------------------------------------------- | -------------------------------------------- |
| `public void SetExpanded(bool expanded)` | `def set_expanded(self, expanded: bool) -> None` | `setExpanded(expanded: boolean): void` | `public func setExpanded(_ expanded: Bool)` | `pub fn set_expanded(&self, expanded: bool)` |

C#, Python, TypeScript and Swift branch to `Expand()` or `Collapse()`. Rust
calls its private `ExpansionCore::set_expanded`, which the verbs already use
and which already guards rules 2 and 4.

## 3. Consequences

- The change is additive. No existing member or signature changes, the C#,
  Python and TypeScript API baselines list one addition, and the Rust and Swift
  baselines do not change.
- Chapter 05 §8 states rules 1 to 5 and §9 maps `EXP-010` to §8.
- `EXP-010` checks rules 1 to 4 in every flavor, and each flavor's existing
  `EXP-001`..`EXP-009` tests stay unchanged.

## 4. Rejected alternatives

- **A settable `IsExpanded` property:** it would open a second write path and
  break the read-only contract of chapter 05 §8 (rule 5).
- **A set-expanded command:** a value-taking command stays out of scope. An
  owner that needs one builds it over `SetExpanded`, as it builds the §8.1
  commands (ADR-0159).
