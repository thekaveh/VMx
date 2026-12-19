# ADR 0413 — TypeScript command parameters are contravariant from 4.0

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (decision record; no chapter, conformance ID or behavior change)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.37, #1985, #1888, #690.

## 1. Context

A parameterized command has `canExecute(parameter)`, `execute(parameter)` and
`canExecuteChanged` (chapter 04 §1). In TypeScript it can also have
`blockedReason(parameter)` (ADR-0330). The interface is `ICommandOf<T>`, and the
shipped class is `RelayCommandOf<T>`.

TypeScript 3.x declares these types as follows:

- `ICommandOf<T>` (`langs/typescript/src/commands/types.ts`) has method
  declarations only: `canExecute`, `execute` and the optional `blockedReason`,
  plus the `canExecuteChanged` property. It has no variance annotation.
- `RelayCommandOf<T>` (`langs/typescript/src/commands/relayCommand.ts`)
  implements `ICommandOf<T>` and has no variance annotation. Its task lives in
  the private field `#core: RelayCore<[parameter: T]>`. The reason function of
  ADR-0330 is a constructor and builder parameter `(p: T) => string | null`.
- `CommandDoubleOf<T>` (`langs/typescript/src/testing/commandDoubles.ts`)
  returns `readonly T[]` from its `executions` getter.
- The published declarations (`langs/typescript/api/vmx.api.txt`) erase the
  private field to `#private;` and keep the method declarations. TypeScript
  checks the parameters of a method declaration in both directions
  (bivariantly). So consumers get a weaker check than VMx's own source.
- `useParameterizedCommand<T>(command: ICommandOf<T>, parameter: T, options?)`
  (`packages/react/src/useParameterizedCommand.ts`, PR #1981) is generic in `T`.
- Python declares its command protocol contravariant:
  `T = TypeVar("T", contravariant=True)` in
  `langs/python/src/vmx/commands/protocols.py`.

Every use of `T` in `ICommandOf<T>` and `RelayCommandOf<T>` is a parameter,
`blockedReason` included. So contravariance is the sound rule, and `in T`
type-checks. A study type-check (tsc 6.0.3, `--strict`, not in the repository)
showed that assigning a `RelayCommandOf<"light" | "dark">` to a
`RelayCommandOf<string>` compiles against the published declarations and fails
under `in T`. A study run of a widened copy executed `"sepia"` on a task for
`"light" | "dark"` and failed with a `TypeError`. A private TypeScript consumer
reports three casts of narrow commands to `RelayCommandOf<string>` (supplied
observation).

The annotation is a source break. A program that widens a command but passes
only values from the narrow set is correct, and it would stop compiling.
README §6.1 asks for a major version for a flavor's own source break. ADR-0009
accepts a 3.x minor-version break only when no correct program depends on the
old shape (§2.21 and the `HierarchicalVMConstructionContext` note). A TypeScript
4.0 major is already planned for two other source breaks: #1888 Part 2
(ADR-0009 §2.37) and #690.

## 2. Decision

TypeScript 4.0.0 declares `export interface ICommandOf<in T>` and
`export class RelayCommandOf<in T>`. TypeScript 3.x keeps the current
declarations. `CommandDoubleOf<T>` and `RelayCommandOfBuilder<T>` keep an
unannotated `T`.

ADR-0009 §2.48 records the deferred break. Sub-issue #2589 makes the code change
once `langs/typescript/package.json` reads `4.0.0`.

## 3. Consequences

- In 4.0, an implicit assignment of a narrow command to a wider one of the same
  type fails with TS2322. This holds for `RelayCommandOf` to `RelayCommandOf`
  and for `ICommandOf` to `ICommandOf`.
- An `as` cast still compiles, because the wide type is assignable to the narrow
  one.
- `useParameterizedCommand<T>` infers `T` from the command, and a
  `RelayCommandOf<T>` still passes to it. For an argument typed
  `ICommandOf<"light" | "dark">`, a `string` parameter fails with TS2345.
- The annotation does not cover a class assigned to the interface. A
  `RelayCommandOf<"light" | "dark">` assigned to an `ICommandOf<string>` still
  compiles, because TypeScript compares the class with the interface member by
  member and checks method parameters in both directions. For the same reason,
  `useParameterizedCommand` given a `RelayCommandOf<"light" | "dark">` and a
  `string` parameter infers `T` as `string` and compiles.
- The `vmx` API baseline gains `in` on the two declarations in 4.0. The
  `vmx-react` API baseline names `ICommandOf<T>` only as a use, so it does not
  change.
- Runtime behavior does not change. The other four flavors do not change.

## 4. Rejected alternatives

- `in T` in TypeScript 3.31.0, as an ADR-0009 3.x exception: it breaks correct
  programs in a minor version.
- Keeping the current declarations in every version: the published type stays
  weaker than the source class and than Python.
- `out T` (covariance): unsound. tsc reports TS2636 on `RelayCommandOf`, whose
  private task field takes `T` as a parameter.
- `in T` on `CommandDoubleOf<T>`: its `executions` getter returns
  `readonly T[]`, so tsc reports TS2636.
