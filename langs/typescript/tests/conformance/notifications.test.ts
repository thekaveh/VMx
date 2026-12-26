// Conformance tests: NOTIF-001..021 — notification sub-package.
// See spec/16-notifications.md, ADR-0013, ADR-0031, ADR-0196, ADR-0197, ADR-0257.

import { describe, expect, it } from "vitest";

import {
  ConfirmationVM,
  Notification,
  NotificationHub,
  NotificationReaction,
  NotificationType,
  NotificationVM,
  NullNotificationHub,
  makeConfirm,
  type INotificationHub,
} from "../../src/notifications/index.js";
import { captureRxUnhandledErrors } from "../setup.js";
import { FakeScheduler } from "../unit/notifications/fakeScheduler.js";

describe("NOTIF-001", () => {
  it("Post returns promise that resolves on Resolve", async () => {
    const hub = new NotificationHub();
    const n = new Notification(NotificationType.Notification, "info");
    const p = hub.post(n);
    hub.resolve(n, NotificationReaction.Approve);
    await expect(p).resolves.toBe(NotificationReaction.Approve);
  });
});

describe("NOTIF-002", () => {
  it("Post adds the notification to Pending", () => {
    const hub = new NotificationHub();
    let last: readonly Notification[] = [];
    hub.pending.subscribe((s) => {
      last = s;
    });
    const n = new Notification(NotificationType.Notification, "info");
    hub.post(n);
    expect(last).toContain(n);
  });
});

describe("NOTIF-003", () => {
  it("Resolve removes the notification from Pending", () => {
    const hub = new NotificationHub();
    let last: readonly Notification[] = [];
    hub.pending.subscribe((s) => {
      last = s;
    });
    const n = new Notification(NotificationType.Notification, "info");
    hub.post(n);
    hub.resolve(n, NotificationReaction.Approve);
    expect(last).not.toContain(n);
  });
});

describe("NOTIF-004", () => {
  it("NotificationType enum members", () => {
    expect(Object.values(NotificationType).sort()).toEqual(
      ["Confirmation", "Error", "Notification"],
    );
  });
});

describe("NOTIF-005", () => {
  it("NotificationReaction enum members", () => {
    expect(Object.values(NotificationReaction).sort()).toEqual(
      ["Approve", "Pending", "Reject"],
    );
  });
});

describe("NOTIF-006", () => {
  it("Resolved promise carries the reaction value", async () => {
    const hub = new NotificationHub();
    const n = new Notification(NotificationType.Notification, "info");
    const p = hub.post(n);
    hub.resolve(n, NotificationReaction.Reject);
    await expect(p).resolves.toBe(NotificationReaction.Reject);
  });
});

describe("NOTIF-007", () => {
  it("Confirmation Approve or Reject", async () => {
    const hub = new NotificationHub();
    const nA = new Notification(NotificationType.Confirmation, "x");
    const nR = new Notification(NotificationType.Confirmation, "y");
    const pA = hub.post(nA);
    const pR = hub.post(nR);
    hub.resolve(nA, NotificationReaction.Approve);
    hub.resolve(nR, NotificationReaction.Reject);
    await expect(pA).resolves.toBe(NotificationReaction.Approve);
    await expect(pR).resolves.toBe(NotificationReaction.Reject);
  });
});

describe("NOTIF-008", () => {
  it("Resolving a notification not in Pending is a no-op", () => {
    const hub = new NotificationHub();
    const posted = new Notification(NotificationType.Confirmation, "real");
    void hub.post(posted);
    const snapshots: Array<readonly Notification[]> = [];
    hub.pending.subscribe((s) => snapshots.push(s));

    const orphan = new Notification(NotificationType.Notification, "stray");
    expect(() => hub.resolve(orphan, NotificationReaction.Approve)).not.toThrow();

    // Catalog And-clause: Pending is unchanged — no emission beyond the
    // subscription snapshot, which still contains exactly the posted one.
    expect(snapshots).toHaveLength(1);
    expect(snapshots[0]).toEqual([posted]);
  });
});

