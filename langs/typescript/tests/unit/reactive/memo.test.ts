import { afterEach, describe, expect, it } from "vitest";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { shallowEqual } from "../../../src/reactive/equality.js";
import { change } from "../../../src/reactive/graph.js";
import { activateForTest, computedNode, hubNames, peek, read, stateNode, TestVM, write } from "./support.js";

afterEach(() => {
  setReactiveDevelopmentDiagnostics(null);
});

describe("memoization (R6.4, R6.5, R6.9, R7.2)", () => {
  it("R6.5 an equal fresh array is announced under Object.is, and shallowEqual keeps the old instance", () => {
    const vm = new TestVM("lists");
    const n = stateNode(vm, "n", 1);
    const noise = stateNode(vm, "noise", 0);
    const fresh = computedNode(vm, "fresh", () => {
      read(noise);
      return [read(n)];
    });
    const stable = computedNode(
      vm,
      "stable",
      () => {
        read(noise);
        return [read(n)];
      },
      shallowEqual,
    );
    activateForTest(vm);
    const freshBefore = peek(fresh.node);
    const stableBefore = peek(stable.node);
    const names = hubNames(vm);

    write(noise, 1);

    expect(names).toEqual(["lists.noise", "lists.fresh"]);
    expect(peek(fresh.node)).not.toBe(freshBefore);
    expect(peek(fresh.node)).toEqual(freshBefore);
    expect(peek(stable.node)).toBe(stableBefore);
  });

  it.each([false, true])(
    "R6.4 reading a memoized computed does not run its compute again (development override %s)",
    (development) => {
      setReactiveDevelopmentDiagnostics(development);
      const vm = new TestVM("counted");
      const n = stateNode(vm, "n", 1);
      let runs = 0;
      const twice = computedNode(vm, "twice", () => {
        runs += 1;
        return (read(n) as number) * 2;
      });
      activateForTest(vm);
      runs = 0;

      for (let i = 0; i < 5; i += 1) expect(read(twice.node)).toBe(2);

      expect(runs).toBe(0);
    },
  );

  it("R7.2 a change scope whose writes cancel out still evaluates dependents and announces a fresh object", () => {
    const vm = new TestVM("box");
    const x = stateNode(vm, "x", 0);
    const point = computedNode(vm, "point", () => ({ x: read(x) }));
    computedNode(vm, "label", () => `x=${String(read(x))}`);
    activateForTest(vm);
    const pointBefore = peek(point.node);
    const names = hubNames(vm);

    change(() => {
      write(x, 1);
      write(x, 0);
    });

    expect(names).toEqual(["box.point"]);
    expect(peek(point.node)).not.toBe(pointBefore);
  });

  it("R6.9 a diamond whose fresh-array branch shallowEqual stabilizes evaluates and announces the join once", () => {
    const vm = new TestVM("diamond");
    const n = stateNode(vm, "n", 1);
    const parity = computedNode(vm, "parity", () => [(read(n) as number) % 2 === 0 ? "even" : "odd"], shallowEqual);
    const size = computedNode(vm, "size", () => read(n));
    let joinedRuns = 0;
    const joined = computedNode(vm, "joined", () => {
      joinedRuns += 1;
      return `${(read(parity.node) as string[]).join("")}:${String(read(size.node))}`;
    });
    activateForTest(vm);
    const parityBefore = peek(parity.node);
    joinedRuns = 0;
    const names = hubNames(vm);

    write(n, 3);

    expect(peek(parity.node)).toBe(parityBefore);
    expect(joinedRuns).toBe(1);
    expect(names).toEqual(["diamond.n", "diamond.size", "diamond.joined"]);
    expect(peek(joined.node)).toBe("odd:3");
  });

  it("R6.4 shallowEqual compares arrays by item and plain objects by own enumerable keys", () => {
    const bare = (entries: object): object => Object.assign(Object.create(null) as object, entries);
    const cases: [string, unknown, unknown, boolean][] = [
      ["equal arrays", [1, "a"], [1, "a"], true],
      ["unequal arrays", [1, 2], [1, 3], false],
      ["arrays of different length", [1], [1, 2], false],
      ["equal plain objects", { a: 1, b: "x" }, { a: 1, b: "x" }, true],
      ["unequal plain objects", { a: 1 }, { a: 2 }, false],
      ["objects with a different number of keys", { a: 1 }, { a: 1, b: 2 }, false],
      ["objects with different keys of one count", { a: undefined }, { b: undefined }, false],
      ["two null-prototype objects", bare({ a: 1 }), bare({ a: 1 }), true],
      ["two Date objects", new Date(0), new Date(0), false],
      ["an array and an object", [1], { 0: 1 }, false],
      ["null and {}", null, {}, false],
      ["NaN and NaN", NaN, NaN, true],
    ];

    for (const [label, a, b, expected] of cases) {
      expect(shallowEqual(a, b), label).toBe(expected);
    }
  });
});
