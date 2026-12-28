// Registered state, computeds, signals and memos on a view-model (R3, R5.6, R6.1, R6.2, R13.3), ported from the
// prototype's state.test.ts and tracking.test.ts and extended to every rule of phase 2.
import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import {
  AggregateVM1,
  ComponentVM,
  ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  HierarchicalVM,
  PropertyChangedMessage,
  ViewModelType,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveCycleError, ReactiveOverflowError, ReactiveWriteError } from "../../../src/reactive/errors.js";
import { change, computed, invalidate, memo, observable, signal } from "../../../src/reactive/helpers.js";
import { StubEffect, tick } from "./support.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { base, captureReports, Recorder, type Services, services, Source, thrownBy } from "./vmSupport.js";

class Pair extends ComponentVM {
  declare a: number;
  declare readonly b: string;
  readonly write;
  calls = 0;

  constructor(s: Services, name = "pair") {
    super(base(s, name));
    this.write = observable(this, { a: 1, b: "x" });
    computed(this, "label");
  }

  get label(): string {
    this.calls += 1;
    return `${this.b}${String(this.a)}`;
  }
}

describe("registration (R3.1, R3.2, R3.3, R3.12)", () => {
  it("R3.1, R3.2 registration installs own accessors in key order and announces nothing; a setter assignment and a writer call are each one write", () => {
    const s = services();
    const rec = new Recorder(s.hub);
    const vm = new Pair(s);
    const a = Object.getOwnPropertyDescriptor(vm, "a");
    expect(a?.get).toBeTypeOf("function");
    expect(a?.set).toBeTypeOf("function");
    expect(a?.configurable).toBe(true);
    expect(a?.enumerable).toBe(true);
    expect(Object.keys(vm).filter((key) => key === "a" || key === "b")).toEqual(["a", "b"]);
    const label = Object.getOwnPropertyDescriptor(vm, "label");
    expect(label?.get).toBeTypeOf("function");
    expect(label?.configurable).toBe(true);
    expect(label?.enumerable).toBe(false);
    expect(vm.a).toBe(1);
    expect(vm.b).toBe("x");
    activate(vm);
    expect(rec.take()).toEqual([]);

    rec.local(vm);
    vm.a = 2;
    expect(rec.take()).toEqual(["hub:pair.a", "local:pair.a", "hub:pair.label", "local:pair.label"]);
    vm.write({ b: "y" });
    expect(vm.b).toBe("y");
    expect(rec.take()).toEqual(["hub:pair.b", "local:pair.b", "hub:pair.label", "local:pair.label"]);
    expect(vm.label).toBe("y2");
  });

  it("R3.1 the writer rejects a key that it did not register before anything is written", () => {
    const s = services();
    const vm = new Pair(s);
    const rec = new Recorder(s.hub);
    expect(() => vm.write({ a: 5, ...({ nope: 1 } as object) })).toThrow("Pair(pair): the writer has no state key 'nope'");
    expect(vm.a).toBe(1);
    expect(rec.take()).toEqual([]);
  });

  it("R3.2 an assignment to a computed whose resolved accessor has a setter reaches that setter unchanged", () => {
    const s = services();
    const assigned: unknown[] = [];
    class Range extends ComponentVM {
      declare start: number;
      constructor() {
        super(base(s, "range"));
        observable(this, { start: 0 });
        computed(this, "end");
      }
      get end(): number {
        return this.start + 10;
      }
      set end(value: number) {
        assigned.push(value);
        this.start = value - 10;
      }
    }
    const vm = new Range();
    activate(vm);
    const rec = new Recorder(s.hub);
    const value = { toString: () => "25" } as unknown as number;
    vm.end = value;
    expect(assigned).toEqual([value]);
    expect(assigned[0]).toBe(value);
    expect(rec.hubNames()).toEqual(["range.start", "range.end"]);
    expect(vm.start).toBe(15);
  });

  it("R3.3 a name that is already registered, as state or as a computed, raises before anything is registered", () => {
    const s = services();
    const vm = new Pair(s);
    expect(() => observable(vm, { a: 2 })).toThrow("Pair(pair): 'a' is already registered");
    expect(() => computed(vm, "label")).toThrow("Pair(pair): 'label' is already registered");
    class Twice extends ComponentVM {
      get x(): number {
        return 1;
      }
      get y(): number {
        return 2;
      }
    }
    const twice = new Twice(base(s, "twice"));
    expect(() => {
      computed(twice, "y", "x", "y");
    }).toThrow("Twice(twice): 'y' is already registered");
    expect(Object.getOwnPropertyDescriptor(twice, "x")).toBeUndefined();
    expect(Object.getOwnPropertyDescriptor(twice, "y")).toBeUndefined();
  });

  it("R3.3 a state key that names an accessor on the prototype chain raises before anything is registered", () => {
    class Getter extends ComponentVM {
      get g(): number {
        return 1;
      }
    }
    const vm = new Getter(base(services(), "getter"));
    expect(() => observable(vm as Getter & { fresh: number }, { fresh: 1, g: 2 })).toThrow(
      "Getter(getter): 'g' names an accessor on the prototype chain",
    );
    expect(Object.getOwnPropertyDescriptor(vm, "fresh")).toBeUndefined();
    expect(vm.g).toBe(1);
  });

  it("R3.3 a computed name without a getter on the prototype chain raises before anything is registered", () => {
    class NoGetter extends ComponentVM {
      get fine(): number {
        return 1;
      }
      method(): number {
        return 1;
      }
    }
    const vm = new NoGetter(base(services(), "plain"));
    expect(() => {
      computed(vm, "fine", "method");
    }).toThrow("NoGetter(plain): 'method' has no getter on the prototype chain");
    expect(() => {
      computed(vm as NoGetter & { missing: number }, "missing");
    }).toThrow("NoGetter(plain): 'missing' has no getter on the prototype chain");
    expect(Object.getOwnPropertyDescriptor(vm, "fine")).toBeUndefined();
  });

  it("R3.3 a member name of a VMx library class raises, for every library class in the chain", () => {
    const s = services();
    const leaf = new ComponentVM(base(s, "leaf"));
    for (const name of ["name", "hint", "type", "status", "isConstructed", "isCurrent", "hub", "propertyChanged"]) {
      expect(() => observable(leaf as ComponentVM & Record<string, unknown>, { [name]: 1 })).toThrow(
        `ComponentVM(leaf): '${name}' is a member of a VMx library class (a native node)`,
      );
    }
    expect(() => {
      computed(leaf, "status");
    }).toThrow("ComponentVM(leaf): 'status' is a member of a VMx library class (a native node)");
    const modeled = new ComponentVMOf<number>({ ...base(s, "modeled"), model: 1 });
    expect(() => {
      computed(modeled, "model");
    }).toThrow("ComponentVMOf(modeled): 'model' is a member of a VMx library class (a native node)");
    class Shell extends CompositeVM<ComponentVM> {
      get summary(): number {
        return 1;
      }
    }
    const shell = new Shell(base(s, "shell"));
    expect(() => {
      computed(shell, "summary", "current");
    }).toThrow("Shell(shell): 'current' is a member of a VMx library class (a native node)");
    expect(Object.getOwnPropertyDescriptor(shell, "summary")).toBeUndefined();
    class Direct extends ComponentVMBase {
      get type(): ViewModelType {
        return ViewModelType.Component;
      }
    }
    expect(() => {
      computed(new Direct(base(s, "direct")), "type");
    }).toThrow("Direct(direct): 'type' is a member of a VMx library class (a native node)");
    class Node extends HierarchicalVM<number, Node> {}
    const node = new Node({ ...base(s, "node"), model: 1, childrenFactory: () => [] });
    expect(() => {
      computed(node, "children");
    }).toThrow("Node(node): 'children' is a member of a VMx library class (a native node)");
  });

  it("R3.3 a name that is already an own property of the instance, such as an initialized class field, raises", () => {
    class Field extends ComponentVM {
      readonly plain: number = 3;
    }
    const vm = new Field(base(services(), "field"));
    expect(() => observable(vm as Field & { fresh: number }, { fresh: 1, plain: 4 })).toThrow(
      "Field(field): 'plain' is already an own property of the instance; declare it with 'declare'",
    );
    expect(Object.getOwnPropertyDescriptor(vm, "fresh")).toBeUndefined();
    expect(vm.plain).toBe(3);
  });

  it("R3.3 invalidate of a name that is not a registered computed raises before anything is written", () => {
    const s = services();
    const vm = new Pair(s);
    activate(vm);
    vm.calls = 0;
    expect(() => {
      invalidate(vm, "label", "a");
    }).toThrow("Pair(pair): 'a' is not a registered computed");
    expect(() => {
      invalidate(vm as Pair & { unknown: number }, "unknown");
    }).toThrow("Pair(pair): 'unknown' is not a registered computed");
    expect(() => {
      invalidate(new ComponentVM(base(s, "bare")), "status");
    }).toThrow("ComponentVM(bare): 'status' is not a registered computed");
    expect(vm.calls).toBe(0);
  });

  it("R3.3 a usage error names the class of the instance, also when a base class made the first registration", () => {
    const s = services();
    class Base extends ComponentVM {
      declare a: number;
      constructor(name: string) {
        super(base(s, name));
        observable(this, { a: 1 });
      }
    }
    class Derived extends Base {
      constructor() {
        super("derived");
        observable(this, { a: 2 });
      }
    }
    expect(() => new Derived()).toThrow("Derived(derived): 'a' is already registered");
  });

  it("R3.12 a class field that shadows a registered name fails the construct, and every later trigger raises the same error", () => {
    const s = services();
    class Shadowed extends ComponentVM {
      declare x: number;
      constructor() {
        super(base(s, "shadowed"));
        observable(this, { x: 0 });
      }
    }
    class WithField extends Shadowed {
      override x = 5;
    }
    const vm = new WithField();
    // A class field with define semantics replaced the accessor.
    expect(Object.getOwnPropertyDescriptor(vm, "x")?.value).toBe(5);
    const message = "WithField(shadowed): 'x' is shadowed by a class field; declare it with 'declare'";

    expect(() => {
      vm.construct();
    }).toThrow(message);
    expect(vm.status).toBe(ConstructionStatus.Destructed);
    expect(() => {
      vm.construct();
    }).toThrow(message);
    expect(vm.status).toBe(ConstructionStatus.Destructed);
    const errors: unknown[] = [];
    vm.propertyChanged.subscribe({ error: (error: unknown) => errors.push(error) });
    expect(errors).toHaveLength(1);
    expect((errors[0] as Error).message).toBe(message);
    expect(() => {
      activate(vm);
    }).toThrow(message);
  });

  it("R3.12 a class field that shadows a registered computed fails activation too", () => {
    const s = services();
    class Base extends ComponentVM {
      constructor() {
        super(base(s, "computed"));
        computed(this, "label");
      }
      get label(): string {
        return "base";
      }
    }
    class WithField extends Base {
      constructor() {
        super();
        // What a class field with define semantics does; TypeScript refuses a field over an inherited accessor.
        Object.defineProperty(this, "label", { value: "field", writable: true, enumerable: true, configurable: true });
      }
    }
    const vm = new WithField();
    expect(() => {
      activate(vm);
    }).toThrow("WithField(computed): 'label' is shadowed by a class field; declare it with 'declare'");
  });

  it("R4.4, R3.3 a registration inside an evaluation frame, also during an activation, throws ReactiveWriteError; in a baseline the computed enters error state", () => {
    const s = services();
    const attempts: unknown[] = [];
    class Inner extends ComponentVM {
      declare n: number;
      constructor() {
        super(base(s, "inner"));
        observable(this, { n: 0 });
        computed(this, "bad");
      }
      get bad(): number {
        attempts.push(thrownBy(() => signal(this, 1)));
        attempts.push(thrownBy(() => memo(this, () => 1)));
        attempts.push(thrownBy(() => observable(this as unknown as Inner & { more: number }, { more: 1 })));
        attempts.push(thrownBy(() => computed(this, "n")));
        attempts.push(thrownBy(() => invalidate(this, "bad")));
        attempts.push(thrownBy(() => change(this, () => undefined)));
        this.n = this.n + 1;
        return this.n;
      }
    }
    const vm = new Inner();
    // The baseline of the activation: each registration and the write throw, and the computed is an error node.
    activate(vm);
    expect(attempts).toHaveLength(6);
    for (const attempt of attempts) expect(attempt).toBeInstanceOf(ReactiveWriteError);
    expect(Object.getOwnPropertyDescriptor(vm, "more")).toBeUndefined();
    expect(vm.n).toBe(0);
    expect(() => vm.bad).toThrow(ReactiveWriteError);
  });

  it("R3.7 a base class and a subclass each register their own names, and both sets work", () => {
    const s = services();
    class Base extends ComponentVM {
      declare readonly a: number;
      readonly setA;
      constructor(name: string) {
        super(base(s, name));
        this.setA = observable(this, { a: 1 });
        computed(this, "doubleA");
      }
      get doubleA(): number {
        return this.a * 2;
      }
    }
    class Sub extends Base {
      declare readonly b: number;
      readonly setB;
      constructor() {
        super("sub");
        this.setB = observable(this, { b: 1 });
        computed(this, "sum");
      }
      get sum(): number {
        return this.doubleA + this.b;
      }
    }
    const vm = new Sub();
    activate(vm);
    const rec = new Recorder(s.hub);
    vm.setA({ a: 2 });
    vm.setB({ b: 3 });
    expect(rec.hubNames()).toEqual(["sub.a", "sub.doubleA", "sub.sum", "sub.b", "sub.sum"]);
    expect(vm.sum).toBe(7);
  });
});

