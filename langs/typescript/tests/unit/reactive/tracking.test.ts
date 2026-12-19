import { describe, expect, it } from "vitest";
import { ConstructionStatus } from "../../../src/index.js";
import { DerivedNode, readDerived, readSource, untracked } from "../../../src/reactive/graph.js";
import { activateForTest, computedNode, peek, read, stateNode, StubEffect, TestVM, write } from "./support.js";

describe("tracking (R5)", () => {
  it("R5.2 a frame records each read with the version it read, and each run replaces its dependency set", () => {
    const vm = new TestVM("frame");
    const flag = stateNode(vm, "flag", true);
    const a = stateNode(vm, "a", 1);
    const b = stateNode(vm, "b", 2);
    const seen: unknown[] = [];
    const effect = new StubEffect(vm.owner, () => {
      seen.push(read(flag) === true ? read(a) : read(b));
    });

    effect.start();
    expect(effect.sources.map((node) => node.name)).toEqual(["flag", "a"]);
    expect(effect.sourceVersions).toEqual([flag.version, a.version]);

    write(flag, false);
    expect(seen).toEqual([1, 2]);
    expect(effect.sources.map((node) => node.name)).toEqual(["flag", "b"]);
    expect(a.observers.size).toBe(0);
    expect(b.observers.has(effect)).toBe(true);
  });

  it("R5.3 a read through a callback option and a read of a sibling view-model's state belong to the running frame", () => {
    const owner = new TestVM("owner");
    const sibling = new TestVM("sibling");
    const label = stateNode(owner, "label", "a");
    const value = stateNode(sibling, "value", 1);
    const options = { label: (): unknown => read(label) };
    const seen: unknown[] = [];
    const effect = new StubEffect(owner.owner, () => {
      seen.push(options.label(), read(value));
    });

    effect.start();
    expect(effect.sources.map((node) => node.name)).toEqual(["label", "value"]);
    expect(seen).toEqual(["a", 1]);
  });

  it("R5.4 a read of an activated computed records an edge to the computed node only, with the version it read", () => {
    const vm = new TestVM("computed");
    const x = stateNode(vm, "x", 1);
    const double = computedNode(vm, "double", () => (read(x) as number) * 2);
    activateForTest(vm);
    const seen: unknown[] = [];
    const effect = new StubEffect(vm.owner, () => {
      seen.push(read(double.node));
    });

    effect.start();
    expect(effect.sources.map((node) => node.name)).toEqual(["double"]);
    expect(effect.sourceVersions).toEqual([double.node.version]);

    write(x, 2);
    expect(seen).toEqual([2, 4]);
  });

  it("R5.5 untracked(), peek() and a read outside every frame record nothing, and a node never depends on itself", () => {
    const vm = new TestVM("untracked");
    const a = stateNode(vm, "a", 1);
    const b = stateNode(vm, "b", 2);
    expect(read(a)).toBe(1);
    expect(a.observers.size).toBe(0);

    const seen: unknown[] = [];
    const effect = new StubEffect(vm.owner, () => {
      seen.push(untracked(() => read(a)), peek(b));
    });
    effect.start();
    expect(effect.sources.length).toBe(0);
    expect(seen).toEqual([1, 2]);

    // A computed that reads its own node through a source read: the read is not an edge.
    const self: DerivedNode = new DerivedNode(
      "memo",
      vm.owner,
      "self",
      () => ((readSource(self) as number | undefined) ?? 0) + 1,
      Object.is,
    );
    expect(readDerived(self)).toBe(1);
    expect(self.sources.length).toBe(0);
  });

  it("R5.6 a read after the owner published Disposed returns the last value and records nothing", () => {
    const vm = new TestVM("disposed");
    const x = stateNode(vm, "x", 1);
    const doubled = computedNode(vm, "doubled", () => (read(x) as number) * 2);
    activateForTest(vm);
    expect(peek(doubled.node)).toBe(2);

    vm.dispose();
    expect(vm.status).toBe(ConstructionStatus.Disposed);

    const other = new TestVM("reader");
    const seen: unknown[] = [];
    const effect = new StubEffect(other.owner, () => {
      seen.push(read(doubled.node), read(x));
    });
    effect.start();
    expect(seen).toEqual([2, 1]);
    expect(effect.sources.length).toBe(0);
    expect(doubled.node.observers.size).toBe(0);
  });
});
