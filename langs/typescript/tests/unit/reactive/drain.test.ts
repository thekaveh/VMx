import { afterEach, describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import { MessageHub } from "../../../src/index.js";
import { developmentDiagnosticsFor, setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { flushProducer, type NodeOwner, ReactiveNode, writeSources } from "../../../src/reactive/graph.js";
import {
  activateForTest,
  computedNode,
  peek,
  read,
  recordDeliveries,
  stateNode,
  StubCommand,
  StubEffect,
  TestVM,
  tick,
  write,
} from "./support.js";

afterEach(() => {
  setReactiveDevelopmentDiagnostics(null);
});

/** Runs `fn` and returns the error it throws, or undefined. */
function thrownBy(fn: () => void): unknown {
  try {
    fn();
  } catch (error) {
    return error;
  }
  return undefined;
}

describe("drain (R8, R9, R16.10, R19)", () => {
  it("R9.2 a queued run is skipped when an effect's own write was read after it, and a reaction that read a value before its write runs again", () => {
    const vm = new TestVM("skip");
    const x = stateNode(vm, "x", 0);
    const y = stateNode(vm, "y", 0);
    const seen: unknown[] = [];
    let runs = 0;
    const writesThenReads = new StubEffect(vm.owner, () => {
      runs += 1;
      const value = read(x) as number;
      if (value > 0) write(y, value * 2);
      seen.push(read(y));
    });
    writesThenReads.start();
    write(x, 1);
    expect(runs).toBe(2);
    expect(seen).toEqual([0, 2]);

    const z = stateNode(vm, "z", 0);
    const w = stateNode(vm, "w", 0);
    const reads: unknown[] = [];
    let reRuns = 0;
    const readsThenWrites = new StubEffect(vm.owner, () => {
      reRuns += 1;
      const before = read(w);
      reads.push(before);
      const trigger = read(z) as number;
      if (trigger > 0 && before !== trigger * 2) write(w, trigger * 2);
    });
    readsThenWrites.start();
    write(z, 1);
    expect(reRuns).toBe(3);
    expect(reads).toEqual([0, 0, 2]);
  });

  it("R9.2 two effects that write each other's inputs converge without the overflow bound", () => {
    const vm = new TestVM("pair");
    const celsius = stateNode(vm, "celsius", 0);
    const fahrenheit = stateNode(vm, "fahrenheit", 32);
    let runs = 0;
    const toFahrenheit = new StubEffect(vm.owner, () => {
      runs += 1;
      write(fahrenheit, ((read(celsius) as number) * 9) / 5 + 32);
    });
    const toCelsius = new StubEffect(vm.owner, () => {
      runs += 1;
      write(celsius, (((read(fahrenheit) as number) - 32) * 5) / 9);
    });
    toFahrenheit.start();
    toCelsius.start();
    runs = 0;

    write(celsius, 100);
    expect(peek(fahrenheit)).toBe(212);
    expect(peek(celsius)).toBe(100);
    expect(runs).toBeLessThanOrEqual(4);

    write(fahrenheit, 32);
    expect(peek(celsius)).toBe(0);
  });

  it("R9.3 a write made during the drain appends its entries and returns, so the outermost write returns with an empty queue (R8.2 settles stay FIFO)", () => {
    const vm = new TestVM("chain");
    const n = stateNode(vm, "n", 0);
    const next = computedNode(vm, "next", () => (read(n) as number) + 1);
    activateForTest(vm);
    const order: string[] = [];
    let depth = 0;
    let deepest = 0;
    vm.propertyChanged.subscribe((name) => {
      depth += 1;
      deepest = Math.max(deepest, depth);
      order.push(`${name}=${String(name === "n" ? peek(n) : peek(next.node))}`);
      if (name === "n" && (peek(n) as number) < 5) write(n, (peek(n) as number) + 1);
      depth -= 1;
    });

    write(n, 1);

    expect(order).toEqual(["n=1", "next=3", "n=2", "next=4", "n=3", "next=5", "n=4", "next=6", "n=5", "next=6"]);
    expect(deepest).toBe(1);
  });

  it("R9.4 a name that an outer settle and a nested settle both change is announced by both", () => {
    const vm = new TestVM("lossless");
    const a = stateNode(vm, "a", 1);
    const b = computedNode(vm, "b", () => (read(a) as number) + 1);
    const c = computedNode(vm, "c", () => (read(a) as number) * 10);
    const d = computedNode(vm, "d", () => `${String(read(b.node))}:${String(read(c.node))}`);
    activateForTest(vm);
    const values: string[] = [];
    vm.propertyChanged.subscribe((name) => {
      if (name === "a" && peek(a) === 2) write(a, 3);
      if (name === "d") values.push(String(peek(d.node)));
    });

    write(a, 2);

    expect(values).toEqual(["4:30", "4:30"]);
  });

  it("R9.6 with the override on, one entry repeated more than 10,000 times throws ReactiveOverflowError; with it off, a run of 12,000 completes", () => {
    setReactiveDevelopmentDiagnostics(true);
    const vm = new TestVM("runaway");
    const go = stateNode(vm, "go", false);
    const count = stateNode(vm, "count", 0);
    const effect = new StubEffect(vm.owner, () => {
      if (read(go) === true) {
        const current = read(count) as number;
        if (current < Number.POSITIVE_INFINITY) write(count, current + 1);
      }
    });
    effect.start();

    const error = thrownBy(() => {
      write(go, true);
    });
    expect(error).toBeInstanceOf(ReactiveOverflowError);
    expect((error as Error).message).toMatch(
      /^Reactive drain processed one entry more than 10000 times; cycle involving: .*TestVM\(runaway\):effect#\d+ x\d+/,
    );
    // The rest of the queue was abandoned; the graph still works.
    const before = peek(count);
    write(go, false);
    expect(peek(count)).toBe(before);

    setReactiveDevelopmentDiagnostics(false);
    const quiet = new TestVM("runaway-off");
    const quietGo = stateNode(quiet, "go", false);
    const quietCount = stateNode(quiet, "count", 0);
    const quietEffect = new StubEffect(quiet.owner, () => {
      if (read(quietGo) === true) {
        const current = read(quietCount) as number;
        if (current < 12_000) write(quietCount, current + 1);
      }
    });
    quietEffect.start();
    write(quietGo, true);
    expect(peek(quietCount)).toBe(12_000);
  });

  it("R19.11 with the override null, the bound follows the bound owner's switch: a drain whose owner has it off runs 12,000 times, and one whose owner has it on overflows", () => {
    setReactiveDevelopmentDiagnostics(null);
    const quiet = new TestVM("quiet", undefined, false);
    const quietGo = stateNode(quiet, "go", false);
    const quietCount = stateNode(quiet, "count", 0);
    const quietEffect = new StubEffect(quiet.owner, () => {
      if (read(quietGo) === true) {
        const current = read(quietCount) as number;
        if (current < 12_000) write(quietCount, current + 1);
      }
    });
    quietEffect.start();
    write(quietGo, true);
    expect(peek(quietCount)).toBe(12_000);

    const loud = new TestVM("loud");
    const loudGo = stateNode(loud, "go", false);
    const loudCount = stateNode(loud, "count", 0);
    const loudEffect = new StubEffect(loud.owner, () => {
      if (read(loudGo) === true) write(loudCount, (read(loudCount) as number) + 1);
    });
    loudEffect.start();
    const error = thrownBy(() => {
      write(loudGo, true);
    });
    expect(error).toBeInstanceOf(ReactiveOverflowError);
  });

  it("R19.11 a re-entrant write by a second owner keeps the bound owner of the active drain", () => {
    setReactiveDevelopmentDiagnostics(null);
    /** A `relay` effect sets `counter`'s go once `relay`'s trigger is true; a `counter` effect counts to 12,000. */
    const relayThenCount = (relay: TestVM, counter: TestVM): { error: unknown; count: unknown } => {
      const trigger = stateNode(relay, "trigger", false);
      const go = stateNode(counter, "go", false);
      const count = stateNode(counter, "count", 0);
      new StubEffect(relay.owner, () => {
        if (read(trigger) === true) write(go, true);
      }).start();
      new StubEffect(counter.owner, () => {
        if (read(go) !== true) return;
        const current = read(count) as number;
        if (current < 12_000) write(count, current + 1);
      }).start();
      const error = thrownBy(() => {
        write(trigger, true);
      });
      return { error, count: peek(count) };
    };
    const quiet = new TestVM("quiet", undefined, false);
    const loud = new TestVM("loud");

    expect(relayThenCount(quiet, loud)).toEqual({ error: undefined, count: 12_000 });
    expect(relayThenCount(loud, quiet).error).toBeInstanceOf(ReactiveOverflowError);
  });

  it("R19.11 a drain with no bound owner takes the Node default", () => {
    setReactiveDevelopmentDiagnostics(null);
    expect(developmentDiagnosticsFor(null)).toBe(true);
    const free = new ReactiveNode("state", null, "free", 0, Object.is);
    free.publish = () => {
      const value = free.value as number;
      if (value < 12_000) write(free, value + 1);
    };

    expect(() => writeSources([[free, 1]])).toThrow(ReactiveOverflowError);
  });

  it("R8.3 each announcement is one helper call, hub message first; R9.7 inside hub.batch the local name is emitted at once and the hub message waits", () => {
    const vm = new TestVM("batch");
    const a = stateNode(vm, "a", 1);
    computedNode(vm, "b", () => read(a));
    activateForTest(vm);
    const events = recordDeliveries(vm);

    write(a, 2);
    expect(events.splice(0)).toEqual(["hub:batch.a", "local:batch.a", "hub:batch.b", "local:batch.b"]);

    vm.messageHub.batch(() => {
      write(a, 3);
      expect(events.splice(0)).toEqual(["local:batch.a", "local:batch.b"]);
    });
    expect(events.splice(0)).toEqual(["hub:batch.a", "hub:batch.b"]);
  });

  it("R9.8 a producer flush delivers the queued announcements up to the owner's last one and leaves raises and runs in place", () => {
    const events: string[] = [];
    const q = new TestVM("q");
    const p = new TestVM("p");
    const q1 = stateNode(q, "q1", 1);
    const p1 = stateNode(p, "p1", 1);
    computedNode(p, "p2", () => (read(p1) as number) + 1);
    activateForTest(p);
    const command = new StubCommand(
      q.owner,
      () => (read(q1) as number) > 0,
      () => {
        events.push("raise");
      },
    );
    command.canExecute();
    const effect = new StubEffect(p.owner, () => {
      read(p1);
      events.push("effect");
    });
    effect.start();
    events.length = 0;
    q.propertyChanged.subscribe((name) => {
      events.push(`Q:${name}`);
      if (name === "q1") flushProducer(p.owner);
    });
    p.propertyChanged.subscribe((name) => {
      events.push(`P:${name}`);
    });

    writeSources([
      [q1, 2],
      [p1, 2],
    ]);

    expect(events).toEqual(["Q:q1", "P:p1", "P:p2", "raise", "effect"]);
  });

  it("R9.6, R9.8 a producer flush counts its deliveries toward the development bound", () => {
    /** Each delivery of p1 writes p1 again; the q1 observer flushes p, so the loop runs inside one flush. */
    const flushLoop = (diagnostics: boolean): { error: unknown; p1: unknown } => {
      setReactiveDevelopmentDiagnostics(diagnostics);
      const q = new TestVM("q");
      const p = new TestVM("p");
      const q1 = stateNode(q, "q1", 0);
      const p1 = stateNode(p, "p1", 0);
      q.propertyChanged.subscribe((name) => {
        if (name === "q1") flushProducer(p.owner);
      });
      p.propertyChanged.subscribe((name) => {
        const current = peek(p1) as number;
        if (name === "p1" && current < 12_000) write(p1, current + 1);
      });
      const error = thrownBy(() => {
        writeSources([
          [q1, 1],
          [p1, 1],
        ]);
      });
      return { error, p1: peek(p1) };
    };

    const on = flushLoop(true);
    expect(on.error).toBeInstanceOf(ReactiveOverflowError);
    expect((on.error as Error).message).toMatch(/cycle involving: TestVM\(p\)\.p1 x10001/);

    const off = flushLoop(false);
    expect(off.error).toBeUndefined();
    expect(off.p1).toBe(12_000);
  });

  it("R9.6 a fan-out to many view-models with one class and name is delivered in full", () => {
    setReactiveDevelopmentDiagnostics(true);
    let delivered = 0;
    const nodes: ReactiveNode[] = [];
    for (let i = 0; i < 10_001; i += 1) {
      const owner: NodeOwner = { disposing: false, label: "Row(row)", developmentDiagnostics: true };
      const node = new ReactiveNode("state", owner, "s", 0, Object.is);
      node.publish = () => {
        delivered += 1;
      };
      nodes.push(node);
    }

    expect(writeSources(nodes.map((node) => [node, 1] as const))).toBe(true);
    expect(delivered).toBe(10_001);
  });

  it("R16.10 a failing run goes to the stream-fed route, and the drain delivers the rest of the queue", async () => {
    const reports = captureRxUnhandledErrors();
    const vm = new TestVM("failing");
    const x = stateNode(vm, "x", 1);
    const ran: string[] = [];
    const first = new StubEffect(vm.owner, () => {
      if ((read(x) as number) > 1) throw new Error("effect failed");
      ran.push("first");
    });
    const second = new StubEffect(vm.owner, () => {
      read(x);
      ran.push("second");
    });
    first.start();
    second.start();
    ran.length = 0;

    write(x, 2);

    expect(ran).toEqual(["second"]);
    await tick();
    expect(reports.map((error) => (error as Error).message)).toEqual(["effect failed"]);
  });

  it("R8.3 a hub that is not a batch holds nothing: a direct send is delivered at once", () => {
    const hub = new MessageHub();
    const vm = new TestVM("hub", hub);
    const names: string[] = recordDeliveries(vm);
    vm.announce("direct");
    expect(names).toEqual(["hub:hub.direct", "local:hub.direct"]);
  });
});
