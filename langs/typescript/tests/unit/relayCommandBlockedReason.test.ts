/**
 * Rule 4 of the blocked reason (spec 04 §5.1, ADR-0330): a reason function
 * that raises is treated like a predicate that raises. It blocks CanExecute,
 * reports no reason, and propagates nothing. A unit test with no conformance
 * ID; CMD-027 and CMD-028 cover the other rules.
 */
import { describe, expect, it, vi } from "vitest";
import {
  AsyncRelayCommand,
  RelayCommand,
  RelayCommandOf,
} from "../../src/index.js";

const raises = (): string | null => {
  throw new Error("reason failed");
};

describe("a raising blocked reason function", () => {
  it("blocks a relay command, reports no reason, and propagates nothing", () => {
    const task = vi.fn();
    const cmd = RelayCommand.builder().task(task).blockedReason(raises).build();

    expect(() => cmd.canExecute()).not.toThrow();
    expect(cmd.canExecute()).toBe(false);
    expect(cmd.blockedReason()).toBeNull();
    expect(() => cmd.execute()).not.toThrow();
    expect(task).not.toHaveBeenCalled();
  });

  it("blocks a parameterized command and reports no reason", () => {
    const task = vi.fn();
    const cmd = RelayCommandOf.builder<number>(task)
      .blockedReason(() => {
        throw new Error("reason failed");
      })
      .build();

    expect(cmd.canExecute(1)).toBe(false);
    expect(cmd.blockedReason(1)).toBeNull();
    expect(() => cmd.execute(1)).not.toThrow();
    expect(task).not.toHaveBeenCalled();
  });

  it("blocks an async command, reports no reason, and resolves without running", async () => {
    const task = vi.fn(() => Promise.resolve());
    const cmd = AsyncRelayCommand.builder().task(task).blockedReason(raises).build();

    expect(cmd.canExecute()).toBe(false);
    expect(cmd.blockedReason()).toBeNull();
    await expect(cmd.executeAsync()).resolves.toBeUndefined();
    expect(task).not.toHaveBeenCalled();
  });
});
