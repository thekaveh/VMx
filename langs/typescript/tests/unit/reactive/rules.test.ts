import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import { developmentDiagnosticsFor, setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { type NodeOwner, ReactiveNode, drain, enqueue } from "../../../src/reactive/graph.js";
import {
  StubEffect,
  TestVM,
  activateForTest,
  computedNode,
  hubNames,
  memoNode,
  read,
  stateNode,
  tick,
  write,
} from "./support.js";

/** An owner whose disposal the test controls (R6.2, R9.5). */
function gateOwner(label: string): { owner: NodeOwner; state: { gone: boolean } } {
  const state = { gone: false };
  const owner: NodeOwner = {
    get disposing(): boolean {
      return state.gone;
    },
    label,
    developmentDiagnostics: true,
  };
  return { owner, state };
}

// The rules of the phase-1 table that no other ported case names.
describe("rules without a ported case", () => {
  it("R5.1 a read inside a frame records an edge to the node, and the frame runs again when the node changes", () => {
    const vm = new TestVM("edges");
    const s = stateNode(vm, "s", 1);
    const runs: unknown[] = [];
    const effect = new StubEffect(vm.owner, () => {
      runs.push(read(s));
    });
    effect.start();
    expect(effect.sources).toContain(s);
    write(s, 2);
    expect(runs).toEqual([1, 2]);
  });

  it("R6.2 a write that changes nothing is not accepted: it queues and announces nothing", () => {
    const vm = new TestVM("accept");
    const s = stateNode(vm, "s", 1);
    const names = hubNames(vm);
    expect(write(s, 1)).toBe(false);
    expect(names).toEqual([]);
    expect(write(s, 2)).toBe(true);
    expect(names).toEqual(["accept.s"]);
  });

  it("R6.2 a write from an owner that published Disposed is ignored without an error", () => {
    const { owner, state } = gateOwner("Gone(x)");
    const s = new ReactiveNode("state", owner, "s", 1, Object.is);
    state.gone = true;
    expect(() => write(s, 2)).not.toThrow();
    expect(s.value).toBe(1);
  });

  it("R6.3 an accepted write adds one to the version of the changed node and brings its dependents up to date", () => {
    const vm = new TestVM("commit");
    const s = stateNode(vm, "s", 1);
    const a = computedNode(vm, "a", () => read(s));
    const b = computedNode(vm, "b", () => read(a.node));
    activateForTest(vm);
    const sBefore = s.version;
    const bBefore = b.node.version;
    write(s, 2);
    expect(s.version).toBe(sBefore + 1);
    expect(a.node.value).toBe(2);
    expect(b.node.value).toBe(2);
    expect(b.node.version).toBeGreaterThan(bBefore);
  });

  it("R6.4 an eager computed is evaluated once per write, and a memo that no eager node reads stays dirty until it is read", () => {
    const vm = new TestVM("eager");
    const s = stateNode(vm, "s", 1);
    let publishedRuns = 0;
    let memoRuns = 0;
    computedNode(vm, "published", () => {
      publishedRuns += 1;
      return read(s);
    });
    const memo = memoNode(vm, () => {
      memoRuns += 1;
      return read(s);
    });
    activateForTest(vm);
    const publishedBefore = publishedRuns;
    write(s, 2);
    expect(publishedRuns - publishedBefore).toBe(1);
    expect(memoRuns).toBe(0);
    expect(read(memo.node)).toBe(2);
    expect(memoRuns).toBe(1);
  });

  it("R6.5 a change from a value to an error and from an error back to a value is a change, and each is announced", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("changed");
    const s = stateNode(vm, "s", 1);
    computedNode(vm, "c", () => {
      const v = read(s) as number;
      if (v === 2) throw new Error("two");
      return v;
    });
    activateForTest(vm);
    const names = hubNames(vm);
    write(s, 2);
    expect(names.splice(0)).toEqual(["changed.s", "changed.c"]);
    write(s, 3);
    expect(names.splice(0)).toEqual(["changed.s", "changed.c"]);
    await tick();
    expect(reports).toHaveLength(1);
  });

  it("R6.6 a settle delivers the announcements before the runs that its changes cause", () => {
    const vm = new TestVM("schedule");
    const s = stateNode(vm, "s", 1);
    const events: string[] = [];
    vm.messageHub.messages.subscribe(() => {
      events.push("announce");
    });
    const effect = new StubEffect(vm.owner, () => {
      read(s);
      events.push("run");
    });
    effect.start();
    events.length = 0;
    write(s, 2);
    expect(events).toEqual(["announce", "run"]);
  });

  it("R6.7 a write delivers its entries before it returns when no drain is active", () => {
    const vm = new TestVM("deliver");
    const s = stateNode(vm, "s", 1);
    const names = hubNames(vm);
    write(s, 2);
    expect(names).toEqual(["deliver.s"]);
  });

  it("R6.8 a state node has height 0, and a computed has one more than its deepest dependency", () => {
    const vm = new TestVM("height");
    const s = stateNode(vm, "s", 1);
    const a = computedNode(vm, "a", () => read(s));
    const b = computedNode(vm, "b", () => read(a.node));
    activateForTest(vm);
    expect(s.height).toBe(0);
    expect(a.node.height).toBe(1);
    expect(b.node.height).toBe(2);
  });

  it("R7.6 without a declared scope, each accepted write announces the dependents it changed, and nothing is merged", () => {
    const vm = new TestVM("merge");
    const s = stateNode(vm, "s", 1);
    const names = hubNames(vm);
    write(s, 2);
    write(s, 3);
    expect(names).toEqual(["merge.s", "merge.s"]);
  });

  it("R9.1 one drain queue delivers announce, run and raise entries in one FIFO order", () => {
    const vm = new TestVM("queue");
    const order: string[] = [];
    enqueue({
      kind: "announce",
      owner: vm.owner,
      key: "announce",
      identity: {},
      run: () => {
        order.push("announce");
      },
    });
    enqueue({
      kind: "run",
      owner: vm.owner,
      key: "run",
      identity: {},
      run: () => {
        order.push("run");
      },
    });
    enqueue({
      kind: "raise",
      owner: vm.owner,
      key: "raise",
      identity: {},
      run: () => {
        order.push("raise");
      },
    });
    drain();
    expect(order).toEqual(["announce", "run", "raise"]);
  });

  it("R9.5 an entry of a view-model that published Disposed is dropped and not delivered", () => {
    const { owner, state } = gateOwner("Gone(queue)");
    const delivered: string[] = [];
    enqueue({
      kind: "announce",
      owner,
      key: "queued",
      identity: {},
      run: () => {
        delivered.push("queued");
      },
    });
    state.gone = true;
    drain();
    expect(delivered).toEqual([]);
  });

  it("R16.9 a drain over the development bound throws ReactiveOverflowError", () => {
    setReactiveDevelopmentDiagnostics(true);
    try {
      const vm = new TestVM("overflow");
      const go = stateNode(vm, "go", false);
      const count = stateNode(vm, "count", 0);
      const effect = new StubEffect(vm.owner, () => {
        if (read(go) === true) write(count, (read(count) as number) + 1);
      });
      effect.start();
      expect(() => write(go, true)).toThrow(ReactiveOverflowError);
    } finally {
      setReactiveDevelopmentDiagnostics(null);
    }
  });

  it("R19.13 the process-wide override decides the switch for every owner, and null returns the decision to each owner", () => {
    const owner: NodeOwner = { disposing: false, label: "Switch(x)", developmentDiagnostics: false };
    try {
      setReactiveDevelopmentDiagnostics(true);
      expect(developmentDiagnosticsFor(owner)).toBe(true);
      setReactiveDevelopmentDiagnostics(false);
      expect(developmentDiagnosticsFor({ ...owner, developmentDiagnostics: true })).toBe(false);
      setReactiveDevelopmentDiagnostics(null);
      expect(developmentDiagnosticsFor(owner)).toBe(false);
      expect(developmentDiagnosticsFor({ ...owner, developmentDiagnostics: true })).toBe(true);
    } finally {
      setReactiveDevelopmentDiagnostics(null);
    }
  });
});
