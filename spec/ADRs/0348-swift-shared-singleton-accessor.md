# ADR 0348 — Swift shared-instance accessor for the null-object and dispatcher values

- **Status:** Accepted
- **Date:** 2026-12-14
- **Spec version:** 3.30.0 (chapter 01 §1.5)
- **Amends:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) §2.27 and
  [ADR-0063](0063-swift-notifications-dialogs-divergences.md) §2.1 (the
  `NullDialogService` accessor). Related: [ADR-0006](0006-idiomatic-api-per-language.md),
  [ADR-0017](0017-null-object-services.md), [ADR-0059](0059-swift-leaf-area-divergences.md)
  §2.5, #1948.

## 1. Context

Six public Swift types expose their shared value as `public static let INSTANCE`:
`NullMessageHub`, `NullDispatcher`, `ImmediateDispatcher`, `NullDialogService`,
`NullLocalizer` and `NullNotificationHub`. `INSTANCE` is the TypeScript
class-constant spelling. ADR-0009 §2.27 justifies it as a JavaScript convention and
states that each flavor uses its language's idiomatic name for a shared singleton.
ADR-0063 §2.1 records the Swift `INSTANCE` from the precedent of ADR-0059 §2.5, not
from a Swift idiom.

ADR-0006 requires each flavor to follow its language's naming. The Swift API Design
Guidelines make every name that is not a type lowerCamelCase. The module's own
singletons already use `shared`: `ThreadWaitGraph.shared` and
`LifecycleTransitionTable.shared`. Foundation's `URLSession.shared` is the same
pattern. Swift 4.0.0 is unreleased, so the rename can ship in that major.

## 2. Decision

Each of the six Swift types declares `public static let shared`, the shared
instance. `INSTANCE` stays as a deprecated alias of the same object:

```swift
public final class NullDispatcher: Dispatcher, Sendable {
    /// The shared instance (ADR-0348).
    public static let shared = NullDispatcher()
    @available(*, deprecated, renamed: "shared")
    public static let INSTANCE = shared
}
```

The accessors of the six types in each flavor are:

| Swift type            | C#                                 | Python                             | TypeScript                         | Swift                        | Rust                            |
| --------------------- | ---------------------------------- | ---------------------------------- | ---------------------------------- | ---------------------------- | ------------------------------- |
| `NullMessageHub`      | `NullMessageHub.Instance`          | `NULL_MESSAGE_HUB`                 | `NullMessageHub.INSTANCE`          | `NullMessageHub.shared`      | `NullMessageHub::hub()`         |
| `NullDispatcher`      | `NullDispatcher.Instance`          | `NULL_DISPATCHER`                  | `NullDispatcher.INSTANCE`          | `NullDispatcher.shared`      | `NullDispatcher::new()`         |
| `ImmediateDispatcher` | factory `RxDispatcher.Immediate()` | factory `RxDispatcher.immediate()` | factory `RxDispatcher.immediate()` | `ImmediateDispatcher.shared` | `ImmediateDispatcher::new()`    |
| `NullDialogService`   | `NullDialogService.Instance`       | `NULL_DIALOG_SERVICE`              | `NullDialogService.INSTANCE`       | `NullDialogService.shared`   | unit struct `NullDialogService` |
| `NullLocalizer`       | `NullLocalizer.Instance`           | `NULL_LOCALIZER`                   | `NullLocalizer.INSTANCE`           | `NullLocalizer.shared`       | unit struct `NullLocalizer`     |
| `NullNotificationHub` | `NullNotificationHub.Instance`     | `NULL_NOTIFICATION_HUB`            | `NullNotificationHub.INSTANCE`     | `NullNotificationHub.shared` | `NullNotificationHub::new()`    |

The C#, Python, TypeScript and Rust columns are unchanged. Each Swift type is a
`final class`, so identity compares the two accessors with `===`. The factory
flavors build a new dispatcher on each call, so `ImmediateDispatcher` has no
shared singleton outside Swift.

## 3. Consequences

- `INSTANCE` is additive. Existing callers keep compiling and get a fix-it to
  `shared`. The public API check reports no breaking change for the alias.
- The Swift 4.0.0 CHANGELOG lists the alias under `Deprecated`. Removing it is a
  decision for a later Swift major, not for 4.0.0.
- The examples, the tests, the benchmark harness and the Swift guides use
  `shared`. The `starters/swift-package` starter keeps `INSTANCE` until the Swift
  4.0.0 tag: it builds against the newest released tag, which has no `shared`. Its
  line moves in the publication pull request that follows the tag (#1412).
- The cross-language naming tables and the Swift null-hub row of the patterns
  table show `shared`. The TypeScript cells keep `INSTANCE`.

## 4. Rejected alternatives

- **`instance`**: no Swift precedent exists in the module or in Foundation.
- **Remove `INSTANCE` in 4.0.0**: this breaks the examples and the starter, which
  builds against the newest tag.
- **Keep `INSTANCE`**: this contradicts ADR-0006 for a Swift public surface.
