# ADR 0404 — The Python HierarchicalVMBuilder requires vm_factory

- **Status:** Accepted
- **Date:** 2026-12-17
- **Spec version:** 3.30.0 (chapter 18 §2.1, HIER-015; no version bump in this change)
- **Related:** [ADR-0035](0035-builder-audit-followthrough.md), [ADR-0231](0231-python-hub-type-parameter-default.md),
  #1592.

## 1. Context

Python `HierarchicalVMBuilder[TModel, TVM].build()` declares the return type `TVM`. Without `vm_factory` it built a
plain `HierarchicalVM` and returned it typed as `TVM`. A builder annotated with a subclass therefore returned an object
that is not that subclass, `mypy --strict` reported nothing, and the first access to a subclass member raised
`AttributeError`. C#, TypeScript and Swift already require the VM factory, and their `HIER-015` tests cover the missing
factory. Rust has no VM factory.

## 2. Decision

Python `HierarchicalVMBuilder.build()` requires `vm_factory`, and the fallback to `HierarchicalVM` is removed. A missing
factory raises `BuilderValidationError` with `missing_field == "vm_factory"`, after the model, children factory and
services checks. A caller that wants plain nodes passes `.vm_factory(HierarchicalVM)`. Chapter 18 §2.1 states the rule
for the four flavors that have a VM factory, and `HIER-015` gains the missing-factory case.

Owner decision, 2026-12-13: accepted.

## 3. Consequences

- A source break in Python. Migration: add `.vm_factory(HierarchicalVM)` for plain nodes. The next Python release is
  already a major version (ADR-0231), so no separate version change is needed.
- `build()` can only return what the typed factory returns, so the declared `TVM` holds.
- The public API listing does not change; no other flavor changes.

## 4. Rejected alternatives

- Reject the omission only at type level: no run-time protection, and it adds a second builder class and self-typed
  setters to the public surface.
- Keep the default and document it: the type checker keeps approving code that fails at run time.
- Infer the class from `__orig_class__`: `dataclasses.replace` drops the subscripted type arguments, so `build()` cannot
  read `TVM`.
