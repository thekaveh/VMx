# ADR 0302 — `AsyncResourceVM` gains `refresh` and `ensureLoaded` intents, with no command

- **Status:** Accepted
- **Date:** 2026-12-08
- **Spec version:** 3.30.0 (chapter 23 §1, §4 and §11; chapter 12 `ARES-014` and `ARES-015`)
- **Extends:** [ADR-0100](0100-async-resource-vm.md). Related:
  [ADR-0238](0238-owner-declared-keyed-resource-driver.md), #366, #2182.

## 1. Context

ADR-0100 gives `AsyncResourceVM` a `load` intent, admitted only from `Idle`, and
a `reload` intent, admitted from `Loading`, `Ready` or `Error`. A caller that
wants "load or reload" or "load only when needed" reads the status first and
then picks an intent. The guide's polling recipe (guide §6.5.3.1) and the keyed
driver (ADR-0238 §2.2) both branch on the status by hand, and a production
client repeats the same branch at several call sites.

Plan decision D25 (`spec/proposals/2026-10-20-upstream-candidates-plan.md`)
keeps the retry path on `reloadCommand` and rules out a fourth command, because
one would change `ARES-001` to `ARES-004`. This ADR adds two intents that choose
between the existing load and reload paths, and adds no command.

## 2. Decision

1. **No new command.** `refresh` and `ensureLoaded` are intents only. No
   `RefreshCommand` or `EnsureLoadedCommand` exists in any flavor, and the three
   commands and their predicates do not change.

1. **Admission by status.** Each intent picks the existing load or reload path
   from the status at the call, and runs the same operation core. Chapter 23
   §5 to §10 apply unchanged. The choice is:

   | State at the call | `refresh()`                                                | `ensureLoaded()`                  |
   | ----------------- | ---------------------------------------------------------- | --------------------------------- |
   | `Idle`            | starts a load, as `Load`                                   | starts a load, as `Load`          |
   | `Loading`         | starts a reload that supersedes the current operation (§6) | starts nothing; completes at once |
   | `Ready`           | starts a reload                                            | starts nothing; completes at once |
   | `Error`           | starts a reload (retry, §7)                                | starts a reload (retry, §7)       |
   | disposed          | silent no-op                                               | silent no-op                      |

1. **One step, under the lock.** Each intent reads the status and admits the
   operation in one step, under the lock that `Load` and `Reload` already use, so
   a concurrent call cannot make a stale choice.

1. **Same cancellation input.** Each intent takes the same cancellation input as
   `Load` in its flavor.

Per-flavor names follow ADR-0006: C# `RefreshAsync` and `EnsureLoadedAsync`,
Python `refresh` and `ensure_loaded`, TypeScript `refresh` and `ensureLoaded`,
Swift `refresh()` and `ensureLoaded()`, and Rust `refresh_async` and
`ensure_loaded_async`. The Rust names follow the existing `_async` intents.

## 3. Consequences

- `ARES-001` to `ARES-013` keep their meaning. Existing callers that branch on
  the status keep working, and the two intents are an addition for new callers.
- Python and TypeScript classes are open to subclassing. A subclass that already
  declares `refresh` or `ensureLoaded` now conflicts with the base class: in
  TypeScript this is a type error, and in Python the subclass method silently
  overrides the base method. C#, Swift and Rust classes cannot be subclassed this
  way, so they have no such conflict. The Python and TypeScript CHANGELOG entries
  for this release state the conflict as well.

## 4. Rejected alternatives

- **Join the current operation.** `ensureLoaded()` in `Loading` could await the
  current operation and return with its result. Rejected: every flavor would need
  a new awaiting path, and the call would wait for work that it did not start.
  The decided rule is that the call completes at once and the current operation
  stays current.
- **A command for either intent.** A `RefreshCommand` or an `EnsureLoadedCommand`
  would be a fourth command. It would change `ARES-001` to `ARES-004` (plan D25).
  Rejected; the intents are called directly, as `Load` and `Reload` are.
