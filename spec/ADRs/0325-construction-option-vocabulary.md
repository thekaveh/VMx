# ADR 0325 — View-model constructors take the builder's option names

- **Status:** Accepted
- **Date:** 2026-12-10
- **Spec version:** 3.30.0 (chapter 10 §3 and §7.1; no conformance ID)
- **Extends:** [ADR-0055](0055-v3-positional-options-construction.md). Related:
  [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0079](0079-maintenance-parity-clarifications.md),
  [ADR-0112](0112-options-factories-retain-partial-services.md),
  [ADR-0236](0236-members-registered-with-an-owner-and-owner-scoped-injection.md),
  #1586, #1588, #1589 and #1593.

## 1. Context

A flavor is one of the five implementations: C#, Python, TypeScript, Swift and Rust.
A view-model (VM) has three construction paths. The first is the constructor, which
subclasses call. The second is `create()`, a one-call options factory (chapter 10 §7,
ADR-0055). The third is the fluent builder (chapter 10 §1 to §6).

Python, TypeScript and Swift name the constructor options differently from the
builder and `create()`:

| Option                   | Old constructor name (Python / TypeScript / Swift)          | Builder and `create()` name                                      |
| ------------------------ | ----------------------------------------------------------- | ---------------------------------------------------------------- |
| Model                    | `initial_model` / `initialModel` / `initialModel:`          | `model`                                                          |
| Children source          | `children_factory` / `childrenFactory` / `childrenFactory:` | `children`                                                       |
| Initial selection        | `current_selector` / `currentSelector` / `currentSelector:` | `current`                                                        |
| Modeled-composite mapper | `child_model_to_child_vm` (Python only)                     | `child_model_to_child_view_model` / `childModelToChildViewModel` |
| Aggregate slot           | `factory1` / `factory1` / `factory1:`                       | `component_1` / `component1`                                     |

Without a children source, the composite and group constructors build an empty
container. The builder and `create()` raise `BuilderValidationError` for a missing
`children`.

C# constructors of these types are not public, and Rust constructors are positional
and already name `model` and `component1`, so neither flavor is affected.

The options type of each flavor requires some fields at compile time:

| Flavor                | Required in the options type                     | Checked at run time (`BuilderValidationError`) |
| --------------------- | ------------------------------------------------ | ---------------------------------------------- |
| C#                    | none (`Model` has a `default!` initializer)      | `Name`, `Hub`, `Dispatcher`, `Children`        |
| Python `create()`     | `model` (keyword without default)                | `name`, `hub`, `dispatcher`, `children`        |
| TypeScript `create()` | `name`, `hub`, `dispatcher`, `model`, `children` | the same fields again, for JavaScript callers  |
| Swift options         | `model`                                          | `name`, `hub`, `dispatcher`, `children`        |
| Rust options          | `hub`, `dispatcher`                              | `name`, `model`, `children`                    |

A consumer that moves between the paths must translate the names. `member()` (ADR-0236)
passes its options to the constructor in TypeScript and Python, so its keys would
differ from the `create()` keys.

## 2. Decision

1. **Vocabulary.** Every public constructor (initializer) of `ComponentVM<M>`,
   `ReadonlyComponentVM<M>`, `CompositeVM<VM>`, `CompositeVM<M, VM>`, `GroupVM<VM>` and
   `AggregateVM1` to `AggregateVM6` uses the builder's names: `model`, `children`,
   `current`, `childModelToChildViewModel`, and `component1` to `component6`. Python
   spells them `child_model_to_child_view_model` and `component_1` to `component_6`.
   Each old name stays as a deprecated alias. Python removes the aliases in the major
   release after the one that ships the warning. TypeScript removes them in 4.0.0, and
   Swift in 5.0.0. C# and Rust need no change.
1. **Absent children.** A constructor without a children source builds a
   `CompositeVM<VM>` or `GroupVM<VM>` with no children. This is today's behavior, now
   specified. The builder and `create()` keep requiring `Children`.
1. **Type-required fields.** No flavor changes which options fields its type system
   requires. Chapter 10 §7.1 states that a missing field raises
   `BuilderValidationError` only when the flavor's options type lets a caller omit that
   field. `BLD-006` keeps its text, and no conformance ID is added.
1. **Swift.** Swift initializers follow the same names, with the same deprecation.

## 3. Consequences

- A constructor's option names equal the builder's names, so `member()` options,
  `create()` options and the builder share one vocabulary.
- The old names keep working and warn. No released subclass breaks before the flavor's
  removal version.
- This ADR changes no code, test, API baseline, version or CHANGELOG. The per-flavor
  sub-issues change the constructors after it lands.

## 4. Why

- The builder names are already shared. The builders and `create()` of all five flavors
  use them, and so do the C# options records (`Model`, `Children`, `Current`) and the
  Rust options structs and positional constructors (`model`, `component1`).
- Only constructor names equal to the builder names give one vocabulary across
  `member()`, `create()` and the builder (ADR-0236).
- Subclasses call the constructors, and both notes-showcase flagships use the old names.
  A deprecated alias breaks no released code, and #1586 deprecates its duplicate paths in
  the same way.
- Prototypes of the alias patterns pass. In Python, `@overload` stubs keep `mypy --strict`
  checking the required fields, and an old stub plus a run-time `DeprecationWarning` marks
  the old names; the full suite passes (2557 tests). In TypeScript, overloaded
  constructors keep `ConstructorParameters` on the new signature, which ADR-0236 needs;
  `@typescript-eslint/no-deprecated` flags only old-name calls, and the full suite passes
  (2203 tests).
- The constructor is the subclass path, and a subclass can attach its own children.
  Changing the builder rule would change `BLD-002` and `BLD-006` in five flavors.
- A Python keyword without a default raises `TypeError` before validation. That would
  bypass the `BLD-006` `BuilderValidationError` path and ADR-0112. Making `Name`
  non-optional in C# or Swift options is a source break.

## 5. Rejected alternatives

- **Keep both vocabularies and document them.** `member()` options and `create()` options
  would keep different keys.
- **Rename the builders to the constructor names.** This changes the builders, the `BLD`
  tests, and the C# and Rust options of all five flavors.
- **Remove the old names now.** A source break for released subclasses, with no gain
  before each flavor's major version.
- **Make `children` optional on the builder and `create()`.** This changes `BLD-002` and
  `BLD-006` in five flavors, and no consumer asked for it.
- **Make the constructor require `children`.** This breaks subclasses that attach children
  later, and `member(CompositeVM, { name })`.
- **Type-require `name`, `hub` and `dispatcher` on Python `create()`.** Python would raise
  `TypeError` before builder validation (see Why).
- **A new `BLD` conformance ID for constructor names.** Names follow each flavor's idiom
  (ADR-0006), the C# constructors are not public, and the Rust constructors are positional.

Decided in the readiness revision of 2026-12-03; the owner confirms or changes it when
reviewing this ADR in the pull request.
