import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { bumpVersions, change } from "../../../src/reactive/graph.js";
import {
  activateForTest,
  computedNode,
  hubNames,
  peek,
  read,
  stateNode,
  StubEffect,
  TestVM,
  tick,
  write,
} from "./support.js";

function messages(reports: unknown[]): string[] {
  return reports.map((error) => (error instanceof Error ? error.message : String(error)));
}

describe("errors (R6.10, R16)", () => {
  it("R6.10 an equality runs untracked and as an evaluation frame: its reads add no dependency, and a write inside it throws", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("equality");
    const gate = stateNode(vm, "gate", 1);
    const other = stateNode(vm, "other", 1);
    const target = stateNode(vm, "target", 1, (a, b) => {
      read(gate);
      return Object.is(a, b);
    });
    const writing = stateNode(vm, "writing", 1, () => {
      write(other, 2);
      return true;
    });
    const effect = new StubEffect(vm.owner, () => {
      write(target, 2);
    });

    effect.start();
    expect(effect.sources).toHaveLength(0);
    expect(gate.observers.size).toBe(0);
    expect(peek(target)).toBe(2);

    expect(write(writing, 2)).toBe(true);
    expect(peek(writing)).toBe(2);
    expect(peek(other)).toBe(1);
    await tick();
    expect(reports).toHaveLength(1);
    expect(reports[0]).toBeInstanceOf(ReactiveWriteError);
  });

  it("R16.11 a throwing equality counts as not equal: the write is accepted and announced, and each call is reported once", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("throwing");
    const n = stateNode(vm, "n", 1, () => {
      throw new Error("equality failed");
    });
    const names = hubNames(vm);

    expect(write(n, 1)).toBe(true);
    expect(write(n, 2)).toBe(true);
    expect(names).toEqual(["throwing.n", "throwing.n"]);

    await tick();
    expect(messages(reports)).toEqual(["equality failed", "equality failed"]);
  });

  it("R16.1 a throwing computed enters error state, is not memoized, and rethrows on each read", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("errors");
    const level = stateNode(vm, "level", 1);
    let calls = 0;
    const reading = computedNode(vm, "reading", () => {
      calls += 1;
      const value = read(level) as number;
      if (value < 0) throw new Error(`bad level ${String(value)}`);
      return value;
    });
    activateForTest(vm);
    const names = hubNames(vm);

    write(level, -1);
    expect(names.splice(0)).toEqual(["errors.level", "errors.reading"]);

    calls = 0;
    expect(() => read(reading.node)).toThrow("bad level -1");
    expect(() => read(reading.node)).toThrow("bad level -1");
    expect(calls).toBe(2);

    await tick();
    expect(messages(reports)).toEqual(["bad level -1"]);
  });

  it("R16.2 two errors with the same prototype, name and message keep one error state and are not announced again", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("same");
    const other = stateNode(vm, "other", 1);
    computedNode(vm, "failing", () => {
      read(other);
      throw new Error("fixed");
    });
    activateForTest(vm);
    const names = hubNames(vm);

    write(other, 2);
    expect(names.splice(0)).toEqual(["same.other"]);

    await tick();
    expect(reports).toHaveLength(0);
  });

  it("R16.3 each change into error state, and each change to a different error, is reported once by the settle that finds it", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("reports");
    const level = stateNode(vm, "level", 1);
    const reading = computedNode(vm, "reading", () => {
      const value = read(level) as number;
      if (value < 0) throw new Error(`bad level ${String(value)}`);
      return value;
    });
    activateForTest(vm);

    write(level, -1);
    write(level, -2);
    write(level, 3);
    write(level, -4);
    expect(() => read(reading.node)).toThrow("bad level -4");

    await tick();
    expect(messages(reports)).toEqual(["bad level -1", "bad level -2", "bad level -4"]);
  });

  it("R16.3 an error that a read inside a change scope finds goes to that reader: it is announced once and not reported", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("scope");
    const level = stateNode(vm, "level", 1);
    const reading = computedNode(vm, "reading", () => {
      const value = read(level) as number;
      if (value < 0) throw new Error(`bad level ${String(value)}`);
      return value;
    });
    activateForTest(vm);
    const names = hubNames(vm);

    change(() => {
      write(level, -1);
      expect(() => read(reading.node)).toThrow("bad level -1");
    });

    expect(names).toEqual(["scope.level", "scope.reading"]);
    await tick();
    expect(reports).toHaveLength(0);
  });

  it("R16.7 a write inside an evaluation frame throws ReactiveWriteError and applies nothing", () => {
    const vm = new TestVM("writer");
    const n = stateNode(vm, "n", 1);
    const writes = computedNode(vm, "writes", () => {
      write(n, 5);
      return 0;
    });
    const bumps = computedNode(vm, "bumps", () => {
      bumpVersions([n]);
      return 0;
    });
    activateForTest(vm);
    const names = hubNames(vm);

    expect(() => read(writes.node)).toThrow(ReactiveWriteError);
    expect(() => read(bumps.node)).toThrow(ReactiveWriteError);
    expect(peek(n)).toBe(1);
    expect(names).toEqual([]);
  });
});