describe("reads (R3.9, R3.10, R3.11, R5.6)", () => {
  it("R3.11, R7.2 a signal that a scope changes and changes back runs no effect, also when an observer read it meanwhile", () => {
    const s = services();
    const vm = new Source(s);
    const level = signal(vm, 1);
    let runs = 0;
    new StubEffect(stateOf(vm), () => {
      runs += 1;
      void level.value;
    }).start();
    const seen: number[] = [];
    s.hub.messages.subscribe(() => seen.push(level.value));

    change(vm, () => {
      level.value = 2;
      new ComponentVM(base(s, "other")).construct(); // its status messages arrive now
      level.value = 1;
    });
    expect(new Set(seen)).toEqual(new Set([2]));
    expect(runs).toBe(1);
  });

  it("R3.9, R3.11 an activated computed returns its memoized value while clean; a signal read is tracked and peek() records nothing; a memo is lazy and receives its previous value", () => {
    captureReports();
    const s = services();
    const source = new Source(s);
    const previous: unknown[] = [];
    class Reader extends ComponentVM {
      evaluations = 0;
      readonly page = signal(this, "home");
      readonly history = memo<readonly number[]>(this, (prior) => {
        previous.push(prior);
        return [...(prior ?? []), source.n];
      });
      constructor() {
        super(base(s, "reader"));
        computed(this, "tracked", "peeked");
      }
      get tracked(): string {
        this.evaluations += 1;
        return `${this.page.value}:${String(source.n)}`;
      }
      get peeked(): string {
        return this.page.peek();
      }
    }
    const vm = new Reader();
    expect(previous).toEqual([]);
    activate(vm);
    vm.evaluations = 0;
    for (let i = 0; i < 3; i += 1) expect(vm.tracked).toBe("home:1");
    expect(vm.evaluations).toBe(0);

    const rec = new Recorder(s.hub);
    vm.page.value = "settings";
    expect(vm.evaluations).toBe(1);
    expect(rec.hubNames()).toEqual(["reader.tracked"]);
    expect(vm.peeked).toBe("home");
    expect(vm.page.peek()).toBe("settings");

    // The memo is evaluated only by a read, which brings it up to date, and receives the previous value.
    expect(previous).toEqual([]);
    expect(vm.history.value).toEqual([1]);
    expect(vm.history.value).toEqual([1]);
    expect(previous).toEqual([undefined]);
    source.n = 2;
    expect(previous).toHaveLength(1);
    expect(vm.history.peek()).toEqual([1, 2]);
    expect(previous).toEqual([undefined, [1]]);
  });

  it("R3.10 before activation a read calls the getter, memoizes nothing and announces nothing, and its reads belong to the caller's frame", () => {
    captureReports();
    const s = services();
    const inner = new Pair(s, "inner");
    const rec = new Recorder(s.hub);
    inner.calls = 0;
    expect(inner.label).toBe("x1");
    expect(inner.label).toBe("x1");
    expect(inner.calls).toBe(2);
    inner.a = 3;
    expect(rec.hubNames()).toEqual(["inner.a"]);

    class Outer extends ComponentVM {
      constructor() {
        super(base(s, "outer"));
        computed(this, "shout");
      }
      get shout(): string {
        return inner.label.toUpperCase();
      }
    }
    const outer = new Outer();
    activate(outer);
    inner.a = 4;
    expect(rec.hubNames()).toEqual(["inner.a", "outer.shout"]);
    expect(outer.shout).toBe("X4");
  });

  it("R3.10, R16.8 a computed that reads itself throws ReactiveCycleError before activation and after", () => {
    class Loop extends ComponentVM {
      constructor() {
        super(base(services(), "loop"));
        computed(this, "ping", "pong");
      }
      get ping(): number {
        return this.pong + 1;
      }
      get pong(): number {
        return this.ping + 1;
      }
    }
    const vm = new Loop();
    expect(() => vm.ping).toThrow(ReactiveCycleError);
    expect(() => vm.ping).toThrow("Loop(loop).ping was read during its own evaluation");
    activate(vm);
    expect(() => vm.ping).toThrow(ReactiveCycleError);
  });

  it("R5.6 after Disposed a read returns the last value and records nothing; a computed that was never evaluated calls its getter", () => {
    const s = services();
    const source = new Source(s);
    class Twice extends ComponentVM {
      evaluations = 0;
      constructor(name: string) {
        super(base(s, name));
        computed(this, "twice");
      }
      get twice(): number {
        this.evaluations += 1;
        return source.n * 2;
      }
    }
    const activated = new Twice("activated");
    activate(activated);
    class Watcher extends ComponentVM {
      evaluations = 0;
      constructor() {
        super(base(s, "watcher"));
        computed(this, "seen");
      }
      get seen(): number {
        this.evaluations += 1;
        return activated.twice;
      }
    }
    const watcher = new Watcher();
    activate(watcher);
    const twiceNode = stateOf(activated).computeds[0]!.node;
    expect(twiceNode.observers.size).toBe(1);
    activated.dispose();
    activated.evaluations = 0;
    watcher.evaluations = 0;
    source.n = 5;
    expect(activated.twice).toBe(2);
    expect(activated.evaluations).toBe(0);
    expect(watcher.evaluations).toBe(0);
    // The graph release took the edge (R17.1). The watcher's next evaluation reads the last value and records nothing.
    expect(twiceNode.observers.size).toBe(0);
    invalidate(watcher, "seen");
    expect(watcher.seen).toBe(2);
    expect(watcher.evaluations).toBe(1);
    expect(twiceNode.observers.size).toBe(0);
    source.n = 6;
    expect(activated.twice).toBe(2);
    expect(watcher.evaluations).toBe(1);

    let memoCalls = 0;
    const withMemo = new Twice("memo");
    const lazy = memo(withMemo, (previous: number | undefined) => {
      memoCalls += 1;
      return (previous ?? 0) + source.n;
    });
    withMemo.dispose();
    expect(lazy.value).toBe(6);
    expect(lazy.peek()).toBe(6);
    expect(memoCalls).toBe(2);

    const neverActivated = new Twice("never");
    neverActivated.dispose();
    neverActivated.evaluations = 0;
    expect(neverActivated.twice).toBe(12);
    expect(neverActivated.twice).toBe(12);
    expect(neverActivated.evaluations).toBe(2);
  });
});

