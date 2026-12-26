# 6.2.4. Aggregate Family

## 6.2.4.1. When To Use It

Use `AggregateVM1` through `AggregateVM6` when the parent owns a fixed set of
heterogeneous children and each slot has a stable semantic role: workspace
shells, multi-pane roots, dashboards, or status bundles.

This is the right primitive when "component 1" and "component 2" mean different
things and variable-length child lists would weaken the contract.

<img src="../../../assets/diagrams/aggregate-family.svg" alt="Aggregate Family Map" class="vmx-diagram" />

<p>
  <a href="../../../assets/diagrams/aggregate-family.html">HTML</a>
  &middot;
  <a href="../../../assets/diagrams/aggregate-family.svg">SVG</a>
  &middot;
  <a href="../../../assets/diagrams/aggregate-family.png">PNG</a>
</p>

## 6.2.4.2. Shape And Ownership

An aggregate is a component-shaped parent with named child slots:

- `Component1` is always present on every arity.
- Higher arities add `Component2` through `Component6`.
- Each slot is populated lazily through a factory on every `construct()`. The
  factory must return a new, unowned instance on each call. `destruct()` keeps
  the slot and its parent link, so the next `construct()` refuses an instance
  that the factory held (spec 08 §2, ADR-0445).

The explicit arity surface is deliberate. VMx keeps `AggregateVM1` through
`AggregateVM6` rather than a variadic abstraction so every flavor preserves the
same compile-time slot contract.

Aggregate slots are fixed ownership positions. All factories are evaluated and
validated before any existing slot is overwritten. A duplicate identity, an
already-owned component, or an ownership cycle rejects the population without
changing prior slots. A populated aggregate child cannot be transferred into a
mutable container because that would leave an invalid empty slot.

## 6.2.4.3. Lifecycle And Messaging

Construction and destruction cascade through the slot children:

1. slot factories run during `construct()`
1. each populated child is constructed
1. the aggregate reaches `Constructed` only after every child does

Rust background-child settling follows the shared container rule in
[ViewModel Families](index.md#6213-lifecycle-and-messaging).

Each population commits every slot together and then publishes one
property-changed message per slot (`Component1`, `component_1`, `component1`,
and so on). Every `construct()` replaces the slots from their factories, so a
slot instance read before a `construct()` is disposed after it (Rust: lazy slots
only).

Reconstruction is transactional across every slot. VMx creates and validates
all candidates before disposing old slots. It continues cleanup after a slot
failure, remembers the first failure, and then either commits every viable
candidate together or disposes them all if the aggregate became terminal.
Factory or ownership preflight failure leaves all old slots and parent links
unchanged. Concurrent disposal disposes no slot before this decision, so it
never observes a half-replaced aggregate.

## 6.2.4.4. Cross-Language Surface

| Concept              | C#                  | Python              | TypeScript          | Swift               | Rust                |
| -------------------- | ------------------- | ------------------- | ------------------- | ------------------- | ------------------- |
| Arity-6 type         | `AggregateVM6<...>` | `AggregateVM6[...]` | `AggregateVM6<...>` | `AggregateVM6<...>` | `AggregateVm6<...>` |
| Slot builder setters | `Component1(...)`   | `component_1(...)`  | `component1(...)`   | `component1(...)`   | `component_1(...)`  |
| Slot property        | `Component1`        | `component_1`       | `component1`        | `component1`        | `component_1()`     |

## 6.2.4.5. Example

- `C#`: `AggregateVM6<...>.Builder().Name("workspace").Services(hub, dispatcher).Component1(() => new NotebooksVM(...)).Component2(() => new NotesVM(...)).Build()`
- `Python`: `AggregateVM6Builder[...]().name("workspace").services(hub, dispatcher).component_1(lambda: NotebooksVM(...)).component_2(lambda: NotesVM(...)).build()`
- `TypeScript`: `AggregateVM6.builder<...>().name("workspace").services(hub, dispatcher).component1(() => new NotebooksVM(...)).component2(() => new NotesVM(...)).build()`
- `Swift`: `try AggregateVM6<...>.builder().name("workspace").services(hub: hub, dispatcher: dispatcher).component1 { NotebooksVM(...) }.component2 { NotesVM(...) }.build()`
- `Rust`: `AggregateVm6::<...>::builder().name("workspace").services(hub, dispatcher).component_1(|| NotebooksVm::new(...)).component_2(|| NotesVm::new(...)).build()?`

To keep members that you create once across construct cycles, do not use an
aggregate with slot factories. Own the members in a component view-model with
the child-transition and member-disposal helpers
([Children Of A Leaf View-Model](component-family.md#6237-children-of-a-leaf-view-model)),
or use a `GroupVM` when the members are homogeneous. In Rust, `AggregateVmN::new`
and `with_services` take the members as values, and their slots keep them on
every construct.

The Notes Workspace shells in C#, Python, TypeScript and Swift keep their six
panes in an `AggregateVM6` that a component root owns as a member (ADR-0162). The
Rust TUI companion builds its `AggregateVm6` with `AggregateVm6::new`.

Rust implements the same aggregate type and builder shape.

## 6.2.4.6. Common Pitfalls

- Using an aggregate when the child set is variable or homogeneous. Prefer
  `CompositeVM` or `GroupVM`.
- Expecting slot factories to run at build time. They run at construct time.
- Returning a held instance from a slot factory. The next `construct()` after a
  `destruct()` refuses it, because the aggregate still owns it.
- Passing a component that is still owned by a composite or group. Remove it
  explicitly before returning it from an aggregate factory.
- Flattening semantic slots into a list and losing explicit ownership names.
- Treating slot children as selectable peers. Aggregates own structure, not a
  `Current` selection slot.

## 6.2.4.7. Related Primitives

- [Component Family](component-family.md)
- [Composite Family](composite-family.md)
- [Hierarchical Family](hierarchical-family.md)
- [Builders, Collections & Tree Utilities](../builders-collections-tree-utilities.md)