describe("NOTIF-009", () => {
  it("NullNotificationHub.post resolves Approve immediately", async () => {
    const hub: INotificationHub = NullNotificationHub.INSTANCE;
    const n = new Notification(NotificationType.Confirmation, "x");
    await expect(hub.post(n)).resolves.toBe(NotificationReaction.Approve);
  });

  it("NullNotificationHub.resolve is a no-op and pending stays empty", () => {
    const hub: INotificationHub = NullNotificationHub.INSTANCE;
    const n = new Notification(NotificationType.Notification, "stray");

    expect(() => hub.resolve(n, NotificationReaction.Approve)).not.toThrow();
    expect(() => hub.resolve(n, NotificationReaction.Reject)).not.toThrow();

    let observed: readonly Notification[] | undefined;
    const sub = hub.pending.subscribe((snapshot) => {
      observed = snapshot;
    });
    expect(observed).toEqual([]);
    sub.unsubscribe();
  });
});

describe("NOTIF-010", () => {
  it("makeConfirm helper returns true iff Approve", async () => {
    const hub = new NotificationHub();
    const confirm = makeConfirm(hub, "ok?");

    // Auto-approve any pending
    const subA = hub.pending.subscribe((snapshot) => {
      for (const n of [...snapshot]) hub.resolve(n, NotificationReaction.Approve);
    });
    await expect(confirm()).resolves.toBe(true);
    subA.unsubscribe();

    const subR = hub.pending.subscribe((snapshot) => {
      for (const n of [...snapshot]) hub.resolve(n, NotificationReaction.Reject);
    });
    await expect(confirm()).resolves.toBe(false);
    subR.unsubscribe();
  });
});

describe("NOTIF-011", () => {
  it("NotificationVM opacity decays linearly from 1.0 to 0.0 over Lifespan", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "hi");
    hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10_000);

    expect(sut.opacity).toBeCloseTo(1.0, 3);

    // Advance to 5 s
    scheduler.advanceTo(5_000);
    expect(sut.opacity).toBeCloseTo(0.5, 2);

    // Advance to 10 s
    scheduler.advanceTo(10_000);
    expect(sut.opacity).toBeCloseTo(0.0, 2);

    sut.dispose();
  });
});

describe("NOTIF-012", () => {
  it("NotificationVM auto-dismisses (resolves Approve) at expiry", async () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "auto");
    const task = hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10_000);

    expect(sut.isResolved).toBe(false);

    // Advance to 10 s (lifespan)
    scheduler.advanceTo(10_000);

    expect(sut.isResolved).toBe(true);
    await expect(task).resolves.toBe(NotificationReaction.Approve);

    sut.dispose();
  });
});

describe("NOTIF-013", () => {
  it("ConfirmationVM exposes ApproveCommand + RejectCommand resolving with the correct reaction", async () => {
    const scheduler = new FakeScheduler();

    // ApproveCommand resolves with Approve
    const hubA = new NotificationHub();
    const nA = new Notification(NotificationType.Confirmation, "approve me");
    const taskA = hubA.post(nA);
    const sutA = new ConfirmationVM(nA, hubA, scheduler);
    sutA.approveCommand.execute();
    expect(sutA.isResolved).toBe(true);
    await expect(taskA).resolves.toBe(NotificationReaction.Approve);
    sutA.dispose();

    // RejectCommand resolves with Reject
    const hubR = new NotificationHub();
    const nR = new Notification(NotificationType.Confirmation, "reject me");
    const taskR = hubR.post(nR);
    const sutR = new ConfirmationVM(nR, hubR, scheduler);
    sutR.rejectCommand.execute();
    expect(sutR.isResolved).toBe(true);
    await expect(taskR).resolves.toBe(NotificationReaction.Reject);
    sutR.dispose();
  });
});

