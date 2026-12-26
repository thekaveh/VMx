# ADR 0481 — A forwarding decorator is a `read` source of its own

- **Status:** Accepted
- **Date:** 2026-12-25
- **Spec version:** 3.30.0 (decision record; chapter 24 states the rule when the
  flavors land)
- **Clarifies:** [ADR-0234](0234-registered-reactive-state-with-tracked-dependencies.md)
  §2.5 rule 3. Related:
  [ADR-0124](0124-canonicalize-forwarding-ownership-and-callback-boundaries.md),
  [ADR-0221](0221-forwarding-decorators-notify-through-the-wrapped-component.md), #3100.

## 1. Context

`read(source, name)` follows a property that a view-model announces by hand. It records an
*announcement node*, a version counter of (source, name), and each emission of the name bumps
that node ([proposal](../proposals/2026-11-15-registered-reactive-state.md) R15.3).

A forwarding decorator can register a computed that refines the wrapped property of the same
name. The graph announces this computed through the wrapped view-model (ADR-0221). In Swift
this announcement bumped the node that the computed had just read, so the computed ran again.
With a new reference for each run it never stopped. In Rust, a decorator shares its
registrations with the wrapped view-model, so `read` of the wrapped name found the computed
itself and reported a cycle. C#, Python and TypeScript already gave each decorator its own
node.

## 2. Decision

1. An announcement node belongs to one source, a view-model or a forwarding decorator.
1. An emission that a decorator makes, by hand or by the graph, bumps the decorator's node. It
   does not bump the node of the view-model that it wraps, because the wrapped property did
   not change.
1. `read(decorator, name)` records the node of each decorator layer and the node of the
   wrapped view-model, down to the first layer that registered the name.
1. A name that a decorator registered is not found by `read` of the wrapped view-model.
1. A decorator that sends a native name by hand, such as `model`, overrides that property. This
   send also commits the native node, so a frame that reads the property on the decorator
   follows it.

## 3. Consequences

- A decorator can refine a wrapped property under the same name in every flavor.
- Swift and Rust change. Native tracking is an internal switch and off by default, so no
  released behavior changes. No conformance ID is added.
- A Rust decorator has no identity of its own. Rust uses the number of decorator layers as the
  source, so two decorators of one layer around one view-model share their nodes. A send of
  one can evaluate a frame that reads the other once more.
- In Rust, a name that a decorator registered still cannot be registered again by the wrapped
  view-model or by another decorator.

## 4. Rejected alternatives

- **Every emission counts, and a decorator may not register a name that it reads below
  itself.** Three flavors allow it, and a decorator that refines a property is a normal use.
- **Skip only the graph's own announcement of a decorator's name.** A frame that read the name
  through the decorator before the registration would then not follow it.
