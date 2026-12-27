# 08 — AggregateVM

`AggregateVM<VM1..VMN>` is a fixed-arity tuple of heterogeneous component VMs. VMx
ships arities 1 through 6 (`AggregateVM1` through `AggregateVM6` — see ADR-0007 and ADR-0034).

The explicit per-arity surface (`AggregateVM1`…`AggregateVM6`, each with its own
typed `ComponentN` accessors and builder) is **deliberate**, not boilerplate to be
collapsed: it is the accepted cost of compile-time arity-typed safety with uniform
cross-flavor parity, given that C# has no variadic generics and Python's supported
floor predates `TypeVarTuple`. A tuple/variadic single-class rewrite is rejected;
future arities follow the ADR-0034 precedent (one additive class per minor bump).
See [ADR-0058](ADRs/0058-v3-hold-explicit-aggregate-arity-surface.md).

## 1. Members (arity N)

```
AggregateVMN<VM1..VMN> : IComponentVM:
    # IComponentVM members:
    Name, Hint, Type=Aggregate, IsCurrent, IsConstructed, Status,
    SelectCommand, DeselectCommand, SelectNextCommand, SelectPreviousCommand, ReconstructCommand,
    can_construct/construct/..., can_select/select/...

    # Aggregate-specific:
    Component1 : VM1
    Component2 : VM2   # only on arity ≥ 2
    Component3 : VM3   # only on arity ≥ 3
    Component4 : VM4   # only on arity ≥ 4
    Component5 : VM5   # only on arity ≥ 5
    Component6 : VM6   # only on arity ≥ 6
```

A child slot is populated by invoking a lazy factory at construct time. The factory
is provided via the builder:

```
AggregateVM3.Builder()
    .Name("...").Hint("...")
    .Services(hub, dispatcher)
    .Component1(() => MyComponentVM1.Build(...))
    .Component2(() => MyComponentVM2.Build(...))
    .Component3(() => MyComponentVM3.Build(...))
    .Build()
```

## 2. Construction

Every `construct()` runs the **population transaction**: the first
`construct()`, a `construct()` after `destruct()`, and the construct phase of
`reconstruct()` (§4). The aggregate:

1. Invokes every slot factory. Each result is a **candidate**: a child that is
   not yet in a slot.
1. Checks every candidate against the ownership rules below before any slot
   changes.
1. Disposes the previous slot instances, if any, in slot order (§4 states the
   failure rules of this cleanup).
1. **Commits** the candidates together: stores each one in its slot, makes the
   aggregate its parent, and publishes one `PropertyChangedMessage("ComponentN")`
   per slot (`AGG-004`).
1. Calls `construct()` on each child. Without `Background(true)`, a child's
   `construct()` completes before it returns. With `Background(true)`, it
   returns at once, and the aggregate waits on status for the child to settle
   (chapter 02 §6, chapter 11 §4).
1. Transitions to `Constructed` and emits its own status message.

A slot instance read before a `construct()` is therefore `Disposed` after its
commit, and the slot holds a new instance (`AGG-010`, ADR-0493). In Rust, the
transaction replaces the lazy slots only, which come from the builder's
factories. An eager slot, from `new` or `with_services`, keeps its value and is
never disposed by a population (ADR-0226).

The order in which the slots are populated and constructed is unspecified.
The reference implementations in all five active flavors drive them
sequentially. Composites and groups instead start factory-populated children
during population (chapter 02 §6, ADR-0299).

Aggregate slots are fixed ownership positions rather than mutable membership.
A component factory that returns a component already owned by any composite,
group, or aggregate MUST fail before overwriting that component's `Parent`.
A factory or preflight failure leaves every slot and parent link unchanged,
because no slot changes before the commit. Consumers must explicitly remove a
component from a mutable parent before supplying it to an aggregate; a component
cannot be transferred out of an existing aggregate because doing so would leave
an invalid empty slot.
A factory that returns a view-model that another view-model registered as its
member (chapter 02 §7.1) fails the same way, with the same error.

A population fails before its commit when a slot factory throws or when the
reservation or ownership preflight refuses it. The failed population disposes
each candidate that it built and that nobody owns (ADR-0224). It skips a
candidate that has a parent, a candidate that another view-model registered
as its member, a candidate that another ownership transaction holds, and a
candidate that is an owner on the aggregate's ancestor chain. It disposes each
canonical ownership identity once. The cleanup is best-effort:
a disposal failure does not replace the population's failure, which
propagates. Swift factories cannot throw, so Swift applies the rule to a
refused preflight only. A Rust factory fails by panicking: Rust applies the rule to a refused preflight
and to a panicking slot factory, and the panic then resumes (ADR-0288). In Rust, only a lazy slot builds a fresh
candidate; an eager slot keeps its existing value and is never disposed by the
cleanup (ADR-0226).