/**
 * NotificationVM that counts calls to the protected expire hook. The lifespan
 * timer calls the hook when it fires, so a count above zero after a cancel
 * means the timer was kept (NOTIF-014 to NOTIF-016).
 */
class ExpireCountingVM extends NotificationVM {
  expireCalls = 0;

  protected override onExpire(): void {
    this.expireCalls += 1;
    super.onExpire();
  }
}

describe("NOTIF-014", () => {
  it("Manual dismissCommand cancels the timer; subsequent ticks are no-ops", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "dismiss");
    hub.post(notification);
    const sut = new ExpireCountingVM(notification, hub, scheduler, 10_000);

    // Dismiss manually at t=0
    sut.dismissCommand.execute();
    expect(sut.isResolved).toBe(true);

    // Advance past lifespan — timer must not double-resolve
    scheduler.advanceTo(20_000);

    expect(sut.expireCalls).toBe(0);
    expect(sut.isResolved).toBe(true);
    let lastPending: readonly Notification[] = [];
    hub.pending.subscribe((p) => { lastPending = p; });
    expect(lastPending).not.toContain(notification);

    sut.dispose();
  });
});

describe("NOTIF-015", () => {
  it("Hub-side resolve() propagates to VM isResolved state", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "hub resolves");
    hub.post(notification);
    const sut = new ExpireCountingVM(notification, hub, scheduler, 60_000);

    expect(sut.isResolved).toBe(false);

    // External resolve via hub
    hub.resolve(notification, NotificationReaction.Approve);

    expect(sut.isResolved).toBe(true);

    // Advance past lifespan — timer must not re-fire
    scheduler.advanceTo(60_000);
    expect(sut.expireCalls).toBe(0);
    expect(sut.isResolved).toBe(true);

    sut.dispose();
  });
});

describe("NOTIF-016", () => {
  it("Deterministic behavior under injected VirtualTimeScheduler / fake clock", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "tick");
    hub.post(notification);
    const sut = new ExpireCountingVM(notification, hub, scheduler, 10_000);

    // t=0: opacity 1.0, not resolved
    expect(sut.opacity).toBeCloseTo(1.0, 3);
    expect(sut.isResolved).toBe(false);

    // t=5s: opacity 0.5
    scheduler.advanceTo(5_000);
    expect(sut.opacity).toBeCloseTo(0.5, 2);
    expect(sut.isResolved).toBe(false);

    // t=10s: auto-dismissed exactly at lifespan
    scheduler.advanceTo(10_000);
    expect(sut.isResolved).toBe(true);
    expect(sut.opacity).toBeCloseTo(0.0, 2);
    expect(sut.remainingMs).toBe(0);
    expect(sut.expireCalls).toBe(1);

    // No double-resolve: advancing further is a no-op
    scheduler.advanceTo(110_000);
    expect(sut.isResolved).toBe(true);
    expect(sut.expireCalls).toBe(1);

    sut.dispose();
  });
});

describe("NOTIF-017", () => {
  it("dispose resolves in-flight waiters with Pending, completes pending, and is idempotent", async () => {
    const hub = new NotificationHub();
    let completions = 0;
    const values: (readonly Notification[])[] = [];
    hub.pending.subscribe({
      next: (snapshot) => values.push(snapshot),
      complete: () => (completions += 1),
    });
    const task = hub.post(
      new Notification(NotificationType.Confirmation, "in-flight"),
    );
    const valuesBeforeDispose = values.length;

    hub.dispose();

    await expect(task).resolves.toBe(NotificationReaction.Pending);
    expect(completions).toBe(1);
    // ADR-0197: the dispose sends no final empty snapshot.
    expect(values).toHaveLength(valuesBeforeDispose);

    // Subsequent post resolves immediately with Pending and does not enqueue.
    await expect(
      hub.post(new Notification(NotificationType.Notification, "late")),
    ).resolves.toBe(NotificationReaction.Pending);

    // Subsequent resolve is a no-op; second dispose is a no-op.
    hub.resolve(
      new Notification(NotificationType.Notification, "ghost"),
      NotificationReaction.Approve,
    );
    hub.dispose();
  });
});

