// Unit tests for the shared test helpers in tests/support/helpers.ts (#1890).
// They pin the run methods of DeferredScheduler and the one-action scope of
// withUnhandledErrors, which the migrated test files depend on.

import { config } from "rxjs";
import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../setup.js";
import { DeferredScheduler, withUnhandledErrors } from "../support/helpers.js";

describe("DeferredScheduler", () => {
  it("runOne runs only the work queued so far; work it schedules waits", () => {
    const scheduler = new DeferredScheduler();
    const ran: string[] = [];
    scheduler.schedule(() => {
      ran.push("a");
      scheduler.schedule(() => ran.push("c"));
    });
    scheduler.schedule(() => ran.push("b"));

    scheduler.runOne();
    expect(ran).toEqual(["a", "b"]);
    expect(scheduler.pending).toBe(1);

    scheduler.runOne();
    expect(ran).toEqual(["a", "b", "c"]);
    expect(scheduler.pending).toBe(0);
  });

  it("runAll runs work that work schedules, and clears the queue", () => {
    const scheduler = new DeferredScheduler();
    const ran: string[] = [];
    scheduler.schedule(() => {
      ran.push("a");
      scheduler.schedule(() => ran.push("c"));
    });
    scheduler.schedule(() => ran.push("b"));

    scheduler.runAll();

    expect(ran).toEqual(["a", "b", "c"]);
    expect(scheduler.pending).toBe(0);
    scheduler.runAll();
    expect(ran).toEqual(["a", "b", "c"]);
  });

  it("runFirst runs the oldest queued work only", () => {
    const scheduler = new DeferredScheduler();
    const ran: string[] = [];
    scheduler.schedule(() => ran.push("a"));
    scheduler.schedule(() => ran.push("b"));

    scheduler.runFirst();

    expect(ran).toEqual(["a"]);
    expect(scheduler.pending).toBe(1);
  });

  it("runLast runs the newest queued work only", () => {
    const scheduler = new DeferredScheduler();
    const ran: string[] = [];
    scheduler.schedule(() => ran.push("a"));
    scheduler.schedule(() => ran.push("b"));

    scheduler.runLast();

    expect(ran).toEqual(["b"]);
    expect(scheduler.pending).toBe(1);
  });

  it("runFirst and runLast on an empty queue do nothing", () => {
    const scheduler = new DeferredScheduler();

    expect(() => scheduler.runFirst()).not.toThrow();
    expect(() => scheduler.runLast()).not.toThrow();
    expect(scheduler.pending).toBe(0);
  });

  it("pending counts the queued work", () => {
    const scheduler = new DeferredScheduler();
    expect(scheduler.pending).toBe(0);

    scheduler.schedule(() => undefined);
    scheduler.schedule(() => undefined);

    expect(scheduler.pending).toBe(2);
  });
});

describe("withUnhandledErrors", () => {
  it("returns the reports raised during act and the macrotask after it", async () => {
    const late = captureRxUnhandledErrors();
    const inAct = new Error("in act");
    const inTimer = new Error("in timer scheduled by act");

    const unhandled = await withUnhandledErrors(() => {
      config.onUnhandledError?.(inAct);
      setTimeout(() => config.onUnhandledError?.(inTimer), 0);
    });

    expect(unhandled).toEqual([inAct, inTimer]);
    expect(late).toEqual([]);
  });

  it("does not return a report raised after its promise resolves", async () => {
    const late = captureRxUnhandledErrors();
    const inAct = new Error("in act");
    const afterwards = new Error("after the helper resolves");

    const unhandled = await withUnhandledErrors(() => {
      config.onUnhandledError?.(inAct);
    });
    config.onUnhandledError?.(afterwards);

    expect(unhandled).toEqual([inAct]);
    expect(late).toEqual([afterwards]);
  });

  it("awaits an asynchronous act before it collects reports", async () => {
    const inAct = new Error("after an await in act");

    const unhandled = await withUnhandledErrors(async () => {
      await Promise.resolve();
      config.onUnhandledError?.(inAct);
    });

    expect(unhandled).toEqual([inAct]);
  });

  it("restores the previous handler when act throws", async () => {
    const before = config.onUnhandledError;

    await expect(
      withUnhandledErrors(() => {
        throw new Error("boom");
      }),
    ).rejects.toThrow("boom");

    expect(config.onUnhandledError).toBe(before);
  });
});
