# ADR 0465 — `ViewModelType` is a descriptive tag, and the C# component base supplies `Component`

- **Status:** Accepted
- **Date:** 2026-12-23
- **Spec version:** 3.30.0 (chapter 01 §1 and §1.3; chapter 18 §2; chapter 23 §2; `HIER-053`,
  `ARES-022`)
- **Related:** [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0009](0009-cross-flavor-divergence-catalogue.md),
  [ADR-0018](0018-flat-vm-hierarchy-vs-old-chain.md), [ADR-0028](0028-hierarchical-vm.md), #1654,
  #2789.

## 1. Context

Each component view-model reports a `Type`, one of the five members of `ViewModelType`
([chapter 01 §1.3](../01-concepts.md)). The spec did not say what the value is for, or what a
tree node and an `AsyncResourceVM` report. The table of chapter 01 has nine families, and the
enum has five members.

No library code reads the value to decide anything, in any flavor. The forwarding decorators
pass it on, and the inspector example prints it. The TypeScript devtools and the test kits do
not read it.

Every flavor already reported `Component` for a tree node and for an `AsyncResourceVM`, with
one gap. In C#, `ComponentVMBase.Type` was abstract, and `HierarchicalVM` declared none. So
each C# leaf and each C# node class wrote a member that nothing reads.

Chapter 01 also said that every VM is a `ComponentVM`. `FormVM` is not one in any flavor.

## 2. Decision

1. `ViewModelType` describes the structural kind of a view-model. No library behavior depends
   on it. The enum keeps its five members.
1. A view-model that is not a read-only component, aggregate, group or composite reports
   `Component`. A `HierarchicalVM` node (`HIER-053`) and an `AsyncResourceVM` (`ARES-022`) do.
1. A forwarding decorator reports the value of the view-model that it wraps. An author can
   still report another value, with the modeled builder or with an override.
1. The C# component base now supplies `Component`, as the Swift base and the Rust component
   core do. The next table shows each flavor.
1. `FormVM` is an edit coordinator, not a component. It is not a tree node, and it has no
   `Type`. Rust `FormVm::view_model_type()` stays, and returns `Component`.

| Flavor     | Where the `Component` default comes from                                          |
| ---------- | --------------------------------------------------------------------------------- |
| C#         | `ComponentVMBase.Type`, now `virtual`                                             |
| Python     | `ComponentVM`, `ComponentVMOf`, `HierarchicalVM` and `AsyncResourceVM`, unchanged |
| TypeScript | the same four classes in 3.x; `ComponentVMBase` from 4.0                          |
| Swift      | `ComponentVMBase.type`, unchanged                                                 |
| Rust       | the component core and the builder, unchanged                                     |

## 3. Consequences

- A C# leaf or node class needs no `Type` member. An existing override still compiles, and an
  assembly that was compiled against the abstract member still runs. No override is removed
  here.
- A TypeScript 3.x subclass of `ComponentVMBase` still declares the getter. ADR-0009 §2.50
  records the difference, and #2789 changes it in TypeScript 4.0.
- Python exports `ComponentVMBase` as a type bound, and its `type` stays abstract. A leaf
  derives from `ComponentVM` or `ComponentVMOf`, which define it. A concrete default there
  breaks no source, so a minor release can add it.
- No value that a view-model reports changes.

## 4. Rejected alternatives

- **New enum members for a tree node, an async resource and a form.** A new member breaks the
  exhaustive `match` of a Rust consumer and the exhaustive `switch` of a Swift one, for a tag
  that nothing reads.
- **Deprecate or remove `ViewModelType`.** That breaks released API in every flavor.
- **The TypeScript default in 3.x.** A subclass that declares the getter without `override`
  no longer compiles under `noImplicitOverride` (TS4114), and one that declares `type` as a
  property does not compile either (TS2610).
