# ADR 0328 — TypeScript builder entries infer their type arguments

- **Status:** Accepted
- **Date:** 2026-12-11
- **Spec version:** 3.30.0 (chapter 10 §2)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md) §3-§4,
  [ADR-0055](0055-v3-positional-options-construction.md), #1584.

## 1. Context

A generic builder entry fixes its type arguments at the call. A TypeScript call
infers them from explicit type arguments or from its value arguments, and a later
setter such as `.model(note)` cannot change them. Thirteen generic static
`builder()` entries of the TypeScript flavor take no argument. A caller who omits
the type arguments compiles without an error and widens: a leaf built as
`ComponentVMOf.builder().model(note)` is a `ComponentVMOf<unknown>`, and a
composite, group or aggregate holds `ComponentVMBase` children. The options factory `ComponentVMOf.create(options)`
infers the model type from its `model` field, so the typed path exists beside the
silent one.

The other flavors do not widen. C# and Swift bind the type arguments on the class
(`ComponentVM<M>.Builder()`, `ComponentVMOf<M>.builder()`), so omitting them is a
compile error. Python's `mypy --strict` reports a bare
`ComponentVMOf.builder().model(Note())` as `expected "Never"`, and
`ComponentVMOf[Note].builder()` binds the type. Rust infers the type from the later
`.model(...)` in the same expression.

## 2. Decision

Each of the 13 generic builder entries takes one optional argument per setter that
carries a type argument, in the setter's order and with that setter's parameter
type. A passed argument is given to its setter, so the result equals calling the
setters on the empty builder, and the compiler infers the type arguments from the
argument:

- `ComponentVMOf.builder<M>(model?: M)` and `ReadonlyComponentVMOf.builder<M>(model?: M)`.
- `CompositeVM.builder<VM>(children?: () => Iterable<VM>)` and
  `GroupVM.builder<VM>(children?: () => Iterable<VM>)`.
- `CompositeVMOf.builder<M, VM>(childrenModels?: () => Iterable<M>, childModelToChildViewModel?: (m: M) => VM)`.
- `AggregateVM1.builder<VM1>(component1?)` through `AggregateVM6.builder<VM1 … VM6>`,
  with one optional `componentN?: () => VMN` per component.
- `FormVM.builder<TM>(initial?: TM)`.
- `RelayCommandOf.builder<T>(task?: (p: T) => void)`.

The entries tell a passed argument from an absent one by the argument count, never
by `=== undefined`, because a model type may include `undefined`.
`ComponentVMOf.builder<string | undefined>(undefined)` sets the model to
`undefined`, and `ComponentVMOf.builder<string | undefined>()` leaves the model
unset, so `build()` reports the missing field. Explicit type arguments keep
compiling, and a call without arguments behaves as before.

This is a TypeScript idiom within ADR-0006 §3: the flavor's type system infers a
type from value arguments, so the entry takes the values that carry the types, as
`create()` already does (ADR-0055). A divergence beyond casing needs a record under
ADR-0006 §4, which this ADR provides. The other four flavors need no change (§1).

## 3. Consequences

- The TypeScript API listing (`langs/typescript/api/vmx.api.txt`) changes on the 13
  `builder` declarations. Every existing call site compiles unchanged, and builder
  behavior and validation do not change.
- The optional parameter accepts an explicit `undefined` for any type argument, as
  TypeScript optional parameters do. `ComponentVMOf.builder<Note>(undefined)`
  therefore compiles and builds a leaf whose model is `undefined`. The typed forms
  are `ComponentVMOf.builder(note)` and `ComponentVMOf.builder<Note>().model(note)`.
- No conformance ID is added. The form exists only in TypeScript, and a conformance
  ID needs a test stub in every catalog-complete flavor (AGENTS.md §2). The type
  test is `langs/typescript/tests/unit/builderInference.test.ts`, and the
  getting-started page shows the leaf form in a checked snippet.
- `CompositeVMOf.builder` infers `VM` only from its second argument. A caller who
  passes `childrenModels` alone gets `M` and leaves `VM` at its constraint.

## 4. Rejected alternatives

- **Overloads for each arity.** Each overload keeps its parameters exact, so
  `builder<Note>(undefined)` would not compile. The 13 entries would need 42 public
  overload lines, 27 of them for the six aggregates, in place of 13 signatures.
- **A rest tuple, `...args: [] | [model: M]`.** It types each entry exactly in one
  signature. The aggregate form would need a union of seven tuples, and the
  implementation would branch on the length and index into it, which reads worse
  than the optional form.
- **A new entry such as `ComponentVMOf.of(model)`.** It adds a third construction
  path beside `builder()` and `create()`, the kind of parallel path that ADR-0327
  disposes of in other flavors.
- **Testing `=== undefined` instead of the argument count.** It drops an explicit
  `undefined` model, which the model type may legitimately include.
- **Staged or type-state builders.** Out of scope; tracked in #375.
