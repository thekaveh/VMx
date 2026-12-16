# ADR 0314 — The lifecycle transition helper stays public in C#, Python and TypeScript only

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (no chapter; ADR-0009 "Lifecycle helper name" row). The spec version does not move.
- **Clarifies:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) ("Lifecycle helper name" row). Related: [ADR-0006](0006-idiomatic-api-per-language.md), #1786, #1713.

## 1. Context

VMx is one language-neutral specification in `spec/` with five flavors. Every view-model has a lifecycle status (chapter 02): `Destructed`, `Constructing`, `Constructed`, `Destructing` or `Disposed`. The operations `construct`, `destruct`, `reconstruct` and `dispose` move it between statuses. `spec/fixtures/lifecycle-transitions.json` has 20 rows, one per status and operation, each with `legal` and `to_final`. `LIFE-011` (`spec/12-conformance.md`) runs every row in each flavor. No spec chapter names the lifecycle helper.

C#, Python and TypeScript export a helper that answers whether an operation is legal, requires legality, and gives the final state. Swift keeps its table internal, and Rust exports only the table text. Python also searched parent directories for the spec fixture when its package data was missing.

The flavors differ at `38e86db7`:

| Flavor     | Helper                                                                   | Loading                                                                            |
| ---------- | ------------------------------------------------------------------------ | ---------------------------------------------------------------------------------- |
| C#         | `LifecycleTransitionValidator.IsLegal`, `Require`, `FinalState` (public) | embedded resource; throws if missing (`LifecycleTransitionValidator.cs` L55-L56)   |
| Python     | `vmx.lifecycle.is_legal`, `require`, `final_state` (public)              | `_load_from_importlib`, then `_load_from_repo` (`transition_validator.py` L41-L59) |
| TypeScript | `isLegal`, `requireTransition`, `finalState` (public)                    | JSON import at build time (`transitionValidator.ts` L17)                           |
| Swift      | `LifecycleTransitionTable.isLegal` (internal)                            | `Bundle.module`; `preconditionFailure` if missing (L25)                            |
| Rust       | `lifecycle_transition_fixture()` returns the text (public)               | `include_str!` (`lib.rs` L225-L228); the runtime uses `match` arms                 |

## 2. Decision

1. **Scope.** The helper stays public in C#, Python and TypeScript only. Swift keeps `LifecycleTransitionTable` internal. Rust keeps `lifecycle_transition_fixture()` public as the table text, and its runtime decides legality in code. No spec chapter names the helper, so it is informative. Each flavor's lifecycle methods enforce the same table, and `LIFE-011` checks all 20 rows in every flavor. The ADR-0009 "Lifecycle helper name" row records the Swift and Rust difference in its Reason cell.
1. **Operation type.** The operation stays a string. An unknown name, such as `"contruct"`, keeps reading as an illegal transition: the predicate returns `false`, and `require` and `final_state` raise the flavor's lifecycle transition error. That error names the operation (Python: `Cannot contruct from state Destructed.`), so a typo is visible. No argument error is added.
1. **Python fallback.** `_load_from_repo` goes. `_load_table` reads only the package data and raises `FileNotFoundError` naming `lifecycle-transitions.json` when it is missing.
1. **Rust copy.** `lifecycle_transition_fixture()` stays, because the Rust `LIFE-011` test parses it. Its doc comment states that the runtime does not read it.

**Why:**

- Public Swift and Rust helpers would add six public functions, with tests and baselines, for an informative API that no chapter or consumer asks for. The view-models already enforce legality and report it through their lifecycle errors.
- A closed operation enum changes the signatures of the released Python and TypeScript packages, which would need a major bump (README §6.1). An argument error for an unknown name makes a predicate raise, which is also a break. Both cost more than the typo they catch, and the existing error already names the operation.
- The Python copy is tracked in git (`langs/python/src/vmx/lifecycle/_data/`), the wheel check requires it (`tools/check-python-package.py` L76), and `tools/check-fixture-sync.py` keeps it identical to the spec fixture. The fallback can therefore only hide a broken package, or read a table from an unrelated checkout higher up the directory tree.

## 3. Consequences

- No public API changes. No baseline or package version moves.
- Python raises `FileNotFoundError` instead of reading a spec file outside its package when the package data is missing.
- A typo in an operation name still reads as an illegal transition, as it did before.
- The Rust doc comment says the runtime does not read the fixture copy.

## 4. Rejected alternatives

- **Public helpers in Swift and Rust.** They add new public surface with no consumer.
- **A closed operation enum per flavor.** It is a major bump in Python and TypeScript.
- **An argument error for an unknown name.** It is a behavior break for a case the error message already exposes.
- **Keeping the Python fallback.** It masks a missing package file.
