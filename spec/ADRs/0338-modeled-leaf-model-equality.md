# ADR 0338 — Optional model equality for writable modeled leaves

- **Status:** Accepted (clarified by ADR-0483)
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (chapter 05 §3, §3.4 and §9; chapter 10 §4; `CVM-017`)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0048](0048-v3-form-vm-semantics.md),
  [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md) and
  [ADR-0282](0282-modeled-setter-commits-model-and-hint-together.md), #2183.

## 1. Context

The model setter of a writable modeled leaf compares the candidate with the
flavor's fixed default equality (chapter 05 §3 rule 2). TypeScript, C# and
Python give the caller no way to supply a different comparison. In TypeScript a
new model object with equal content is therefore announced again, and a caller
that needs a content comparison must compare the models by hand before the
assignment.

Swift already accepts a `modelEquals` closure, and Rust uses the model type's
`PartialEq`. The gap is confined to TypeScript, C# and Python. A private
production client compares each incoming model by hand for this reason (study
summarized in `spec/proposals/2026-11-15-registered-reactive-state.md` §8).

## 2. Decision

A writable modeled leaf accepts an optional model equality in TypeScript, C#
and Python, on the constructor, the options and the builder paths. The rules
apply in every flavor; §3.4 of chapter 05 states them in the specification.

1. The option is a function of two models returning a Boolean, called as
   `equals(current, candidate)`.
1. The setter calls it after the disposal guard (chapter 05 §3 rule 1) and
   before any assignment, once per admitted assignment. The call stays before
   the commit of `Model` and `ModeledHint` that ADR-0282 added, so `CVM-013`
   still holds.
1. When it returns true, the assignment is silent: the model, `ModeledHint`,
   notifications and `OnModelChanged` stay as they are.
1. When it returns false, chapter 05 §3 rule 3 applies unchanged.
1. Without the option each flavor keeps its default: TypeScript `===`, C#
   `EqualityComparer<M>.Default`, Python `==`, Swift `==` for an `Equatable`
   model or `_defaultModelEquals` otherwise.
1. Rust supplies the equality through `M`'s `PartialEq`, which every modeled
   `ComponentVm` requires. This follows the ADR-0048 §2.1 precedent: the model
   type's own equality is the override.
1. If the function throws, the exception reaches the caller of the setter, the
   model stays unchanged and nothing is announced (C#, Python and TypeScript;
   the Swift closure cannot throw; a panicking Rust `eq` unwinds before the
   model changes). This differs from ADR-0234 §2.3 rule 1, where a registered
   equality that throws counts as "not equal". The setter is not a registered
   node, and a throwing default `Equals` or `__eq__` already reaches the caller
   today. Chapter 24 reconciles the two when the model becomes a native node.
1. Construction, `RepublishModel` and the read-only variants do not call the
   option.

### Per-flavor shape

| Flavor     | Addition                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| TypeScript | `modelEquals?: (a: M, b: M) => boolean` in `ComponentVMOfInit<M>` and `ComponentVMOfOptions<M>`; builder step `modelEquals(fn)`. The function type is declared inline and not imported from `src/forms/`, because components must not depend on forms.                                                                                                                                                                                                                                                                            |
| C#         | `public Func<M, M, bool>? ModelEquals { get; init; }` on `ComponentVMOptions<M>`; builder step `ModelEquals(Func<M, M, bool> equals)`; a new protected constructor with no default values: `protected ComponentVMBaseOfM(string name, string hint, M initialModel, Func<M, string> modeledHinter, Func<M, M, bool>? modelEquals, Action<M>? onModelChanged, IMessageHub hub, IDispatcher dispatcher, Action? onConstruct, Action? onDestruct, bool background)`. A null `modelEquals` means `EqualityComparer<M>.Default.Equals`. |
| Python     | keyword `model_equals: Callable[[M, M], bool] \| None = None` on `__init__` and `create`; builder step `model_equals(fn)`                                                                                                                                                                                                                                                                                                                                                                                                         |
| Swift      | No source change. `modelEquals` already exists on the initializer, `ComponentVMOfOptions` and the builder.                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Rust       | No source change. The model type's `PartialEq` is the equality (rule 6).                                                                                                                                                                                                                                                                                                                                                                                                                                                          |

Swift and Rust gain only conformance tests, which pin the behavior they already
have.

## 3. Consequences

- The C# constructor is new and has no defaults, so no existing call resolves to
  it. Every shipped constructor and signature stays (`PublicAPI.Shipped.txt`);
  the API baselines list additions only.
- Chapter 05 §3 rule 2 names the configured equality rather than the flavor's
  fixed `==`, and §3.4 is the normative home of rules 1 to 8.
- Chapter 05 §9 maps `CVM-017` to §3 and §3.4, and chapter 10 §4 lists the
  default equality of the option.
- `CVM-017` checks that the option receives `(current, candidate)`, that an equal
  candidate is silent, and that a different model notifies once per channel.

## 4. Rejected alternatives

- **A Rust closure step:** rule 6 already makes the model type's `PartialEq` the
  override (the ADR-0048 §2.1 precedent).
- **Equality options on composites, forms and read-only variants:** a read-only
  variant never assigns the model (rule 8), and the other variants are outside
  this decision.