describe("NOTIF-018", () => {
  /** Reads the hub's current pending list. */
  const pendingOf = (hub: INotificationHub): readonly Notification[] => {
    let current: readonly Notification[] = [];
    hub.pending.subscribe((list) => (current = list)).unsubscribe();
    return current;
  };

  it("ConfirmationVM commands report canExecute false during dispose", async () => {
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Confirmation, "delete?");
    let settled = false;
    void hub.post(notification).then(() => (settled = true));
    const sut = new ConfirmationVM(notification, hub, new FakeScheduler());
    const commands = [sut.dismissCommand, sut.approveCommand, sut.rejectCommand];
    const reads: boolean[] = [];
    let handlerRuns = 0;
    for (const command of commands) {
      command.canExecuteChanged.subscribe(() => {
        handlerRuns += 1;
        for (const other of commands) reads.push(other.canExecute());
        sut.rejectCommand.execute();
      });
    }

    sut.dispose();
    await Promise.resolve();

    expect(handlerRuns).toBeGreaterThan(0);
    expect(reads).not.toContain(true);
    expect(sut.isResolved).toBe(false);
    expect(pendingOf(hub)).toContain(notification);
    expect(settled).toBe(false);

    const runsAfterFirstDispose = handlerRuns;
    sut.dispose();
    await Promise.resolve();

    expect(handlerRuns).toBe(runsAfterFirstDispose);
    expect(pendingOf(hub)).toContain(notification);
  });

  it("NotificationVM dismissCommand reports canExecute false during dispose", () => {
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "info");
    hub.post(notification);
    const sut = new NotificationVM(notification, hub, new FakeScheduler());
    const reads: boolean[] = [];
    sut.dismissCommand.canExecuteChanged.subscribe(() =>
      reads.push(sut.dismissCommand.canExecute()),
    );

    sut.dispose();

    expect(reads.length).toBeGreaterThan(0);
    expect(reads).not.toContain(true);
  });
});

describe("NOTIF-019", () => {
  const lifespanMs = 10_000;

  function makeVm(): { vm: NotificationVM; scheduler: FakeScheduler } {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "info");
    void hub.post(notification);
    const vm = new NotificationVM(notification, hub, scheduler, lifespanMs);
    return { vm, scheduler };
  }

  it("keeps remainingMs and opacity from a dismiss at 0 s", () => {
    const { vm, scheduler } = makeVm();

    vm.dismissCommand.execute();
    scheduler.advanceBy(10_000);

    expect(vm.remainingMs).toBe(10_000);
    expect(vm.opacity).toBe(1.0);
    vm.dispose();
  });

  it("keeps remainingMs and opacity from a dispose at 0 s", () => {
    const { vm, scheduler } = makeVm();

    vm.dispose();
    scheduler.advanceBy(10_000);

    expect(vm.remainingMs).toBe(10_000);
    expect(vm.opacity).toBe(1.0);
  });

  it("keeps remainingMs and opacity from a dismiss at 4 s", () => {
    const { vm, scheduler } = makeVm();

    scheduler.advanceBy(4_000);
    vm.dismissCommand.execute();
    scheduler.advanceBy(6_000);

    expect(vm.remainingMs).toBe(6_000);
    expect(vm.opacity).toBeCloseTo(0.6, 2);
    vm.dispose();
  });
});

describe("NOTIF-020", () => {
  it("a pending subscription made after dispose receives completion only", () => {
    const hub = new NotificationHub();
    void hub.post(new Notification(NotificationType.Notification, "posted"));
    hub.dispose();

    const values: (readonly Notification[])[] = [];
    const errors: unknown[] = [];
    let completions = 0;
    expect(() =>
      hub.pending.subscribe({
        next: (snapshot) => values.push(snapshot),
        error: (error: unknown) => errors.push(error),
        complete: () => (completions += 1),
      }),
    ).not.toThrow();
    expect(() => hub.pending.subscribe((snapshot) => values.push(snapshot))).not.toThrow();

    expect(completions).toBe(1);
    expect(values).toEqual([]);
    expect(errors).toEqual([]);
  });
});