## 3. Destruction

`destruct()`:

1. Invokes `destruct()` on each `ComponentN` slot.
1. Waits for every child to reach `Destructed`.
1. Transitions to `Destructed`.

The walk skips a slot that is `Disposed` (chapter 02 §6, ADR-0189). An
aggregate that holds a slot that was disposed directly therefore still
destructs and reconstructs. Its next `construct()` replaces the slot from the
slot factory, as every construct does.

As with `construct()`, the order is unspecified and the reference
implementations drive the slots sequentially.

## 4. Reconstruction transactions

`reconstruct()` runs the §2 population transaction in its construct phase. The
rules below hold for every population that has previous slots, so also for a
`construct()` after `destruct()`:

1. Every replacement factory runs and every candidate passes duplicate,
   ownership, and cycle preflight before any previous slot is disposed.
1. Previous slots are disposed in slot order. Cleanup continues after a
   disposal failure and retains the first failure for propagation.
1. If cleanup leaves the aggregate viable, all replacement candidates commit
   together, remain `Destructed`, acquire the aggregate parent, and publish one
   property change per slot before the first cleanup failure is propagated.
1. If re-entrant or concurrent disposal makes the aggregate terminal, every
   candidate is disposed and no slot is committed. A concurrent external
   `dispose()` waits for the active reconstruction transaction before taking
   its terminal slot snapshot.

A factory/preflight failure occurs before cleanup and therefore preserves the
existing slots and parent links exactly. The failed population disposes its
unowned candidates under the §2 rule (ADR-0224), and no candidate commits.
Cleanup failures do not roll back already-disposed previous slots; candidate
commit is the stable recoverable state unless terminal disposal won. This
contract is flavor-neutral even where the disposal surface cannot throw: such
flavors still perform the same cleanup and commit-or-terminal-abort steps.

## 5. Disposal

`dispose()` invokes `dispose()` on each `ComponentN` slot. For a dispose that
is not foreign, it does so before the aggregate itself transitions to
`Disposed`. This mirrors the depth-first cascade specified by LIFE-013 for
`CompositeVM` / `GroupVM`: child `Disposed` transitions are observed before the
aggregate's own. For a foreign dispose, the aggregate publishes `Disposed`
first, waits for its admitted hook, and then disposes the slots before its
subclass dispose hook (chapter 02 §7, ADR-0179). The order across slots is
unspecified.

## 6. Selection

The aggregate itself can be selected (via its parent's `Current`), and like any other
`IComponentVM` it exposes `SelectCommand`, `DeselectCommand`, `SelectNextCommand`, and
`SelectPreviousCommand` for navigation within its own parent. The individual `ComponentN`
slots, however, are not selectable — they are the aggregate's fixed structure, not
navigable peers, so there are no `select_component` / `deselect_component` methods.

## 7. Arity rationale

ADR-0007 documents why arities 1–5 were the original supported range, and
ADR-0034 extends the cap to 6. For more than 6 heterogeneous children,
prefer `CompositeVM<VM>` or `GroupVM<VM>` with a heterogeneous-base-type
`VM`, or compose multiple aggregates.

## 8. Conformance

Chapter 12 §10 holds the `AGG` IDs, and §30 holds the `DISP` IDs. The table
maps each ID to the rules of this chapter, and chapter 12 states the behavior
of each ID.

| IDs                  | Rules                                                                     |
| -------------------- | ------------------------------------------------------------------------- |
| `AGG-001`..`AGG-004` | §1 members, §2 construction                                               |
| `AGG-005`            | §3 destruction                                                            |
| `AGG-006`            | §2 construction, §3 destruction (ADR-0034)                                |
| `AGG-007`            | §4 reconstruction transactions (ADR-0125)                                 |
| `AGG-008`            | §2 construction, §4 reconstruction candidate cleanup (ADR-0224, ADR-0226) |
| `AGG-009`            | §2 construction: a registered member (ADR-0407)                           |
| `AGG-010`            | §2 construction: every construct replaces the slots (ADR-0493)            |
| `DISP-001`           | §5 repeated aggregate disposal                                            |

Focused aggregate regression tests in all five flavors cover factory
preflight rollback, candidate commit, and concurrent terminal abort. Throwing
and result-based flavors also cover first-error propagation. Swift's disposal
surface is intentionally nonthrowing.

Swift slot factories (`() -> C`) cannot throw, so the factory-failure branch
of §4 does not occur in Swift. Preflight failures behave as in the other
flavors, and §2 applies the candidate cleanup to them.