describe("writes and announcements (R3.5, R3.13, R4.3, R6.1, R6.2, R8.1)", () => {
  it("R6.2 an equal write is silent, and a custom equality decides", () => {
    const s = services();
    const vm = new Pair(s);
    activate(vm);
    const rec = new Recorder(s.hub);
    vm.a = 1;
    vm.write({ a: 1, b: "x" });
    expect(rec.take()).toEqual([]);

    interface Item {
      readonly id: number;
      readonly text: string;
    }
    class Holder extends ComponentVM {
      declare readonly item: Item;
      readonly write;
      constructor() {
        super(base(s, "holder"));
        this.write = observable(this, { item: { id: 1, text: "a" } }, { item: (x, y) => x.id === y.id });
      }
    }
    const holder = new Holder();
    holder.write({ item: { id: 1, text: "changed" } });
    expect(rec.take()).toEqual([]);
    expect(holder.item.text).toBe("a");
    holder.write({ item: { id: 2, text: "b" } });
    expect(rec.take()).toEqual(["hub:holder.item"]);
  });

  it("R3.1, R6.1, R8.1 a multi-key patch is one write that evaluates a dependent once; two writes are two settles", () => {
    const s = services();
    const vm = new Pair(s);
    activate(vm);
    const rec = new Recorder(s.hub);
    vm.calls = 0;
    vm.write({ b: "z", a: 9 });
    expect(vm.calls).toBe(1);
    expect(rec.hubNames()).toEqual(["pair.a", "pair.b", "pair.label"]);

    vm.calls = 0;
    vm.a = 2;
    vm.write({ b: "q" });
    expect(vm.calls).toBe(2);
    expect(rec.hubNames()).toEqual(["pair.a", "pair.label", "pair.b", "pair.label"]);
  });

  it("R3.5, R8.1 the announcements of one settle follow the registration order: key order within one observable call, argument order for computed", () => {
    const s = services();
    class Ordered extends ComponentVM {
      declare z: number;
      declare a: number;
      readonly write;
      constructor() {
        super(base(s, "ordered"));
        this.write = observable(this, { z: 0, a: 0 });
        computed(this, "second", "first");
      }
      get first(): number {
        return this.a + this.z;
      }
      get second(): number {
        return this.z - this.a;
      }
    }
    const vm = new Ordered();
    activate(vm);
    const rec = new Recorder(s.hub);
    vm.write({ a: 1, z: 3 });
    expect(rec.hubNames()).toEqual(["ordered.z", "ordered.a", "ordered.second", "ordered.first"]);
  });

  it("R3.2, R3.5 the second form of computed registers its names in key order, each with its equality or Object.is", () => {
    const s = services();
    class Measured extends ComponentVM {
      declare items: readonly number[];
      constructor() {
        super(base(s, "measured"));
        observable(this, { items: [1, 2] });
        // An untyped caller can leave an equality undefined; it takes Object.is.
        computed(this, {
          sorted: (a: readonly number[], b: readonly number[]) => a.join() === b.join(),
          copy: undefined as unknown as typeof Object.is,
        });
      }
      get copy(): readonly number[] {
        return [...this.items];
      }
      get sorted(): readonly number[] {
        return [...this.items].sort((a, b) => a - b);
      }
    }
    const vm = new Measured();
    activate(vm);
    const rec = new Recorder(s.hub);
    // A fresh but equal sorted array is not a change under its equality; `copy` takes Object.is and changes.
    vm.items = [2, 1];
    expect(rec.hubNames()).toEqual(["measured.items", "measured.copy"]);
    // Both change: they are announced in key order, `sorted` before `copy`.
    vm.items = [3, 1];
    expect(rec.hubNames()).toEqual(["measured.items", "measured.sorted", "measured.copy"]);
  });

  it("R3.13, R4.3 a state registration on an activated VM evaluates each registered computed again and announces each changed one; a computed registered then takes its baseline at once, silently", () => {
    captureReports();
    const s = services();
    class Late extends ComponentVM {
      declare late: number | undefined;
      declare readonly extra: number;
      evaluations: string[] = [];
      constructor() {
        super(base(s, "late"));
        computed(this, "label", "fixed");
      }
      get label(): string {
        this.evaluations.push("label");
        return `late:${String(this.late)}`;
      }
      get fixed(): number {
        this.evaluations.push("fixed");
        return 1;
      }
      get doubled(): number {
        this.evaluations.push("doubled");
        return (this.late ?? 0) * 2;
      }
    }
    const vm = new Late();
    activate(vm);
    expect(vm.label).toBe("late:undefined");
    vm.evaluations = [];
    const rec = new Recorder(s.hub);
    const write = observable(vm, { late: 5 });
    expect(vm.evaluations).toEqual(["label", "fixed"]);
    expect(rec.hubNames()).toEqual(["late.label"]);
    expect(vm.label).toBe("late:5");

    vm.evaluations = [];
    computed(vm, "doubled");
    expect(vm.evaluations).toEqual(["doubled"]);
    expect(rec.take()).toEqual([]);
    write({ late: 6 });
    expect(rec.hubNames()).toEqual(["late.late", "late.label", "late.doubled"]);
    expect(vm.doubled).toBe(12);
    expect(vm.evaluations).toEqual(["doubled", "label", "doubled"]);
  });

  it("R3.13 a late state registration whose drain overflows is registered in full; the overflow goes to the stream-fed route", async () => {
    captureReports();
    const reports = captureRxUnhandledErrors();
    setReactiveDevelopmentDiagnostics(true);
    try {
      const s = services();
      class Runaway extends ComponentVM {
        declare n: number;
        declare readonly extra: number;
        constructor() {
          super(base(s, "runaway"));
          observable(this, { n: 0 });
          computed(this, "label");
        }
        get label(): string {
          return `${String(this.n)}:${String(this.extra)}`;
        }
      }
      const vm = new Runaway();
      activate(vm);
      // Each announcement of `label` writes `n`, which changes `label` again: a cycle through the hub.
      s.hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.propertyName === "label") vm.n += 1;
      });
      const write = observable(vm, { extra: 1 });
      expect(Object.getOwnPropertyDescriptor(vm, "extra")?.get).toBeTypeOf("function");
      expect(vm.extra).toBe(1);
      expect(() => {
        write({ extra: 2 });
      }).toThrow(ReactiveOverflowError);
      await tick();
      expect(reports.some((error) => error instanceof ReactiveOverflowError)).toBe(true);
    } finally {
      setReactiveDevelopmentDiagnostics(null);
    }
  });
});

