import { describe, expect, it } from "vitest";
import { PropertyChangedMessage } from "../../../src/index.js";
import { bumpVersions, writeSources } from "../../../src/reactive/graph.js";
import {
  activateForTest,
  computedNode,
  diamond,
  hubNames,
  peek,
  read,
  stateNode,
  StubCommand,
  StubEffect,
  TestVM,
  write,
} from "./support.js";

describe("settle (R6, R8, R10)", () => {
  it("R6.9 diamond: one write evaluates B, C and D at most once each and announces D at most once", () => {
    const vm = new TestVM("diamond");
    const evaluations: string[] = [];
    const { a, d } = diamond(vm, evaluations);
    evaluations.length = 0;
    const names = hubNames(vm);

    write(a, 5);

    expect(evaluations).toEqual(["b", "c", "d"]);
    expect(peek(d.node)).toBe("6:50");
    expect(names.filter((name) => name === "diamond.d")).toHaveLength(1);
  });

  it("R6.9 diamond: two writes are two settles and announce D twice when D changed twice", () => {
    const vm = new TestVM("twice");
    const { a } = diamond(vm, []);
    const names = hubNames(vm);

    write(a, 2);
    write(a, 3);

    expect(names.filter((name) => name === "twice.d")).toHaveLength(2);
  });

  it("R8.1 one settle announces by height and index, then raises commands, then runs reactions", () => {
    const vm = new TestVM("ordered");
    const x = stateNode(vm, "x", 1);
    const y = stateNode(vm, "y", 1);
    const low = computedNode(vm, "low", () => (read(x) as number) + (read(y) as number));
    const top = computedNode(vm, "top", () => (read(low.node) as number) + 1);
    activateForTest(vm);
    const events: string[] = [];
    vm.messageHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) events.push(`hub:${message.propertyName}`);
    });
    const command = new StubCommand(
      vm.owner,
      () => (read(x) as number) > 0,
      () => {
        events.push("raise");
      },
    );
    command.canExecute();
    const effect = new StubEffect(vm.owner, () => {
      events.push(`reaction:${String(read(top.node))}`);
    });
    effect.start();
    events.length = 0;

    writeSources([
      [x, 3],
      [y, 2],
    ]);

    expect(events).toEqual(["hub:x", "hub:y", "hub:low", "hub:top", "raise", "reaction:6"]);
  });

  it("R6.1 bumping an invalidation node re-evaluates the computed over an outside input and announces only a change", () => {
    const vm = new TestVM("invalidate");
    let outside = 1;
    const label = computedNode(vm, "label", () => `value ${String(outside)}`);
    activateForTest(vm);
    const names = hubNames(vm);

    bumpVersions([label.invalidation]);
    expect(names).toEqual([]);

    outside = 2;
    bumpVersions([label.invalidation]);
    expect(names).toEqual(["invalidate.label"]);
    expect(peek(label.node)).toBe("value 2");
  });

  it("R6.4 a computed that evaluates again to an equal value is not announced, and its dependents are not evaluated", () => {
    const vm = new TestVM("parity");
    const n = stateNode(vm, "n", 1);
    const odd = computedNode(vm, "odd", () => (read(n) as number) % 2 === 1);
    let textRuns = 0;
    computedNode(vm, "text", () => {
      textRuns += 1;
      return read(odd.node) === true ? "odd" : "even";
    });
    activateForTest(vm);
    textRuns = 0;
    const names = hubNames(vm);

    write(n, 3);
    expect(names.splice(0)).toEqual(["parity.n"]);
    expect(textRuns).toBe(0);

    write(n, 4);
    expect(names.splice(0)).toEqual(["parity.n", "parity.odd", "parity.text"]);
    expect(textRuns).toBe(1);
  });

  it("R10.3 after one raise a command frame has no sources until it is evaluated again", () => {
    const vm = new TestVM("command");
    const x = stateNode(vm, "x", 1);
    let raises = 0;
    const command = new StubCommand(
      vm.owner,
      () => (read(x) as number) > 0,
      () => {
        raises += 1;
      },
    );

    expect(command.canExecute()).toBe(true);
    expect(command.sources).toHaveLength(1);

    write(x, 2);
    expect(raises).toBe(1);
    expect(command.sources).toHaveLength(0);
    expect(x.observers.size).toBe(0);

    write(x, 3);
    expect(raises).toBe(1);

    expect(command.canExecute()).toBe(true);
    write(x, 4);
    expect(raises).toBe(2);
  });
});