/** A hub whose `resolve` refuses, as a failed hub does (NOTIF-021). */
class FailingResolveHub extends NotificationHub {
  readonly failure = new Error("hub resolve failed");

  override resolve(): void {
    throw this.failure;
  }
}

/** Waits one macrotask, so rxjs delivers its unhandled-error reports. */
function drainReports(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

describe("NOTIF-021", () => {
  const SECOND = 1000;

  it("a failing Pending subscriber at expiry: no raise, IsResolved raised, Post completes", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("pending subscriber failed");
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "expiring");
    const posted = hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10 * SECOND);
    const changes: string[] = [];
    sut.propertyChanged.subscribe((name) => changes.push(name));
    // Subscribed after the post, so its first emission holds the notification
    // and it fails only when the list empties at expiry.
    hub.pending.subscribe((list) => {
      if (list.length === 0) throw failure;
    });

    expect(() => scheduler.advanceBy(10 * SECOND)).not.toThrow();

    expect(sut.isResolved).toBe(true);
    expect(changes).toEqual(["isResolved", "remainingMs", "opacity"]);
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    await drainReports();
    expect(reports).toEqual([failure]);
    sut.dispose();
  });

  it("a failing PropertyChanged handler on a decay tick: no raise, and the next tick raises RemainingTime", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("change handler failed");
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "fading");
    hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10 * SECOND, 1 * SECOND);
    const changes: string[] = [];
    let failedOnce = false;
    sut.propertyChanged.subscribe((name) => {
      changes.push(name);
      if (name === "remainingMs" && !failedOnce) {
        failedOnce = true;
        throw failure;
      }
    });

    expect(() => scheduler.advanceBy(1 * SECOND)).not.toThrow();
    expect(() => scheduler.advanceBy(1 * SECOND)).not.toThrow();

    expect(sut.isResolved).toBe(false);
    expect(sut.remainingMs).toBe(8 * SECOND);
    expect(changes).toEqual(["remainingMs", "opacity", "remainingMs", "opacity"]);
    await drainReports();
    expect(reports).toEqual([failure]);
    sut.dispose();
  });

  it("a hub whose resolve fails at auto-dismiss: IsResolved still raised, failure off the scheduler", async () => {
    const reports = captureRxUnhandledErrors();
    const scheduler = new FakeScheduler();
    const hub = new FailingResolveHub();
    const notification = new Notification(NotificationType.Notification, "unresolvable");
    hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10 * SECOND);
    const changes: string[] = [];
    sut.propertyChanged.subscribe((name) => changes.push(name));

    expect(() => scheduler.advanceBy(10 * SECOND)).not.toThrow();

    expect(sut.isResolved).toBe(true);
    expect(changes).toEqual(["isResolved", "remainingMs", "opacity"]);
    await drainReports();
    expect(reports).toEqual([hub.failure]);
    sut.dispose();
  });

  it("a DismissCommand hub failure reaches the caller, after the same changes are raised", () => {
    const scheduler = new FakeScheduler();
    const hub = new FailingResolveHub();
    const notification = new Notification(NotificationType.Notification, "dismissed");
    hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10 * SECOND);
    const changes: string[] = [];
    sut.propertyChanged.subscribe((name) => changes.push(name));

    expect(() => sut.dismissCommand.execute()).toThrow(hub.failure);

    expect(sut.isResolved).toBe(true);
    expect(changes).toEqual(["isResolved", "remainingMs", "opacity"]);
    sut.dispose();
  });

  it("an onExpire override failure at expiry reaches the scheduler", () => {
    class FailingExpireVM extends NotificationVM {
      protected override onExpire(): void {
        throw new Error("override failure");
      }
    }
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "override");
    hub.post(notification);
    const sut = new FailingExpireVM(notification, hub, scheduler, 10 * SECOND);

    expect(() => scheduler.advanceBy(10 * SECOND)).toThrow("override failure");

    sut.dispose();
  });

  it("an is-resolved handler failure at auto-dismiss is routed to rxjs and the notification still resolves", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("is-resolved handler failed");
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "resolving");
    const posted = hub.post(notification);
    const sut = new NotificationVM(notification, hub, scheduler, 10 * SECOND);
    const changes: string[] = [];
    sut.propertyChanged.subscribe((name) => {
      changes.push(name);
      if (name === "isResolved") throw failure;
    });

    expect(() => scheduler.advanceBy(10 * SECOND)).not.toThrow();

    expect(sut.isResolved).toBe(true);
    expect(changes).toContain("isResolved");
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    await drainReports();
    expect(reports).toEqual([failure]);
    sut.dispose();
  });
});

