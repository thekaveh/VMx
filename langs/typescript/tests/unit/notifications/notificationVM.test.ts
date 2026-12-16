// Unit tests for NotificationVM — edge cases and implementation details.
// Conformance-level tests live in tests/conformance/notifications.test.ts.

import { describe, expect, it } from "vitest";

import {
  Notification,
  NotificationHub,
  NotificationReaction,
  NotificationType,
  NotificationVM,
  NullNotificationHub,
} from "../../../src/notifications/index.js";
import { FakeScheduler } from "./fakeScheduler.js";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

function makeVm(lifespanMs = 60_000): {
  vm: NotificationVM;
  hub: NotificationHub;
  scheduler: FakeScheduler;
  notification: Notification;
} {
  const scheduler = new FakeScheduler();
  const hub = new NotificationHub();
  const notification = new Notification(NotificationType.Notification, "test");
  hub.post(notification);
  const vm = new NotificationVM(notification, hub, scheduler, lifespanMs);
  return { vm, hub, scheduler, notification };
}

// ---------------------------------------------------------------------------
// Construction
// ---------------------------------------------------------------------------

describe("NotificationVM construction", () => {
  it("initial opacity is 1.0", () => {
    const { vm } = makeVm();
    expect(vm.opacity).toBeCloseTo(1.0, 3);
    vm.dispose();
  });

  it("initial remainingMs equals lifespanMs", () => {
    const lifespanMs = 30_000;
    const { vm } = makeVm(lifespanMs);
    expect(vm.remainingMs).toBe(lifespanMs);
    vm.dispose();
  });

  it("initial isResolved is false", () => {
    const { vm } = makeVm();
    expect(vm.isResolved).toBe(false);
    vm.dispose();
  });

  it("default lifespanMs is 60 000 ms", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notif = new Notification(NotificationType.Notification, "x");
    hub.post(notif);
    const vm = new NotificationVM(notif, hub, scheduler);
    expect(vm.lifespanMs).toBe(60_000);
    vm.dispose();
  });
});

// ---------------------------------------------------------------------------
// Opacity decay
// ---------------------------------------------------------------------------

describe("NotificationVM opacity decay", () => {
  it("opacity is 0 at lifespan", () => {
    const { vm, scheduler } = makeVm(10_000);
    scheduler.advanceTo(10_000);
    expect(vm.opacity).toBeCloseTo(0.0, 2);
    vm.dispose();
  });

  it("opacity is 0.5 at half lifespan", () => {
    const { vm, scheduler } = makeVm(10_000);
    scheduler.advanceTo(5_000);
    expect(vm.opacity).toBeCloseTo(0.5, 2);
    vm.dispose();
  });

  it("opacity does not go negative past lifespan", () => {
    const { vm, scheduler } = makeVm(5_000);
    scheduler.advanceTo(100_000);
    expect(vm.opacity).toBeGreaterThanOrEqual(0.0);
    vm.dispose();
  });

  it("a clock before the start instant keeps opacity at 1.0 and remainingMs at lifespanMs", () => {
    const { vm, scheduler } = makeVm(10_000);
    scheduler.advanceTo(-5_000);
    expect(vm.opacity).toBe(1.0);
    expect(vm.remainingMs).toBe(10_000);
    vm.dispose();
  });

  it("opacity is 0 when lifespanMs is 0", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notif = new Notification(NotificationType.Notification, "x");
    hub.post(notif);
    const vm = new NotificationVM(notif, hub, scheduler, 0);
    expect(vm.opacity).toBe(0.0);
    vm.dispose();
  });
});

// ---------------------------------------------------------------------------
// Auto-dismiss
// ---------------------------------------------------------------------------

describe("NotificationVM auto-dismiss", () => {
  it("auto-dismisses at lifespan expiry", () => {
    const { vm, scheduler } = makeVm(5_000);
    scheduler.advanceTo(5_000);
    expect(vm.isResolved).toBe(true);
    vm.dispose();
  });

  it("does not auto-dismiss before lifespan", () => {
    const { vm, scheduler } = makeVm(10_000);
    scheduler.advanceTo(9_000);
    expect(vm.isResolved).toBe(false);
    vm.dispose();
  });
});

// ---------------------------------------------------------------------------
// dismissCommand
// ---------------------------------------------------------------------------

