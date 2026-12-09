# ADR 0320 — NotificationVM: add a `WithoutExpiry` factory that never auto-dismisses and keeps full opacity

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 16 §6; chapter 12 `NOTIF-026`). The spec version does not move.
- **Extends:** [ADR-0031](0031-notification-rendering-vms.md). Related:
  [ADR-0063](0063-swift-notifications-dialogs-divergences.md),
  [ADR-0197](0197-notification-state-stops-at-resolution-and-hub-dispose.md),
  [ADR-0262](0262-notification-remaining-time-bounded.md), #1640.

## 1. Context

Chapter 16 §6 defines `NotificationVM` by its lifespan and its auto-dismiss.
Every `NotificationVM` arms a lifespan timer (default 60 s) and resolves its
notification with `Approve` when the timer fires. The spec names no way to keep
a notification visible until the user or the application resolves it, so a
sticky notice (one that stays until it is cleared) needs a private override in
each flavor.

### Current behavior

Read at 26845b89, from the source of each flavor:

- C# (`langs/csharp/src/VMx.Notifications/NotificationVM.cs`): the public
  constructor always schedules the lifespan timer, which calls `Expire`. Only
  `OnExpire` is virtual.
- Python (`langs/python/src/vmx/notifications/notification_vm.py`): `__init__`
  always schedules the lifespan timer.
- TypeScript (`langs/typescript/src/notifications/notificationVM.ts`): the timer
  is armed only if the protected `armsExpiryTimer()` returns true. `remainingMs`
  reads the clock whether or not the timer is armed, and `opacity` derives from
  it.
- Swift (`langs/swift/Sources/VMx/Notifications/NotificationVM.swift`): an
  `open class`. The timer is armed only if the `open` `armsExpiryTimer()`
  returns true, and `opacity` derives from `remaining`.
- Rust (`langs/rust/src/notification_vms.rs`): the private
  `NotificationState::new` takes an `auto_dismiss` flag. `NotificationVm`
  passes `true` and `ConfirmationVm` passes `false`. `live_remaining_ms` always
  decays.

A sticky notice therefore needs an unspecified hook in TypeScript and Swift (a
downstream TypeScript application overrides `armsExpiryTimer()`), an
expiry-action override in C# and Python that still lets `Opacity` decay to 0.0,
and it cannot be built in Rust.

## 2. Decision

1. **Factory.** Each flavor adds one static factory on `NotificationVM`. It
   takes the notification, the hub and the scheduler, and no lifespan and no
   tick interval:

   ```text
   C#          NotificationVM.WithoutExpiry(notification, hub, scheduler) -> NotificationVM
   Python      NotificationVM.without_expiry(notification, hub, scheduler) -> NotificationVM
   TypeScript  NotificationVM.withoutExpiry(notification, hub, scheduler): NotificationVM
   Swift       NotificationVM.withoutExpiry(notification:hub:scheduler:) -> NotificationVM
   Rust        NotificationVm::without_expiry(notification, hub, scheduler) -> NotificationVm
   ```

1. **Rules.** Such a VM arms no lifespan timer and no decay tick, and never
   auto-dismisses. Its `Lifespan` is the 60 s default. Its `RemainingTime`
   always equals `Lifespan`, and its `Opacity` is always 1.0, also after
   resolution or disposal. Its `DismissCommand` still resolves the notification
   with `Approve`. The bound of ADR-0262 holds, since `RemainingTime` never
   leaves `[0, Lifespan]`.

1. **Hook.** The TypeScript and Swift `armsExpiryTimer()` hook stays as the
   `ConfirmationVM` mechanism (chapter 16 §7). This ADR does not specify it.

**Why:**

- A factory needs no change to any existing constructor. Adding a parameter to
  the C# constructor changes a shipped signature (`PublicAPI.Shipped.txt`), and
  a new public designated `init` on the `open` Swift class is reported as an API
  break (`langs/swift/api/breakage-allowlist.txt` holds two such lines).
- No sentinel value works. An absent lifespan selects the 60 s default in C#,
  Python and TypeScript, and an infinite or huge delay is unsafe: Rx.NET clamps
  a negative due time to zero, and browser timers clamp delays above
  2,147,483,647 ms.
- `RemainingTime == Lifespan` and `Opacity == 1.0` keep the specified derivation
  `Opacity = RemainingTime / Lifespan` and the [0.0, 1.0] clamp true, need no
  "infinite" duration value (C# `TimeSpan` has none), and render a sticky notice
  at full opacity.
- The scheduler argument lets a test advance a virtual clock past 60 s and prove
  that nothing fires.
- The hook is in the TypeScript API baseline and `open` in Swift. Removing it
  breaks subclasses, and C#, Python and Rust do not need it.

## 3. Consequences

- Each flavor gains one factory, and chapter 12 gains one ID, `NOTIF-026`.
  Chapter 16 §6 states the rule.
- No constructor changes. The existing constructors and their defaults,
  `ConfirmationVM`, and `armsExpiryTimer()` are unchanged, and `NOTIF-011` to
  `NOTIF-021` need no change.
- The factory takes no tick interval (ADR-0316), so a no-expiry VM raises no
  change before its resolution, and its `RemainingTime` and `Opacity` never move.
- A consumer that overrides `armsExpiryTimer()` or the expiry action only to
  keep a notice visible can use the factory instead. The TypeScript and Swift
  hook stays available for other uses.

## 4. Rejected alternatives

- **A boolean constructor parameter (`autoDismiss`).** It changes the shipped C#
  and Swift signatures, and in TypeScript it becomes a positional sixth argument.
- **Specifying `armsExpiryTimer()` in all five flavors.** Rust has no
  subclassing, and a subclass that suppresses expiry still decays `Opacity` to
  0.0.
- **A lifespan sentinel (null, zero, infinity).** Each already means something
  else in some flavor, or is unsafe as a delay (§2).