describe("NOTIF-022", () => {
  it("a failing Pending subscriber drops no snapshot: every subscriber gets each one, and Post returns", async () => {
    const reports = captureRxUnhandledErrors();
    const hub = new NotificationHub();
    const n1 = new Notification(NotificationType.Notification, "n1");
    const n2 = new Notification(NotificationType.Notification, "n2");
    const first = hub.post(n1);
    const names = (list: readonly Notification[]): string[] => list.map((n) => (n === n1 ? "n1" : "n2"));
    const s0: string[][] = [];
    const s3: string[][] = [];
    let armed = true;
    hub.pending.subscribe((list) => s0.push(names(list)));
    hub.pending.subscribe((list) => {
      if (list.includes(n2)) hub.resolve(n1, NotificationReaction.Approve);
    });
    hub.pending.subscribe((list) => {
      if (armed && list.includes(n2)) {
        armed = false;
        throw new Error("pending subscriber failed");
      }
    });
    hub.pending.subscribe((list) => s3.push(names(list)));

    hub.post(n2);
    await drainReports();

    expect(await first).toBe(NotificationReaction.Approve);
    expect(s0).toEqual([["n1"], ["n1", "n2"], ["n2"]]);
    expect(s3).toEqual([["n1"], ["n1", "n2"], ["n2"]]);
    expect(reports).toHaveLength(1);
  });
});

describe("NOTIF-023", () => {
  it("a failing Pending subscriber takes the call-fed route of resolve: every subscriber gets the change", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("pending subscriber failed");
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "saved");
    const posted = hub.post(notification);
    let armed = false;
    hub.pending.subscribe(() => {
      if (armed) throw failure;
    });
    const later: unknown[] = [];
    hub.pending.subscribe((list) => later.push(list));
    armed = true;

    expect(() => hub.resolve(notification, NotificationReaction.Approve)).not.toThrow();

    expect(later[later.length - 1]).toEqual([]);
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    await drainReports();
    expect(reports).toEqual([failure]);
  });

  it("a failing Pending subscriber does not stop ConfirmationVM from raising IsResolved", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("pending subscriber failed");
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Confirmation, "confirm?");
    const posted = hub.post(notification);
    let armed = false;
    hub.pending.subscribe(() => {
      if (armed) throw failure;
    });
    const vm = new ConfirmationVM(notification, hub, scheduler);
    const changes: string[] = [];
    vm.propertyChanged.subscribe((name) => changes.push(name));
    armed = true;

    expect(() => vm.approveCommand.execute()).not.toThrow();

    expect(changes).toContain("isResolved");
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    await drainReports();
    expect(reports).toEqual([failure]);
    vm.dispose();
  });

  it("a failing Pending completion is reported by dispose, and the waiter completes with pending", async () => {
    const reports = captureRxUnhandledErrors();
    const failure = new Error("pending completion failed");
    const hub = new NotificationHub();
    const posted = hub.post(new Notification(NotificationType.Notification, "saved"));
    hub.pending.subscribe({
      complete: () => {
        throw failure;
      },
    });

    expect(() => hub.dispose()).not.toThrow();

    await expect(posted).resolves.toBe(NotificationReaction.Pending);
    await drainReports();
    expect(reports).toEqual([failure]);
  });
});

