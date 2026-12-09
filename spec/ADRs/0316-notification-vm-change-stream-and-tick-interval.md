# ADR 0316 — NotificationVM change stream and tick interval are specified

- **Status:** Accepted
- **Date:** 2026-12-09
- **Spec version:** 3.30.0 (chapter 16 §6; chapter 12 `NOTIF-025`). The spec version does not move.
- **Clarifies:** [ADR-0009](0009-cross-flavor-divergence-catalogue.md) (§2.9).
  Related: [ADR-0031](0031-notification-rendering-vms.md),
  [ADR-0103](0103-rust-owned-hot-stream-facade.md),
  [ADR-0197](0197-notification-state-stops-at-resolution-and-hub-dispose.md),
  [ADR-0257](0257-notification-vm-timer-failures-are-contained.md),
  [ADR-0262](0262-notification-remaining-time-bounded.md), #1859.

## 1. Context

Chapter 16 §6 defines `NotificationVM`, the render-side view-model of one
notification, by its state and its auto-dismiss. It names neither a change
stream nor a tick interval. C#, Python, TypeScript and Swift ship both, with the
same tick names and order and a zero default. Rust had
neither until the sub-issue of #1859 added `lifespan_ms()`,
`property_changes()` and `with_tick_interval()`. No `NOTIF` ID tests either
member, so a new flavor or a refactor could drop them unnoticed. A bound view
repaints its fade from the change stream and the tick.

Two behaviors also differ by flavor and are not in the spec: the visibility of
the helpers that resolve a notification, and the `IsResolved` value of a VM
built after its notification was resolved.

### Current behavior

Read at `a6faadc7`, from the names of each flavor's source:

| Flavor                                                             | Change stream           | Tick option                             | Names raised at each tick      |
| ------------------------------------------------------------------ | ----------------------- | --------------------------------------- | ------------------------------ |
| C# `langs/csharp/src/VMx.Notifications/NotificationVM.cs`          | `PropertyChanged` event | `tickInterval`, default `TimeSpan.Zero` | `RemainingTime`, `Opacity`     |
| Python `langs/python/src/vmx/notifications/notification_vm.py`     | `property_changed`      | `tick_interval`, default `None`         | `remaining_time`, `opacity`    |
| TypeScript `langs/typescript/src/notifications/notificationVM.ts`  | `propertyChanged`       | `tickIntervalMs`, default 0             | `remainingMs`, `opacity`       |
| Swift `langs/swift/Sources/VMx/Notifications/NotificationVM.swift` | `propertyChanged`       | `tickInterval`, default 0               | `remaining`, `opacity`         |
| Rust `langs/rust/src/notification_vms.rs`                          | `property_changes()`    | `with_tick_interval(ms)`, default 0     | `remaining_time_ms`, `opacity` |

The helpers are C# `protected` `Dismiss` and `ResolveWith`, TypeScript
`protected` `dismiss` and `resolveWith`, Python `_dismiss` and `_resolve_with`,
Swift `public` `dismiss()` and `resolveWith(_:)`, and Rust `pub` `dismiss()` on
`NotificationVm` and `ConfirmationVm`, with `pub` `approve()` and `reject()` on
`ConfirmationVm`.

Rust's `is_resolved()` reads the hub's resolution record (`was_resolved`). The
other four flavors start `IsResolved` at `false` and do not query the hub when
the VM is built. Python reproduces this: a `NotificationVM` and a
`ConfirmationVM` built after `hub.resolve` report `IsResolved` false, and a
`NotificationVM` reports it true only after its lifespan ends.

## 2. Decision

1. **Change stream.** Chapter 16 §6 gives `NotificationVM` the member
   `PropertyChanged : observable<string>`, which emits the name of each property
   whose value changed. Resolution raises the `IsResolved` name, then
   `RemainingTime`, then `Opacity`, as ADR-0257 already states. Each decay tick
   raises `RemainingTime`, then `Opacity`. The stream completes at `Dispose`,
   except in C#, whose `INotifyPropertyChanged` event has no completion. The
   names follow each flavor's property names, as the table in §1 shows.
1. **Tick interval.** Chapter 16 §6 gives `NotificationVM` the construction-time
   option `TickInterval`. Its default is none (zero), which raises no tick
   changes. A positive interval raises tick changes while `RemainingTime` is
   positive and the VM is neither resolved nor disposed.
1. **Rust members.** `NotificationVm` and `ConfirmationVm` each have
   `lifespan_ms() -> u64`, `property_changes() -> ValueStream<&'static str>`
   (hot, with no replay) and `with_tick_interval(self, interval_ms: u64) -> Self`.
1. **Helper visibility** stays as shipped, and ADR-0009 §2.9 records it: C# and
   TypeScript `Dismiss`/`ResolveWith` and `dismiss`/`resolveWith` are
   `protected`; Python `_dismiss`/`_resolve_with` are private; Swift
   `dismiss()`/`resolveWith(_:)` are `public`; Rust `dismiss()`, and
   `approve()` and `reject()` on `ConfirmationVm`, are `pub`.
1. **Late construction.** A VM is built while its notification is pending, or
   before `Post`. For a VM built after the hub resolved its notification,
   `IsResolved` is not specified. Rust reports `true`; C#, Python, TypeScript and
   Swift report `false`, and a `NotificationVM` then resolves at expiry. No hub
   query is added. ADR-0009 §2.9 records the difference, and chapter 16 §6 leaves
   the case unspecified.

## 3. Consequences

- Chapter 16 §6 and chapter 12 `NOTIF-025` make the change stream and the tick
  part of the spec. A flavor that drops either one fails its conformance test.
- The tick is off by default, so existing callers see no change in their repaint
  load.
- Rust's `ValueStream` isolates subscriber panics (`value_stream.rs`), so the
  containment of ADR-0257 holds for the new stream with no extra code.
- The spec version does not move. The four shipped flavors already have the
  members, and Rust adds its three members in the #1859 sub-issue. No helper
  visibility changes, so no released caller breaks.
- Callers that build a notification VM after its notification resolved must not
  rely on `IsResolved` being the same in every flavor.

## 4. Rejected alternatives

- **A public hub query (`WasResolved`) in all five flavors.** It would make late
  construction uniform, but the hub would have to keep every resolved
  notification forever: the Rust hub's `resolved` set only grows. No shipped
  caller builds a VM late. Every showcase builds its VMs while the notification
  is pending.
- **One helper visibility for all flavors.** Changing visibility breaks released
  callers in at least two flavors, because Swift has no `protected`, and gains
  nothing in behavior.
- **A tick on by default.** It changes the repaint load of every existing caller.
- **Rust `property_changed()` returning a `PropertyChangedStream` hub.** That name
  and type carry hub messages. A VM-local stream of property names fits
  `ValueStream` (ADR-0103).
