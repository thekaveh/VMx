import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import { MessageHub } from "../../../src/index.js";
import { ReactiveCycleError } from "../../../src/reactive/errors.js";
import { untracked, writeSources } from "../../../src/reactive/graph.js";
import {
  activateForTest,
  computedNode,
  type Derived,
  hubNames,
  memoNode,
  peek,
  read,
  stateNode,
  TestVM,
  tick,
  write,
} from "./support.js";

describe("cycles (R16.8)", () => {
  it("R16.8 after a transient cycle is broken, every node of the cycle recovers and is announced", async () => {
    const reports = captureRxUnhandledErrors();
    const hub = new MessageHub();
    const a = new TestVM("a", hub);
    const b = new TestVM("b", hub);
    const flag = stateNode(a, "flag", false);
    const bx = stateNode(a, "bx", 0);
    const fallback = stateNode(a, "fallback", 0);
    const c: Derived = computedNode(a, "c", () =>
      read(flag) === true ? read(d.node) : read(fallback),
    );
    const d: Derived = computedNode(b, "d", () => (read(bx) as number) + (read(c.node) as number) + 1);
    activateForTest(a);
    activateForTest(b);
    const names = hubNames(a);

    // One write closes the cycle (flag) and dirties the inner node directly (bx).
    writeSources([
      [flag, true],
      [bx, 1],
    ]);
    expect(names.splice(0).sort()).toEqual(["a.bx", "a.c", "a.flag", "b.d"]);

    // The cycle is broken: c = fallback = 0, so d = 1 + 0 + 1 = 2.
    write(flag, false);
    expect(names.splice(0)).toEqual(["a.flag", "a.c", "b.d"]);
    expect(peek(d.node)).toBe(2);

    write(fallback, 5);
    expect(names.splice(0)).toEqual(["a.fallback", "a.c", "b.d"]);
    expect(peek(d.node)).toBe(7);

    await tick();
    expect(reports.length).toBeGreaterThan(0);
    expect(reports.every((error) => error instanceof ReactiveCycleError)).toBe(true);
  });

  it("R16.8 a cycle that is closed by a flag is reported as ReactiveCycleError, and opening it announces both nodes", async () => {
    const reports = captureRxUnhandledErrors();
    const closeReadOpen = (reads: ("ping" | "pong")[]): string[] => {
      const vm = new TestVM("loop");
      const closed = stateNode(vm, "closed", false);
      const n = stateNode(vm, "n", 1);
      const ping = computedNode(vm, "ping", () => (read(closed) === true ? (read(pong.node) as number) + 1 : read(n)));
      const pong = computedNode(vm, "pong", () => (read(ping.node) as number) + 1);
      activateForTest(vm);
      expect(peek(pong.node)).toBe(2);

      write(closed, true);
      const readers: Record<"ping" | "pong", Derived> = { ping, pong };
      for (const name of reads) {
        expect(() => read(readers[name].node)).toThrow(ReactiveCycleError);
      }
      const names = hubNames(vm);
      write(closed, false);
      return names.splice(0);
    };

    expect(closeReadOpen(["ping", "pong"])).toEqual(["loop.closed", "loop.ping", "loop.pong"]);
    expect(closeReadOpen(["ping"])).toEqual(["loop.closed", "loop.ping", "loop.pong"]);
    await tick();
    expect(reports.length).toBeGreaterThan(0);
  });

  it("R16.8 a cycle through a private memo of one view-model and a computed of another throws ReactiveCycleError and recovers", async () => {
    const reports = captureRxUnhandledErrors();
    const hub = new MessageHub();
    const left = new TestVM("left", hub);
    const right = new TestVM("right", hub);
    const linked = stateNode(left, "linked", false);
    const base = stateNode(left, "base", 1);
    const mirror = memoNode(left, () => (read(linked) === true ? read(total.node) : read(base)));
    const total: Derived = computedNode(right, "total", () => (read(mirror.node) as number) + 10);
    activateForTest(right);
    expect(peek(total.node)).toBe(11);

    write(linked, true);
    expect(() => read(total.node)).toThrow(ReactiveCycleError);
    const names = hubNames(right);

    write(linked, false);
    expect(peek(total.node)).toBe(11);
    expect(names.filter((name) => name.startsWith("right."))).toEqual(["right.total"]);

    write(base, 2);
    expect(peek(total.node)).toBe(12);
    await tick();
    expect(reports.length).toBeGreaterThan(0);
    expect(reports.every((error) => error instanceof ReactiveCycleError)).toBe(true);
  });

  it("R16.8 a self-read through untracked() is still a cycle", () => {
    const vm = new TestVM("self");
    const self: Derived = computedNode(vm, "value", () => (untracked(() => read(self.node)) as number) + 1);
    activateForTest(vm);

    expect(() => read(self.node)).toThrow(ReactiveCycleError);
  });

  it("R16.8 a memo that reads itself throws ReactiveCycleError", () => {
    const vm = new TestVM("memo");
    const self: Derived = memoNode(vm, () => (read(self.node) as number) + 1);

    expect(() => read(self.node)).toThrow(ReactiveCycleError);
  });
});