describe("NOTIF-024", () => {
  it("a post from inside a Pending subscriber returns before its snapshot is delivered, and the snapshot follows the current one", () => {
    const hub = new NotificationHub();
    const n1 = new Notification(NotificationType.Notification, "n1");
    const n3 = new Notification(NotificationType.Notification, "n3");
    const lengths: number[] = [];
    let postedFromSubscriber = false;
    hub.pending.subscribe((list) => {
      lengths.push(list.length);
      if (list.length === 1 && !postedFromSubscriber) {
        postedFromSubscriber = true;
        const before = lengths.length;
        void hub.post(n3);
        // The post returned before its snapshot was delivered (single-threaded path).
        expect(lengths.length).toBe(before);
      }
    });

    void hub.post(n1);
    expect(lengths).toEqual([0, 1, 2]);
  });
});

describe("NOTIF-025", () => {
  it("the change stream sends IsResolved, RemainingTime, Opacity on the first resolution and RemainingTime, Opacity per decay tick; no tick interval sends no tick change; a VM built after the hub resolved reports IsResolved false", async () => {
    // First resolution: the names come in this order.
    const resolveScheduler = new FakeScheduler();
    const resolveHub = new NotificationHub();
    const resolving = new Notification(NotificationType.Notification, "resolve");
    const posted = resolveHub.post(resolving);
    const resolveVm = new NotificationVM(resolving, resolveHub, resolveScheduler, 10_000);
    const resolveNames: string[] = [];
    resolveVm.propertyChanged.subscribe((name) => resolveNames.push(name));

    resolveVm.dismissCommand.execute();

    expect(resolveNames, "NOTIF-025: first resolution order").toEqual([
      "isResolved",
      "remainingMs",
      "opacity",
    ]);
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    resolveVm.dispose();

    // Each decay tick: RemainingTime, then Opacity.
    const tickScheduler = new FakeScheduler();
    const tickHub = new NotificationHub();
    const ticking = new Notification(NotificationType.Notification, "tick");
    void tickHub.post(ticking);
    const tickVm = new NotificationVM(ticking, tickHub, tickScheduler, 10_000, 1_000);
    const tickNames: string[] = [];
    tickVm.propertyChanged.subscribe((name) => tickNames.push(name));

    tickScheduler.advanceBy(1_000);
    expect(tickNames, "NOTIF-025: first decay tick").toEqual(["remainingMs", "opacity"]);
    tickScheduler.advanceBy(2_000);
    expect(tickNames, "NOTIF-025: each later decay tick").toEqual([
      "remainingMs",
      "opacity",
      "remainingMs",
      "opacity",
      "remainingMs",
      "opacity",
    ]);
    tickVm.dispose();

    // No tick interval (the default): no change before the resolution.
    const pollScheduler = new FakeScheduler();
    const pollHub = new NotificationHub();
    const polling = new Notification(NotificationType.Notification, "poll");
    void pollHub.post(polling);
    const pollVm = new NotificationVM(polling, pollHub, pollScheduler, 10_000);
    const pollNames: string[] = [];
    pollVm.propertyChanged.subscribe((name) => pollNames.push(name));

    pollScheduler.advanceBy(3_000);
    expect(pollNames, "NOTIF-025: no tick interval sends no tick change").toEqual([]);
    pollVm.dispose();

    // Late construction: the hub resolved the notification before the VM was built.
    const lateScheduler = new FakeScheduler();
    const lateHub = new NotificationHub();
    const late = new Notification(NotificationType.Notification, "late");
    const latePosted = lateHub.post(late);
    lateHub.resolve(late, NotificationReaction.Approve);
    await expect(latePosted).resolves.toBe(NotificationReaction.Approve);

    const lateVm = new NotificationVM(late, lateHub, lateScheduler, 10_000);

    expect(lateVm.isResolved, "NOTIF-025: late construction reports IsResolved false").toBe(
      false,
    );
    lateScheduler.advanceBy(10_000);
    expect(lateVm.isResolved, "NOTIF-025: the late VM resolves at expiry").toBe(true);
    lateVm.dispose();
  });
});

