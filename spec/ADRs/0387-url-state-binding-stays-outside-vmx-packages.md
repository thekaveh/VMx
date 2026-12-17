# ADR 0387 — URL state binding stays outside VMx packages until two consumer pilots converge

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or library behavior change)
- **Related:** [ADR-0051](0051-v3-tree-collections-capability-and-spec-organization-gaps.md), [ADR-0101](0101-hold-rx-and-gate-tc39-signals-interop.md), #94, #404, #403, #383.

## 1. Context

Closed #94 rejected URL, search and hash binding in core. Its rejection comment named the conditions for a
separately versioned package: "at least two consumers converge on the same injected transport contract" and
"independent consumer pilots". This record tests those conditions.

| Condition                                        | State on 2026-12-17                                                        |
| ------------------------------------------------ | -------------------------------------------------------------------------- |
| Two consumers on one injected transport contract | Not met: one historical consumer (#94, DayDreams, 2026-07-10), no contract |
| Independent consumer pilots                      | Not met: none                                                              |
| URL binding separated from persistence           | Not applicable without a proposal                                          |
| No core dependency on browser or router APIs     | Holds: no such code exists                                                 |

Evidence, from the repository root on this date:

- `git grep -n -E 'URLSearchParams|popstate|history\.(push|replace)State|location\.(search|hash)|hashchange' -- langs docs/content spec examples packages` prints nothing.
- `grep -rln -E '"(react-router|react-router-dom|@tanstack/react-router|vue-router|wouter)"' --include=package.json examples packages langs` prints nothing.

## 2. Decision

### 2.1 Decision

No VMx flavor or package binds view-model state to a URL, a query string or a hash. Core gains no dependency on
browser history or router APIs.

### 2.2 App-owned binding

An app writes its binding over the VMx seams. It subscribes to the view-model's property changes and writes the
URL with a replace. It applies a host history event to the view-model once, with a flag that suppresses the echo
write. The app owns its codec: keys, defaults, unknown keys and parse errors.

### 2.3 Revisit gate

Reconsider only when all four hold:

1. Two consumers, each with a pilot in its own repository, use one injected transport contract (read, subscribe, commit).
1. A proposal separates URL binding from persistence and storage.
1. The proposal names the package owner, the supported router versions and the no-browser behavior.
1. It defines ownership, echo suppression and the error policy.

The result is a separately versioned package, never core.

## 3. Consequences

- No code, docs or conformance change.
- #404 closes. #94 stays closed. #403 (navigation) and #383 (draft persistence) are independent.

## 4. Rejected alternatives

- Build the package now with one consumer: the #94 conditions forbid it, and its codec policy (short keys, default elision, unknown keys) would be guessed.
- A docs recipe for URL binding: one historical consumer, and the codec and history policy is app-specific; a recipe would fix choices no second app has confirmed.
- Swift `UserDefaults` or other storage parity: storage is a different transport (#94) and belongs to [#383](https://github.com/thekaveh/VMx/issues/383) if anywhere.
