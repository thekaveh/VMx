# ADR 0355 — Command wrappers attach to their inner commands only while observed

- **Status:** Accepted
- **Date:** 2026-12-16
- **Spec version:** 3.30.0 (chapter 04 §8.4 and §9)
- **Extends:** [ADR-0134](0134-disposed-command-wrappers-are-inert.md). Related:
  [ADR-0027](0027-fluent-command-extensions.md),
  [ADR-0222](0222-command-wrappers-notify-once-at-disposal.md),
  [ADR-0235](0235-commands-created-and-owned-with-tracked-predicates.md), #371, #323.

## 1. Context

The C# fluent helpers `Confirm`, `PrecedeWith`, `SucceedWith` and `WrapWith` return
`ICommand`, which hides that each wrapper they create is `IDisposable`. In C#, a wrapper
adds a handler to each inner command's `CanExecuteChanged` in its constructor, so a
wrapper that is never disposed stays alive as long as its inner command does. A caller
who skips `track` or `Dispose` leaks one wrapper per call.

Python and TypeScript wrappers subscribe to the inner change stream only while someone
subscribes to the wrapper. A Swift wrapper captures its stream weakly. A Rust relay drops
its subscription with the wrapper. Only C# attaches eagerly.

`WithParameter` also returns `ICommand`, but it builds a relay command, not a wrapper.
A relay command subscribes to its triggers when it is built in C#, Python and TypeScript,
so lazy attachment for it would change relay commands in every flavor. It is out of scope.

## 2. Decision

1. `CompositeCommand`, `DecoratorCommand` and `ConfirmationDecoratorCommand` in C# add
   their relay handler to the inner commands when the first handler is added to their
   own `CanExecuteChanged`, and remove it when the last handler is removed or at
   disposal.
1. The fluent helpers keep the `ICommand` return type and the optional `track`
   collection. No scoped builder, typed overload, analyzer or notification-hub `track`
   overload is added.
1. Chapter 04 §8.4 states that an undisposed wrapper does not stay reachable through its
   inner commands. Chapter 04 §9 states that the caller owns each wrapper a helper
   returns. `WithParameter` is excluded: it returns the relay command of §9.5, which
   subscribes to its trigger when it is built.

## 3. Consequences

- Only the C# wrappers change behavior: an unobserved, undisposed wrapper is collectable.
- No public API changes. The C# public API listing is unchanged.
- The order in which an inner command calls its handlers can change, because the wrapper
  attaches later. Chapter 04 states no order between subscribers.
- The internal helper `ForwardedChangeEvent` carries the attach and detach logic.

## 4. Rejected alternatives

- **A scoped builder (`CommandComposition.Create()`).** It adds a public type and a second
  lifetime bag, against ADR-0235 §2.1 rule 3. It fixes only the callers that adopt it.
- **Typed return types** (`ConfirmationDecoratorCommand` instead of `ICommand`). This is a
  binary break of released `VMx` methods. Callers who need `Errors` or `ExecuteAsync`
  already call the constructor.
- **A Roslyn analyzer package.** It is a new published package for a leak that the fix
  removes.
- **A `track` parameter on the `INotificationHub` `Confirm` overload.** It changes a
  shipped `VMx.Notifications` signature and is moot after the fix.