describe("NOTIF-026", () => {
  it("a no-expiry VM stays pending at full opacity past its lifespan until it is resolved", async () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "sticky");
    const posted = hub.post(notification);
    const sticky = NotificationVM.withoutExpiry(notification, hub, scheduler);

    scheduler.advanceBy(120_000);
    let pending: readonly Notification[] = [];
    hub.pending.subscribe((list) => (pending = list)).unsubscribe();
    expect(pending, "NOTIF-026: the notification is still pending after 120 s").toContain(
      notification,
    );
    expect(sticky.isResolved, "NOTIF-026: IsResolved stays false").toBe(false);
    expect(sticky.remainingMs, "NOTIF-026: RemainingTime equals Lifespan").toBe(60_000);
    expect(sticky.opacity, "NOTIF-026: Opacity stays 1.0").toBe(1.0);

    sticky.dismissCommand.execute();
    await expect(posted).resolves.toBe(NotificationReaction.Approve);
    expect(sticky.isResolved, "NOTIF-026: IsResolved is true after dismiss").toBe(true);
    expect(sticky.remainingMs, "NOTIF-026: RemainingTime keeps Lifespan").toBe(60_000);
    expect(sticky.opacity, "NOTIF-026: Opacity keeps 1.0").toBe(1.0);
    sticky.dispose();
  });

  it("a disposed no-expiry VM keeps RemainingTime at Lifespan and Opacity at 1.0", () => {
    const scheduler = new FakeScheduler();
    const hub = new NotificationHub();
    const notification = new Notification(NotificationType.Notification, "disposed");
    void hub.post(notification);
    const vm = NotificationVM.withoutExpiry(notification, hub, scheduler);

    vm.dispose();
    scheduler.advanceBy(120_000);
    expect(vm.remainingMs, "NOTIF-026: RemainingTime keeps Lifespan after dispose").toBe(60_000);
    expect(vm.opacity, "NOTIF-026: Opacity keeps 1.0 after dispose").toBe(1.0);
  });
});

describe("NOTIF-027", () => {
  it("a post from synchronous code needs no event loop or async runtime", () => {
    const hub = new NotificationHub();
    let last: readonly Notification[] = [];
    hub.pending.subscribe((s) => {
      last = s;
    });
    const n = new Notification(NotificationType.Notification, "info");

    expect(() => void hub.post(n)).not.toThrow();

    expect(last, "NOTIF-027: the notification is pending when post returns").toContain(n);
    expect(() => void NullNotificationHub.INSTANCE.post(n)).not.toThrow();
    hub.dispose();
  });
});

describe("NOTIF-028", () => {
  it("a duplicate post of a pending notification joins the first waiter", async () => {
    const hub = new NotificationHub();
    const snapshots: (readonly Notification[])[] = [];
    hub.pending.subscribe((s) => snapshots.push([...s]));
    const n = new Notification(NotificationType.Confirmation, "same");

    const first = hub.post(n);
    const second = hub.post(n);

    expect(snapshots, "NOTIF-028: the second post emits no Pending value").toEqual([[], [n]]);

    hub.resolve(n, NotificationReaction.Reject);

    await expect(first).resolves.toBe(NotificationReaction.Reject);
    await expect(second).resolves.toBe(NotificationReaction.Reject);
    expect(snapshots).toEqual([[], [n], []]);
    hub.dispose();
  });
});