describe("invalidation (R3.10, R3.11, R6.1)", () => {
  class Store {
    marked = new Set<string>();
  }

  class Bookmark extends ComponentVM {
    readonly #store: Store;
    readonly #upper;

    constructor(s: Services, store: Store) {
      super(base(s, "bookmark"));
      this.#store = store;
      this.#upper = memo(this, () => [...this.#store.marked].join(",").toUpperCase());
      computed(this, "marked", "memoText");
    }

    get marked(): boolean {
      return this.#store.marked.has("a");
    }

    get memoText(): string {
      return this.#upper.value;
    }

    refresh(): void {
      invalidate(this, "marked");
    }

    refreshMemo(): void {
      this.#upper.invalidate();
    }
  }

  it("R3.10, R3.11, R6.1 invalidate evaluates a computed over an outside input again and announces it only when it changed", () => {
    const s = services();
    const store = new Store();
    const vm = new Bookmark(s, store);
    activate(vm);
    const rec = new Recorder(s.hub);
    vm.refresh();
    expect(rec.hubNames()).toEqual([]);
    store.marked.add("a");
    vm.refresh();
    expect(rec.hubNames()).toEqual(["bookmark.marked"]);
    expect(vm.marked).toBe(true);
  });

  it("R3.10, R3.11, R6.1 memo.invalidate evaluates the memo and its dependents again", () => {
    const s = services();
    const store = new Store();
    const vm = new Bookmark(s, store);
    activate(vm);
    const rec = new Recorder(s.hub);
    store.marked.add("b");
    vm.refreshMemo();
    expect(rec.hubNames()).toEqual(["bookmark.memoText"]);
    expect(vm.memoText).toBe("B");
  });

  it("R3.10, R3.11, R6.1 invalidate reaches the readers of a computed of a view-model that is not activated", () => {
    captureReports();
    const s = services();
    const store = new Store();
    const bookmark = new Bookmark(s, store);
    class Reader extends ComponentVM {
      constructor() {
        super(base(s, "reader"));
        computed(this, "text");
      }
      get text(): string {
        return bookmark.marked ? "marked" : "free";
      }
    }
    const reader = new Reader();
    activate(reader);
    const rec = new Recorder(s.hub);
    store.marked.add("a");
    bookmark.refresh();
    expect(rec.hubNames()).toEqual(["reader.text"]);
  });
});

