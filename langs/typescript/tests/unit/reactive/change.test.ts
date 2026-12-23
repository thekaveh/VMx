import { describe, expect, it } from "vitest";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { change } from "../../../src/reactive/graph.js";
import {
  activateForTest,
  computedNode,
  diamond,
  hubNames,
  peek,
  read,
  stateNode,
  StubEffect,
  TestVM,
  write,
} from "./support.js";

describe("change scopes (R7)", () => {
  it("R7.1 writes inside one scope settle once, a value that changed back is not announced, and a read in the scope is fresh", () => {
    const vm = new TestVM("scope");
    const a = stateNode(vm, "a", 1);
    const twice = computedNode(vm, "twice", () => (read(a) as number) * 2);
    activateForTest(vm);
    const names = hubNames(vm);
    const inside: unknown[] = [];

    change(() => {
      write(a, 2);
      inside.push(read(twice.node));
      write(a, 3);
    });
    expect(inside).toEqual([4]);
    expect(names.splice(0)).toEqual(["scope.a", "scope.twice"]);

    change(() => {
      write(a, 9);
      write(a, 3);
    });
    expect(names.splice(0)).toEqual([]);
    expect(peek(twice.node)).toBe(6);
  });

  it("R7.2 a reaction that starts inside a scope runs at once, and the scope's writes still settle at its exit", () => {
    const vm = new TestVM("starting");
    const a = stateNode(vm, "a", 1);
    const names = hubNames(vm);
    const seen: unknown[] = [];

    change(() => {
      write(a, 2);
      new StubEffect(vm.owner, () => seen.push(read(a))).start();
      expect([seen, names]).toEqual([[2], []]);
      write(a, 3);
    });
    expect(names).toEqual(["starting.a"]);
    expect(seen).toEqual([2, 3]);
  });

  it("R7.2 nested scopes flatten: the outermost exit settles once for every write of the scope", () => {
    const vm = new TestVM("nested");
    const a = stateNode(vm, "a", 1);
    const twice = computedNode(vm, "twice", () => (read(a) as number) * 2);
    activateForTest(vm);
    const names = hubNames(vm);

    change(() => {
      write(a, 2);
      change(() => {
        write(a, 4);
      });
      expect(names.splice(0)).toEqual([]);
    });

    expect(names.splice(0)).toEqual(["nested.a", "nested.twice"]);
    expect(peek(twice.node)).toBe(8);
  });

  it("R7.1 a throwing body keeps its writes, settles and drains, and rethrows its own error (R7.3)", () => {
    const vm = new TestVM("throws");
    const a = stateNode(vm, "a", 1);
    const twice = computedNode(vm, "twice", () => (read(a) as number) * 2);
    activateForTest(vm);
    const names = hubNames(vm);

    expect(() =>
      change(() => {
        write(a, 7);
        throw new Error("body failed");
      }),
    ).toThrow("body failed");

    expect(peek(a)).toBe(7);
    expect(peek(twice.node)).toBe(14);
    expect(names.splice(0)).toEqual(["throws.a", "throws.twice"]);
  });

  it("R7.4 change() inside an evaluation frame throws ReactiveWriteError", () => {
    const vm = new TestVM("frame");
    const bad = computedNode(vm, "bad", () => change(() => 1));
    activateForTest(vm);

    expect(() => read(bad.node)).toThrow(ReactiveWriteError);
  });

  it("R7.4 a change scope spans only the synchronous run: code after an await settles on its own", async () => {
    const vm = new TestVM("async");
    const a = stateNode(vm, "a", 1);
    computedNode(vm, "twice", () => (read(a) as number) * 2);
    activateForTest(vm);
    const names = hubNames(vm);

    await change(async () => {
      write(a, 2);
      expect(names.splice(0)).toEqual([]);
      await Promise.resolve();
      expect(names.splice(0)).toEqual(["async.a", "async.twice"]);
      write(a, 3);
      expect(names.splice(0)).toEqual(["async.a", "async.twice"]);
    });
  });

  it("R7.5 a change scope opens no hub batch: a direct send inside it is delivered at once, the writes at its exit", () => {
    const vm = new TestVM("direct");
    const a = stateNode(vm, "a", 1);
    activateForTest(vm);
    const names = hubNames(vm);

    change(() => {
      write(a, 2);
      vm.announce("manual");
      expect(names.splice(0)).toEqual(["direct.manual"]);
    });

    expect(names.splice(0)).toEqual(["direct.a"]);
  });

  it("R7.5 a hub batch opens no change scope: two writes are two settles", () => {
    const vm = new TestVM("batch");
    const { a } = diamond(vm, []);
    const names = hubNames(vm);

    vm.messageHub.batch(() => {
      write(a, 2);
      write(a, 3);
    });

    expect(names.filter((name) => name === "batch.d")).toHaveLength(2);
  });
});
