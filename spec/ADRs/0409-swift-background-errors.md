# ADR 0409 — Swift reports a failed background construct or destruct hook on `backgroundErrors`

- **Status:** Accepted
- **Date:** 2026-12-18
- **Spec version:** 3.30.0 (chapter 02 §2.5, chapter 11 §2 and §4; no conformance ID changes)
- **Related:** [ADR-0053](0053-swift-converge-illegal-transition-and-non-child-current-to-throw.md),
  [ADR-0109](0109-csharp-async-lifecycle-failure-propagation.md),
  [ADR-0200](0200-each-lifecycle-failure-reaches-one-reporting-route.md),
  [ADR-0263](0263-reconstruct-failure-reaches-the-caller.md), #2593, #1920.

## 1. Context

With `background: true`, Swift `construct()` and `destruct()` return at once, and the hook runs on
`Dispatcher.scheduleBackground` (chapter 11 §4). That closure cannot throw, so a hook error cannot reach the
caller, which has already returned. `_runBackgroundHook` caught the error, rolled the view-model (VM) back on
the foreground, and kept no error value. No caller, publisher or log received the failure. This also held for
a background child inside a container. ADR-0053 §2.1 and ADR-0109 §1 recorded the limitation.

The other flavors report the failure. C# async callers receive it through the returned `Task` (ADR-0109).
Rust sends it on the component's `background_errors()` stream after the foreground rollback (chapter 11 §2).
ADR-0200 §2.1 says that each lifecycle failure reaches one reporting route and that VMx drops none. ADR-0263
covers only the deferred construct phase of the reconstruct command, not a background hook's own failure.

## 2. Decision

Owner decision, 2026-12-13: Swift gets a reporting route.

1. `ComponentVMBase` gains a public `backgroundErrors: AnyPublisher<Error, Never>`. It follows the
   `RelayCommand.errors` pattern: a hot `PassthroughSubject` that a subscriber sees from the time it
   subscribes.
1. When a background construct or destruct hook throws, the VM rolls back on the foreground as before
   (chapter 02 §2.5). The same foreground closure then sends the hook error on `backgroundErrors`, once. A
   subscriber therefore observes the rollback status before the error, as with Rust `background_errors()`.
1. Disposal finishes the publisher, together with the status trigger. A failure whose foreground rollback
   runs after `dispose()` is not sent: the completion aborts at `Disposed` (chapter 11 §4), and the
   publisher has already finished. Rust also sends nothing once its stream is disposed.
1. A container does not forward a child's error. A subscriber observes the child's own publisher. A
   follow-up issue can add container forwarding.
1. `ForwardingComponentVM` and `ForwardingCompositeVM` return the wrapped VM's publisher, because the wrapped
   VM runs the lifecycle hooks (chapter 09 §1).

No conformance ID is added. `backgroundErrors` is a Swift surface, as `background_errors()` is a Rust surface
with no catalog ID.

Rejected:

- Accepting the drop. The failure stays invisible in Swift, and ADR-0200 §2.1 would need a recorded
  exception.

## 3. Consequences

- Chapter 02 §2.5 and chapter 11 §2 and §4 name `backgroundErrors` instead of the Swift limitation.
- ADR-0109 records that its Swift limitation is lifted by this ADR.
- The Swift public API gains one member on `ComponentVMBase` and its overrides in the two forwarding
  decorators. The change is additive. A subclass that declares a member named `backgroundErrors` must rename
  it.
- C#, Python, TypeScript and Rust do not change.
