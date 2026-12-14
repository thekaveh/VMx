# ADR 0345 — TypeScript typed capability check, and no capability projection

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (no chapter changes)
- **Related:** [ADR-0010](0010-capability-micro-interfaces.md) (capability interfaces), [ADR-0057](0057-v3-capability-micro-interface-granularity.md) (granularity), [ADR-0059](0059-swift-leaf-area-divergences.md) (Swift capability conformance), #1644 (no labelled-action record), #1768 (spec 14 and registry docs).

## 1. Context

Spec 14 §4 tells a consumer to test each capability and build an action list
from the ones it has. In TypeScript, `hasCapability` returns `boolean`, so a
consumer that needs the interface after the check must cast. The notes showcase
declared eleven local `...Shape` interfaces that repeat the exported capability
interfaces, and cast after each check. A cast hides a mismatch between a
declared name and the real methods until run time.

The other flavors already narrow with language type tests: C# `is`, Python
`isinstance`, Swift `as?` and Rust trait bounds. Only TypeScript's nominal
marker (`langs/typescript/src/capabilities/registry.ts`) loses the type, because
TypeScript interfaces are structural.

A shipped function that projects a view-model into its commands would choose
labels, order, ownership and argument rules. Those are application choices. The
showcase reuses `note.saveCommand` and `note.deleteCommand`, which carry a
confirmation decorator, for the generic CRUD capabilities, and skips the
capabilities that need an argument. #1644 declines a labelled-action record, so
a projected command would arrive unlabelled, and no caller could render it alone.

## 2. Decision

1. TypeScript adds `CapabilityMap`, which maps each of the 22 `CapabilityName`
   values to its interface. A generic interface maps to its `<unknown>` form.
1. TypeScript adds `asCapability(obj, name): CapabilityMap[K] | undefined`. The
   registry marker decides, as it does for `hasCapability`. A shape without the
   marker returns `undefined`.
1. `hasCapability` keeps its `boolean` signature and gets no type predicate. A
   predicate would narrow the `else` branch of a shaped but unmarked object to
   `never`, and would change the narrowing in `langs/typescript/src/tree/walk.ts`.
1. VMx ships no capability-to-command projection in any flavor. A consumer writes
   the loop itself, as spec 14 §4 shows. Spec 14 is unchanged.
1. `asCapability` and `CapabilityMap` are TypeScript-only. The other flavors need
   no addition, because their language type tests already narrow.
1. The capability set, `hasCapability`, `declareCapabilities` and CAP-020 are
   unchanged. No conformance ID is added.

## 3. Consequences

- A TypeScript consumer gets the typed interface of a declared capability with
  no cast and no local shape. The notes showcase drops its eleven local shapes.
- A shaped object without the marker still reports no capability, through both
  `hasCapability` and `asCapability`.
- The API baseline gains two declarations. Under CONTRIBUTING §2.8 an added
  declaration is a minor change, which the unreleased 3.31.0 source version
  already is.
- Consumers who want a command list write the loop in a few lines per capability,
  and choose their own labels, order and argument rules.
- `IFilterable<T>` maps to `IFilterable<unknown>`. A typed predicate assigned to
  `filter` is rejected at compile time, so the check does not hide a parameter
  mismatch.

## 4. Rejected alternatives

- **A type predicate on `hasCapability`.** It narrows the `else` branch of a
  shaped but unmarked object to `never`, and it changes narrowing in
  `tree/walk.ts`. A separate accessor avoids both.
- **A shipped projection, such as `capabilityCommands(vm)`, in five flavors.**
  The order, labels, ownership and argument rules differ per application. The
  projection would add a five-flavor surface and new `CAP` IDs for a loop that
  an application writes in a few lines per capability.
- **Mapping generic interfaces with `any`.** `no-explicit-any` forbids it, and
  it would let a typed predicate be assigned to `IFilterable.filter` unchecked.