describe("disposal (R3.4, R6.2, R13.3)", () => {
  it("R3.4, R13.3 step 1 after dispose() starts a registration installs nothing; the writer ignores every call, and a signal or memo is released at once", () => {
    const s = services();
    class Late extends ComponentVM {
      declare readonly x: number;
      readonly sig = signal(this, 1);
      readonly twice = memo(this, () => this.sig.value * 2);
      get later(): number {
        return 3;
      }
    }
    const vm = new Late(base(s, "late"));
    expect(vm.twice.value).toBe(2);
    vm.dispose();
    const write = observable(vm, { x: 1 });
    write({ x: 2 });
    expect(Object.getOwnPropertyDescriptor(vm, "x")).toBeUndefined();
    computed(vm, "later");
    expect(Object.getOwnPropertyDescriptor(vm, "later")).toBeUndefined();
    vm.sig.value = 5;
    expect(vm.sig.peek()).toBe(1);
    expect(vm.twice.value).toBe(2);

    let calls = 0;
    const released = signal(vm, "initial");
    const releasedMemo = memo(vm, (previous: number | undefined) => {
      calls += 1;
      return (previous ?? 0) + 10;
    });
    released.value = "written";
    expect(released.value).toBe("initial");
    expect(releasedMemo.value).toBe(10);
    expect(releasedMemo.peek()).toBe(10);
    expect(calls).toBe(2);
    releasedMemo.invalidate();
    expect(releasedMemo.value).toBe(10);
  });

  it("R3.4, R13.3 step 1 a registration from a child's dispose hook on its disposing CompositeVM installs nothing", () => {
    const s = services();
    let writer: ((patch: { x?: number }) => void) | null = null;
    let sig: { value: string; peek(): string } | null = null;
    let calls = 0;
    let memoValue: number | null = null;
    class Parent extends CompositeVM<ComponentVM> {
      declare readonly x: number;
    }
    const parent = new Parent(base(s, "parent"));
    class Child extends ComponentVM {
      protected override _onDispose(): void {
        writer = observable(parent, { x: 1 });
        sig = signal(parent, "initial");
        const m = memo(parent, () => {
          calls += 1;
          return 7;
        });
        memoValue = m.value + m.value;
      }
    }
    parent.add(new Child(base(s, "child")));
    activate(parent);
    parent.dispose();
    expect(Object.getOwnPropertyDescriptor(parent, "x")).toBeUndefined();
    expect(writer).not.toBeNull();
    writer!({ x: 2 });
    expect(Object.getOwnPropertyDescriptor(parent, "x")).toBeUndefined();
    sig!.value = "written";
    expect(sig!.value).toBe("initial");
    expect(memoValue).toBe(14);
    expect(calls).toBe(2);
  });

  it("R3.4, R13.3 step 1 a registration from a slot's dispose hook on its disposing aggregate installs nothing", () => {
    const s = services();
    class Pair extends AggregateVM1<ComponentVM> {
      declare readonly x: number;
    }
    let pair: Pair | null = null;
    class Slot extends ComponentVM {
      protected override _onDispose(): void {
        observable(pair!, { x: 1 });
      }
    }
    pair = new Pair({ ...base(s, "pair"), component1: () => new Slot(base(s, "slot")) });
    pair.construct();
    pair.dispose();
    expect(pair.component1?.status).toBe(ConstructionStatus.Disposed);
    expect(Object.getOwnPropertyDescriptor(pair, "x")).toBeUndefined();
  });

  it("R6.2, R13.3 a child's dispose hook writes the owner's state and is announced before the owner's Disposed message; writes from the owner's _onDispose and after dispose() are ignored", () => {
    const s = services();
    class Owner extends CompositeVM<ComponentVM> {
      declare v: number;
      constructor() {
        super(base(s, "owner"));
        observable(this, { v: 0 });
      }
      protected override _onDispose(): void {
        super._onDispose();
        this.v = 99;
      }
    }
    const owner = new Owner();
    class Child extends ComponentVM {
      protected override _onDispose(): void {
        owner.v = 5;
      }
    }
    owner.add(new Child(base(s, "child")));
    activate(owner);
    owner.construct();
    const events: string[] = [];
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) events.push(`${message.senderName}.${message.propertyName}`);
      if (message instanceof ConstructionStatusChangedMessage && message.status === ConstructionStatus.Disposed) {
        events.push(`${message.senderName}:Disposed`);
      }
    });
    owner.dispose();
    expect(events).toEqual(["child:Disposed", "owner.v", "owner:Disposed"]);
    expect(owner.v).toBe(5);
    expect(() => {
      owner.v = 7;
    }).not.toThrow();
    expect(owner.v).toBe(5);
    expect(events).toEqual(["child:Disposed", "owner.v", "owner:Disposed"]);
  });

  it("R6.2, R13.3 writes after disposal started are ignored, including from _onDispose", () => {
    const s = services();
    let duringDispose: (() => void) | null = null;
    class Disposing extends ComponentVM {
      declare readonly v: number;
      readonly write;
      constructor() {
        super(base(s, "disposing"));
        this.write = observable(this, { v: 0 });
      }
      protected override _onDispose(): void {
        this.write({ v: 99 });
        duringDispose?.();
      }
    }
    const vm = new Disposing();
    activate(vm);
    vm.construct();
    const rec = new Recorder(s.hub);
    duringDispose = () => {
      vm.write({ v: 7 });
    };
    vm.dispose();
    vm.write({ v: 5 });
    expect(vm.v).toBe(0);
    expect(rec.hubNames()).toEqual([]);
  });
});