describe("NotificationVM dismissCommand", () => {
  it("resolves with Approve", async () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notif = new Notification(NotificationType.Notification, "dismiss");
    const task = hub.post(notif);
    const vm = new NotificationVM(notif, hub, scheduler, 10_000);

    vm.dismissCommand.execute();

    expect(vm.isResolved).toBe(true);
    await expect(task).resolves.toBe(NotificationReaction.Approve);
    vm.dispose();
  });

  it("cancels the timer (no double-resolve)", () => {
    const { vm, scheduler } = makeVm(10_000);
    vm.dismissCommand.execute();
    expect(vm.isResolved).toBe(true);

    scheduler.advanceTo(100_000);
    expect(vm.isResolved).toBe(true);
    vm.dispose();
  });

  it("is idempotent", () => {
    const { vm } = makeVm();
    vm.dismissCommand.execute();
    vm.dismissCommand.execute(); // must not throw
    expect(vm.isResolved).toBe(true);
    vm.dispose();
  });
});

// ---------------------------------------------------------------------------
// NullNotificationHub
// ---------------------------------------------------------------------------

describe("NotificationVM with NullNotificationHub", () => {
  it("does not spuriously resolve on null hub empty pending", () => {
    const scheduler = new FakeScheduler();
    const hub = NullNotificationHub.INSTANCE;
    const notif = new Notification(NotificationType.Notification, "x");
    // Do NOT post — NullNotificationHub's pending emits [] once and completes.
    const vm = new NotificationVM(notif, hub, scheduler, 10_000);
    expect(vm.isResolved).toBe(false);
    vm.dispose();
  });
});

// ---------------------------------------------------------------------------
// Disposal (#781)
// ---------------------------------------------------------------------------

/** Exposes the protected resolution paths that a subclass can call. */
class ResolvingNotificationVM extends NotificationVM {
  callDismiss(): void {
    this.dismiss();
  }

  callResolveWith(reaction: NotificationReaction): void {
    this.resolveWith(reaction);
  }
}

describe("NotificationVM after dispose", () => {
  it.each([
    ["dismiss()", (vm: ResolvingNotificationVM) => vm.callDismiss()],
    ["resolveWith()", (vm: ResolvingNotificationVM) => vm.callResolveWith(NotificationReaction.Reject)],
  ])("a subclass call to %s resolves nothing", (_name, resolve) => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "test");
    hub.post(notification);
    const vm = new ResolvingNotificationVM(notification, hub, scheduler, 60_000);
    vm.dispose();

    resolve(vm);

    let pending: readonly Notification[] = [];
    hub.pending.subscribe((snapshot) => {
      pending = snapshot;
    }).unsubscribe();
    expect(vm.isResolved).toBe(false);
    expect(pending).toContain(notification);
  });
});

// ---------------------------------------------------------------------------
// Render state stops at resolution or disposal (ADR-0197, #1306, #1476)
// ---------------------------------------------------------------------------

describe("NotificationVM render state after resolution", () => {
  it("keeps remainingMs from an observed hub resolution", () => {
    const { vm, hub, scheduler, notification } = makeVm(10_000);

    scheduler.advanceBy(3_000);
    hub.resolve(notification, NotificationReaction.Reject);
    scheduler.advanceBy(7_000);

    expect(vm.isResolved).toBe(true);
    expect(vm.remainingMs).toBe(7_000);
    expect(vm.opacity).toBeCloseTo(0.7, 5);
    vm.dispose();
  });

  it("keeps the value from the first step when disposal follows a dismiss", () => {
    const { vm, scheduler } = makeVm(10_000);

    scheduler.advanceBy(2_000);
    vm.dismissCommand.execute();
    scheduler.advanceBy(3_000);
    vm.dispose();
    scheduler.advanceBy(5_000);

    expect(vm.remainingMs).toBe(8_000);
  });

  it("keeps 0 after auto-dismiss", () => {
    const { vm, scheduler } = makeVm(10_000);

    scheduler.advanceBy(10_000);
    scheduler.advanceBy(5_000);

    expect(vm.isResolved).toBe(true);
    expect(vm.remainingMs).toBe(0);
    expect(vm.opacity).toBe(0);
    vm.dispose();
  });

  it("keeps 0 after auto-dismiss when the timer fires before the clock reaches expiry", () => {
    const { vm, scheduler } = makeVm(10_000);

    scheduler.fireNextEarly(1);

    expect(vm.isResolved).toBe(true);
    expect(vm.remainingMs).toBe(0);
    expect(vm.opacity).toBe(0);
    vm.dispose();
  });
});

describe("NotificationVM over a disposed hub", () => {
  it("constructs normally and resolves on dismiss", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "late");
    hub.dispose();

    const vm = new NotificationVM(notification, hub, scheduler, 10_000);

    expect(vm.isResolved).toBe(false);
    vm.dismissCommand.execute();
    expect(vm.isResolved).toBe(true);
    const values: (readonly Notification[])[] = [];
    hub.pending.subscribe((snapshot) => values.push(snapshot));
    expect(values).toEqual([]);
    vm.dispose();
  });
});
