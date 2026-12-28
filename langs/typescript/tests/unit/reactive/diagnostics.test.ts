// The development diagnostics (phase 8, #2157): R19.1 to R19.4 and R19.6 to R19.13, ADR-0234 §2.7, with both internal
// switches on and the later tasks on a virtual-time scheduler. It ports the prototype cases of `diagnostics.test.ts`, the
// report parts of `fix-r1.test.ts` (R19.6, R19.8) and `fix-r2.test.ts` (R3.13, R12.3), `attack-r1-memo` M2,
// `attack-r2-memo` MM1 and MM2, `attack-r1-misc` X6b, `attack-r2-misc` MS1, `attack-r1-commands` K4, `attack-r2-keyed` KD4
// and the `explain` part of `tracking.test.ts`. The other parts of these cases are in the test files of their phases.
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { queueScheduler, VirtualTimeScheduler } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceStatus,
  ComponentVM,
  DecoratorCommand,
  ExpandableState,
  ForwardingComponentVM,
  HierarchicalVM,
  type ICommand,
  type IMessageHub,
  MessageHub,
  ReadonlyComponentVMOf,
  RelayCommand,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { explain } from "../../../src/reactive/checks.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { shallowEqual, structurallyEqual } from "../../../src/reactive/equality.js";
import { DerivedNode, readDerived, readSource, untracked } from "../../../src/reactive/graph.js";
import {
  change,
  computed,
  effect,
  invalidate,
  keyedResource,
  memo,
  observable,
  reaction,
  relayCommand,
  signal,
} from "../../../src/reactive/helpers.js";
import { nodeNamesForTests, setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { read } from "../../../src/reactive/read.js";
import {
  resetReactiveReports,
  setReactiveDiagnosticsScheduler,
  setReactiveReportSink,
  waitingChecksForTests,
} from "../../../src/reactive/reports.js";
import { dependencyCountForTests } from "../../../src/reactive/trackedPredicates.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { RecordingMessageHub } from "../../../src/testing/index.js";
import { captureRxUnhandledErrors } from "../../setup.js";
import { tick } from "./support.js";
import { base, deferred, Gate, hubLog, type Services, services, useTrackedPredicates, Watch } from "./vmSupport.js";

useTrackedPredicates();

let scheduler: VirtualTimeScheduler;
let reports: string[];

/** The reports so far, which are then cleared. */
const take = (): string[] => reports.splice(0);
/** Runs the later task and returns the reports. */
const flush = (): string[] => {
  scheduler.flush();
  return take();
};

beforeEach(() => {
  reports = [];
  scheduler = new VirtualTimeScheduler();
  setReactiveDevelopmentDiagnostics(true);
  setReactiveReportSink((message) => reports.push(message));
  setReactiveDiagnosticsScheduler(scheduler);
  resetReactiveReports();
});
afterEach(() => {
  scheduler.flush();
  setReactiveDevelopmentDiagnostics(null);
  setReactiveReportSink(null);
  setReactiveDiagnosticsScheduler(null);
  resetReactiveReports();
});

/** `totalText` reads a plain field, `widthText` registered state, and `widthHint` is not registered. */
class Listing extends ComponentVM {
  declare wide: boolean;
  evaluations = 0;
  #total = 0;

  constructor(s: Services, name = "listing") {
    super(base(s, name));
    observable(this, { wide: false });
    computed(this, "totalText", "widthText");
  }

  get totalText(): string {
    this.evaluations += 1;
    return `${String(this.#total)} items`;
  }

  get widthText(): string {
    return this.wide ? "Narrow" : "Widen";
  }

  get widthHint(): string {
    return this.wide ? "wide" : "narrow";
  }

  add(): void {
    this.#total += 1;
  }

  shout(): void {
    this._notifyPropertyChanged("widthText");
  }

  raise(): void {
    this._raisePropertyChanged("widthText");
  }
}

const STALE = "Listing.totalText changed without a tracked dependency";
const UNPUBLISHED =
  'Listing.widthHint reads reactive state but is not published; register it with computed("widthHint")';

/** An activated view-model whose activation has been checked. */
function active<VM extends ComponentVM>(vm: VM): VM {
  activate(vm);
  flush();
  return vm;
}

/** An activated `Watch` over `fn` whose value the test has read. */
function router(fn: () => unknown): Watch {
  const vm = active(new Watch(services(), fn, "router"));
  void vm.value;
  return vm;
}

function valueNode(vm: Watch): DerivedNode {
  return stateOf(vm).computeds[0]!.node;
}

describe("R19.1 the staleness check", () => {
  it("R19.1 reports a computed that changed without a tracked dependency, once per class and name", () => {
    const vm = active(new Listing(services()));
    expect(vm.totalText).toBe("0 items");
    vm.add();
    expect(vm.totalText).toBe("0 items");
    void vm.totalText;
    expect(vm.evaluations).toBe(1); // no read evaluates for a check
    expect(waitingChecksForTests()).toBe(1);
    expect(flush()).toEqual([STALE]);
    expect(vm.evaluations).toBe(2);
    expect(vm.totalText).toBe("0 items");
    void active(new Listing(services())).totalText;
    expect(waitingChecksForTests()).toBe(0);
    expect(flush()).toEqual([]);
  });

  it("R19.1 M2 does not report a fresh class instance or a fresh map", () => {
    class Range {
      constructor(readonly from: number, readonly to: number) {}
    }
    const values: (() => unknown)[] = [() => new Range(1, 2), () => new Map([[1, "from"]])];
    for (const value of values) void router(value);
    expect(flush()).toEqual([]);
  });

  it("R19.1 reports nothing for a fresh value that is deeper than it compares", () => {
    const nest = (depth: number): unknown => (depth === 0 ? [] : [nest(depth - 1)]);
    void router(() => nest(40));
    expect(flush()).toEqual([]);
  });

  it("R19.1 MM1 does not report a fresh object that carries a fresh callback", () => {
    void router(() => ({ label: "Share", run: () => undefined }));
    expect(flush()).toEqual([]);
  });

  it("R19.1 MM2 does not report a fresh object graph with a back reference", () => {
    interface Node {
      readonly label: string;
      readonly parent: Node | null;
      readonly children: Node[];
    }
    void router(() => {
      const root: Node = { label: "root", parent: null, children: [] };
      root.children.push({ label: "child", parent: root, children: [] });
      return root;
    });
    expect(flush()).toEqual([]);
  });

  it("R19.1 structurallyEqual compares by structure, and gives atLimit at depth 32", () => {
    class Point {
      constructor(readonly x: number) {}
    }
    const looped = (): unknown[] => {
      const items: unknown[] = [];
      items.push(items);
      return items;
    };
    const nested = (depth: number): unknown => (depth === 0 ? {} : [nested(depth - 1)]);
    const equal: [unknown, unknown][] = [
      [NaN, NaN],
      [[1, { a: "x" }], [1, { a: "x" }]],
      [new Date(5), new Date(5)],
      [/a/gu, /a/gu],
      [new Map([["k", [1]]]), new Map([["k", [1]]])],
      [new Set([1, 2]), new Set([2, 1])],
      [new Point(1), new Point(1)],
      [looped(), looped()],
    ];
    const different: [unknown, unknown][] = [
      [1, "1"],
      [null, {}],
      [[1], [1, 2]],
      [[1], [2]],
      [new Date(5), new Date(6)],
      [/a/g, /a/u],
      [/a/g, /b/g],
      [new Map([["k", 1]]), new Map([["k", 2]])],
      [new Map([["k", undefined]]), new Map([["j", undefined]])],
      [new Map([["k", 1]]), new Map()],
      [new Map(), new Map([["k", 1]])],
      [new Set([{}]), new Set([{}])],
      [new Set([1]), new Set([1, 2])],
      [new Point(1), { x: 1 }],
      [new Point(1), new Point(2)],
      [{ a: undefined }, { b: undefined }],
      [{ a: 1 }, { a: 1, b: 2 }],
      [() => 1, () => 2],
    ];
    for (const atLimit of [true, false]) {
      for (const [a, b] of equal) expect(structurallyEqual(a, b, { atLimit })).toBe(true);
      for (const [a, b] of different) expect(structurallyEqual(a, b, { atLimit })).toBe(false);
      expect(structurallyEqual(nested(31), nested(31), { atLimit })).toBe(true);
      expect(structurallyEqual(nested(32), nested(32), { atLimit })).toBe(atLimit);
    }
  });

  it("R19.1 a custom equality decides first, and one that throws is not reported again", async () => {
    const unhandled = captureRxUnhandledErrors();
    let plain = 0;
    class Rounded extends ComponentVM {
      constructor(readonly equals: (a: number, b: number) => boolean) {
        super(base(services(), "rounded"));
        computed(this, { value: equals });
      }

      get value(): number {
        return plain;
      }
    }
    const near = active(new Rounded((a, b) => Math.abs(a - b) < 2));
    const failing = active(new Rounded(() => {
      throw new Error("equality failed");
    }));
    plain = 1;
    void near.value;
    expect(flush()).toEqual([]);
    void failing.value;
    expect(flush()).toEqual(["Rounded.value changed without a tracked dependency"]);
    await tick();
    expect(unhandled).toEqual([]);
  });

  it("R19.1 checks only a consumer read of an activated computed", () => {
    const s = services();
    const listing = new Listing(s);
    void listing.totalText;
    expect(waitingChecksForTests()).toBe(0); // it memoizes nothing yet (R3.10)
    active(listing);

    class Reader extends ComponentVM {
      constructor() {
        super(base(s, "reader"));
        computed(this, { copy: (a: { text: string }, b) => a.text === b.text && listing.totalText !== "" });
        effect(this, () => void listing.totalText);
      }

      get copy(): { text: string } {
        return { text: listing.widthText };
      }
    }
    const reader = active(new Reader());
    reader.construct();
    invalidate(reader, "copy");
    expect(waitingChecksForTests()).toBe(0); // an effect, a computed and an equality in a settle

    const observer = listing.propertyChanged.subscribe(() => void listing.totalText);
    listing.wide = true;
    expect(waitingChecksForTests()).toBe(1); // a delivery runs outside every frame
    observer.unsubscribe();
  });

  it("R19.1 a waiting check is skipped when it cannot decide", () => {
    const s = services();
    class Fragile extends ComponentVM {
      declare n: number;
      plain = 0;
      step: (() => void) | null = null;
      evaluations = 0;

      constructor() {
        super(base(s, "fragile"));
        observable(this, { n: 1 });
        computed(this, "value");
      }

      get value(): string {
        this.evaluations += 1;
        this.step?.();
        return `${String(this.n)}${String(this.plain)}`;
      }
    }
    const make = (): Fragile => {
      const vm = active(new Fragile());
      void vm.value;
      vm.plain = 1;
      return vm;
    };

    const disposed = make();
    disposed.dispose();
    expect(flush()).toEqual([]);
    expect(disposed.evaluations).toBe(1);

    for (const step of [(vm: Fragile) => void (vm.n = 9), () => {
      throw new Error("getter failed");
    }]) {
      const failing = make();
      failing.step = () => step(failing);
      expect(flush()).toEqual([]);
      expect(failing.evaluations).toBe(2);
      expect([failing.n, failing.value]).toEqual([1, "10"]);
      failing.dispose();
    }

    const dirty = make();
    change(dirty, () => {
      dirty.n = 2;
      expect(flush()).toEqual([]);
      expect(dirty.evaluations).toBe(1);
    });
    expect(dirty.value).toBe("21");
    flush();

    const quiet = make();
    setReactiveDevelopmentDiagnostics(false);
    scheduler.flush();
    setReactiveDevelopmentDiagnostics(true);
    expect(quiet.evaluations).toBe(1);

    // The control: the same change is reported when nothing intervenes.
    void make();
    expect(flush()).toEqual(["Fragile.value changed without a tracked dependency"]);
  });

  it("R19.1 a check leaves every node, command and lazy tree that it reads as it is", () => {
    const s = services();
    class Tree extends HierarchicalVM<string, Tree> {
      constructor(name: string, children: () => Tree[] = () => []) {
        super({ ...base(s, name), model: name, childrenFactory: children });
      }
    }
    const settings = active(new Listing(s, "settings"));
    const wide = stateOf(settings).entries.get("wide")!.node;
    const lazy = new DerivedNode("memo", stateOf(settings), "lazy", () => [readSource(wide)], Object.is);
    let failing = true;
    const broken = new DerivedNode("memo", stateOf(settings), "broken", () => {
      if (failing) throw new Error("broken");
      return 1;
    }, Object.is);
    expect(() => readDerived(broken)).toThrow("broken");
    failing = false;
    const gate = active(new Gate(s));
    const fresh = RelayCommand.builder().predicate(() => gate.open).build();
    const raised = RelayCommand.builder().predicate(() => gate.open).build();
    raised.canExecute();
    gate.open = false;
    gate.open = true;
    const leaf = new Tree("leaf");
    const root = new Tree("root", () => [leaf]);
    const wrapped = new ComponentVM(base(s, "wrapped"));
    const foreign = {
      canExecuteChanged: { subscribe: vi.fn(() => ({ unsubscribe: () => undefined })) },
      canExecute: () => true,
      execute: () => undefined,
    };
    const wrapper = new DecoratorCommand(foreign as unknown as ICommand);
    const expansion = new ExpandableState(false);

    // Each route with what a normal evaluation changes, and whether the check can decide.
    const routes: [route: () => unknown, state: () => unknown, decides: boolean][] = [
      [() => readDerived(lazy), () => [lazy.evaluated, lazy.version, wide.observers.size], true],
      [() => readDerived(broken), () => [broken.hasError, broken.version], true],
      [() => fresh.canExecute(), () => dependencyCountForTests(fresh), true],
      [() => raised.canExecute(), () => dependencyCountForTests(raised), true],
      [() => wrapper.canExecute(), () => foreign.canExecuteChanged.subscribe.mock.calls.length, true],
      [() => expansion.isExpanded, () => nodeNamesForTests(expansion), true],
      [() => read(wrapped as ComponentVM & { label?: string }, "label"), () => nodeNamesForTests(wrapped), true],
      [() => {
        try {
          return root.children.length;
        } catch {
          return -1;
        }
      }, () => root.isChildrenMaterialized, false],
    ];
    for (const [route, state, decides] of routes) {
      resetReactiveReports();
      let current: () => unknown = () => "none";
      const vm = router(() => current());
      current = route;
      void vm.value;
      const before = state();
      const names = hubLog(s.hub);
      expect(flush()).toEqual(decides ? ["Watch.value changed without a tracked dependency"] : []);
      expect(state()).toEqual(before);
      expect(names).toEqual([]);
      expect(valueNode(vm).sources.length).toBe(1); // its invalidation node
      // The control: a normal evaluation changes it.
      invalidate(vm, "value");
      expect(state()).not.toEqual(before);
      vm.dispose();
    }
    expect(leaf.parent).toBe(root);
  });

  it("R19.1 a check evaluates a memo once with its previous value, and an activation belongs to the graph", () => {
    const s = services();
    const owner = active(new Listing(s, "owner"));
    const source = signal(owner, 1);
    let calls = 0;
    const previous: unknown[] = [];
    let top = memo<number>(owner, (last) => {
      calls += 1;
      previous.push(last);
      return source.value;
    });
    for (let i = 0; i < 20; i += 1) {
      const below = top;
      top = memo(owner, () => {
        calls += 1;
        return below.value + below.value;
      });
    }
    void top.value;
    source.value = 2;
    calls = 0;

    const watched = new Listing(s, "watched");
    const draft = signal(watched, 1);
    const seen: number[] = [];
    const twice = memo(watched, () => draft.value * 2);
    reaction(watched, () => twice.value, (value) => seen.push(value), { alive: true });
    let reads = false;
    const vm = router(() => {
      if (!reads) return 0;
      watched.propertyChanged.subscribe(() => undefined);
      return top.value;
    });
    reads = true;
    void vm.value;
    expect(flush()).toEqual(["Watch.value changed without a tracked dependency"]);
    expect(calls).toBe(21);
    expect(previous).toEqual([undefined, 1]);
    // The subscription activated `watched`, whose reaction follows the memo from there.
    draft.value = 5;
    expect(seen).toEqual([10]);
  });

  it("R19.1 a function that now closes a cycle through another computed decides nothing", () => {
    const s = services();
    let loops = false;
    const vm = new (class extends ComponentVM {
      constructor() {
        super(base(s, "loop"));
        computed(this, "a");
      }

      readonly b: { readonly value: number } = memo(this, () => {
        try {
          return loops ? this.b.value : 1;
        } catch {
          return 7; // R16.8: a caught cycle still fails the memo
        }
      });

      get a(): number {
        return loops ? this.b.value : 1;
      }
    })();
    active(vm);
    void vm.a;
    loops = true;
    expect(flush()).toEqual([]);
    expect(vm.a).toBe(1);
  });
});


describe("R19.2 the unpublished getters", () => {
  /** The reports about the getters of `vm` after its activation. */
  const probed = (vm: ComponentVM): string[] => {
    activate(vm);
    expect(take()).toEqual([]); // not inside the activation
    return flush().map((report) => report.replace(/ reads reactive state but is not published; .*/, ""));
  };

  it("R19.2 reports a public getter that reads reactive state and is not registered, once per class and name", () => {
    activate(new Listing(services()));
    expect(reports).toEqual([]);
    expect(flush()).toEqual([UNPUBLISHED]);
    activate(new Listing(services()));
    expect(flush()).toEqual([]);
  });

  it("R19.2 covers the getters of each own class, whatever they return or throw, and no other member", () => {
    const s = services();
    class Base extends Listing {
      get throwing(): string {
        void this.wide;
        throw new Error("ignored");
      }

      get overridden(): boolean {
        return this.wide;
      }

      override get hint(): string {
        return String(this.wide); // a member of a library class
      }

      get _internal(): boolean {
        return this.wide;
      }

      get plain(): number {
        return 1;
      }

      get detached(): boolean {
        return untracked(() => this.isConstructed || this.wide);
      }

      get peeked(): boolean {
        return isWide.peek();
      }

      method(): boolean {
        return this.wide;
      }
    }
    class Derived extends Base {
      override get overridden(): boolean {
        return true;
      }

      get viaComputed(): string {
        return this.widthText;
      }
    }
    const other = new Listing(s, "other");
    const isWide = memo(other, () => other.wide);
    expect(probed(new Derived(s))).toEqual(["Derived.viaComputed", "Base.throwing", "Listing.widthHint"]);
    expect(probed(new (class Late extends Listing {})(s))).toEqual([]);
  });

  it("R19.2 a getter whose reads are all exempt is not reported, and one that reads any other node is (R15.1)", () => {
    const s = services();
    class Tree extends HierarchicalVM<string, Tree> {
      constructor(children: () => Tree[] = () => []) {
        super({ ...base(s, "tree"), model: "root", childrenFactory: children });
      }
    }
    const row = new ReadonlyComponentVMOf({ ...base(s, "row"), model: { id: 7 }, modeledHinter: ({ id }) => `#${String(id)}` });
    const tree = new Tree(() => [new Tree()]);
    const legacy = new ComponentVM(base(s, "legacy")) as ComponentVM & { readonly title?: string };
    const command = RelayCommand.builder().build();
    class Row extends ComponentVM {
      declare selected: boolean;

      constructor() {
        super(base(s, "vm"));
        observable(this, { selected: false });
      }

      get id(): number {
        return row.model.id;
      }

      get label(): string {
        return row.modeledHint;
      }

      get kind(): string {
        return tree.model;
      }

      get status2(): boolean {
        return row.isConstructed;
      }

      get allowed(): boolean {
        return command.canExecute();
      }

      get title(): string {
        return read(legacy, "title") ?? "";
      }

      get rows(): number {
        return tree.children.length;
      }
    }
    expect(probed(new Row())).toEqual(["Row.status2", "Row.allowed", "Row.title", "Row.rows"]);
    expect(tree.isChildrenMaterialized).toBe(false);
  });

  it("R19.2 a view-model that registered nothing, or that is disposed before the task, is not checked", () => {
    const s = services();
    const listing = active(new Listing(s));
    class Plain extends ComponentVM {
      get hint2(): boolean {
        return listing.wide;
      }
    }
    expect(probed(new Plain(base(s, "plain")))).toEqual([]);
    resetReactiveReports();
    const disposed = new Listing(s);
    activate(disposed);
    disposed.dispose();
    expect(flush()).toEqual([]);
    let evaluations = 0;
    const quiet = new (class extends Listing {
      get counted(): number {
        return (evaluations += 1);
      }
    })(s);
    activate(quiet);
    setReactiveDevelopmentDiagnostics(false);
    scheduler.flush();
    setReactiveDevelopmentDiagnostics(true);
    expect(evaluations).toBe(0);
  });

  it("R19.2 a forwarding decorator is not reported for a name that the wrapped view-model publishes (R3.8)", () => {
    const s = services();
    const inner = active(new Listing(s));
    class Decorated extends ForwardingComponentVM<number> {
      constructor() {
        super(inner as never);
        computed(this, "summary");
      }

      get summary(): string {
        return inner.widthText;
      }

      get widthText(): string {
        return `${inner.widthText}!`;
      }

      get extra(): boolean {
        return inner.wide;
      }
    }
    const decorator = new Decorated();
    expect(probed(decorator)).toEqual(["Decorated.extra"]);
  });
});

describe("R19.3 a hand-written notification", () => {
  it.each([true, false])("R19.3 of a registered name is reported once per class and name (native tracking %s)", (native) => {
    setNativeTrackingForTests(native);
    const vm = new Listing(services());
    vm.shout();
    vm.shout();
    expect(take()).toEqual(["Listing.widthText: hand-written _notifyPropertyChanged of a registered name; delete it"]);
    resetReactiveReports();
    vm.raise();
    expect(take()).toHaveLength(1);
    resetReactiveReports();
    active(vm);
    vm.wide = true; // the announcements of the graph
    expect(take()).toEqual([]);
  });

  it("R19.3 of a name that only the wrapped view-model registered is the decorator's own (R15.3)", () => {
    const inner = active(new Listing(services()));
    class Decorated extends ForwardingComponentVM<number> {
      constructor(registers: boolean) {
        super(inner as never);
        if (registers) computed(this, "widthText");
      }

      get widthText(): string {
        return `${inner.widthText}!`;
      }

      send(): void {
        this._notifyPropertyChanged("widthText");
      }
    }
    new Decorated(false).send();
    expect(take()).toEqual([]);
    new Decorated(true).send();
    expect(take()).toEqual(["Decorated.widthText: hand-written _notifyPropertyChanged of a registered name; delete it"]);
  });
});

describe("R19.4 explain", () => {
  it("R19.4 lists the nodes of the last evaluation in read order, without the invalidation node", () => {
    setReactiveDevelopmentDiagnostics(false);
    const s = services();
    const listing = new Listing(s);
    const expansion = new ExpandableState(false);
    const legacy = new ComponentVM(base(s, "legacy")) as ComponentVM & { readonly title?: string };
    class Owner extends ComponentVM {
      readonly mode = signal(this, "light");

      constructor() {
        super(base(s, "owner"));
        computed(this, "summary");
      }

      get summary(): string {
        return [listing.widthText, this.mode.value, expansion.isExpanded, listing.status, read(legacy, "title")].join();
      }
    }
    const owner = new Owner();
    expect(explain(owner, "summary")).toEqual([]);
    activate(listing);
    activate(owner);
    const entries = explain(owner, "summary");
    expect(entries.map(({ name }) => name)).toEqual(["widthText", "signal#1", "isExpanded", "status", "title"]);
    expect(entries.map((entry) => entry.owner)).toEqual([
      listing,
      owner,
      valueOf(owner).sources.find(({ name }) => name === "isExpanded"), // no view-model owns this node
      listing,
      legacy,
    ]);
    // R5.4: the reader depends on the computed, not on what the computed read.
    expect(explain(listing, "widthText")).toEqual([{ owner: listing, name: "wide" }]);
    expect(explain(listing, "totalText")).toEqual([]);
    expect(explain(listing, "wide")).toEqual([]);
    expect(explain(listing, "unknown")).toEqual([]);
    expect(explain(legacy, "title")).toEqual([]);
    owner.dispose();
    expect(explain(owner, "summary")).toEqual([]);
  });

  function valueOf(vm: ComponentVM): DerivedNode {
    return stateOf(vm).computeds[0]!.node;
  }
});

describe("R19.6 reactive errors in predicates", () => {
  class Writer extends ComponentVM {
    declare n: number;
    readonly command = relayCommand(this, () => undefined, () => this.#attempt());

    constructor(s: Services) {
      super(base(s, "writer"));
      observable(this, { n: 1 });
      computed(this, "looping");
    }

    get looping(): boolean {
      return this.cyclic.canExecute();
    }

    readonly cyclic = relayCommand(this, () => undefined, () => this.looping);

    #attempt(): boolean {
      this.n = 5;
      return true;
    }
  }
  const kinds = (messages: string[]): string[] => messages.map((message) => message.replace(/ \(.*\);/, ";"));

  it("R19.6 a helper's predicate that writes reads as false, changes nothing and is reported once per class", () => {
    const vm = new Writer(services());
    expect(vm.command.canExecute()).toBe(false);
    expect(vm.command.canExecute()).toBe(false);
    expect(vm.n).toBe(1);
    expect(kinds(take())).toEqual(["Writer: a command predicate raised ReactiveWriteError; it reads as false"]);
    expect(new Writer(services()).command.canExecute()).toBe(false);
    expect(take()).toEqual([]);
  });

  it("R19.6 a cycle is a second kind of report, and an error of the user is none", () => {
    const vm = new Writer(services());
    activate(vm);
    // The cycle is found inside the evaluation of the computed, so a later task makes the report.
    expect(vm.cyclic.canExecute()).toBe(false);
    expect(take()).toEqual([]);
    expect(kinds(flush())).toEqual(["Writer: a command predicate raised ReactiveCycleError; it reads as false"]);
    void vm.command.canExecute();
    expect(kinds(take())).toEqual(["Writer: a command predicate raised ReactiveWriteError; it reads as false"]);
    const failing = relayCommand(vm, () => undefined, () => {
      throw new Error("user error");
    });
    expect(failing.canExecute()).toBe(false);
    expect(take()).toEqual([]);
  });

  it("R19.6 a command that no view-model owns is reported by its own class", () => {
    const vm = new Writer(services());
    const write = (): boolean => {
      vm.n = 5;
      return true;
    };
    const commands = [
      RelayCommand.builder().predicate(write).build(),
      RelayCommand.builder().blockedReason(() => String(write())).build(),
      AsyncRelayCommand.builder().predicate(write).build(),
      new DecoratorCommand(RelayCommand.builder().build(), { extraPredicate: write }),
    ];
    for (const command of [...commands, ...commands]) expect(command.canExecute()).toBe(false);
    expect(vm.n).toBe(1);
    expect(kinds(take())).toEqual([
      "RelayCommand: a command predicate raised ReactiveWriteError; it reads as false",
      "AsyncRelayCommand: a command predicate raised ReactiveWriteError; it reads as false",
      "DecoratorCommand: a command predicate raised ReactiveWriteError; it reads as false",
    ]);
  });

  it("R19.6 K4 a predicate that delegates to a built-in command of a keyed resource needs no report", async () => {
    const s = services();
    class Item extends ComponentVM {
      readonly query = keyedResource(this, { key: () => "fixed", load: () => Promise.resolve("data"), autoLoad: true });
      readonly retry = relayCommand(this, () => void this.query.reload(), () => this.query.reloadCommand.canExecute());

      constructor() {
        super(base(s, "item"));
      }
    }
    const item = new Item();
    expect(item.retry.canExecute()).toBe(false);
    item.construct();
    void item.retry.canExecute();
    await tick();
    expect(item.retry.canExecute()).toBe(true);
    expect(flush()).toEqual([]);
  });
});

describe("R19.7 a write to a view-model that is not activated", () => {
  class Settings extends ComponentVM {
    declare unit: string;
    readonly draft = signal(this, 0);
    readonly twice = memo(this, () => this.draft.value * 2);
    readonly write: (patch: { unit: string }) => void;

    constructor(s: Services) {
      super(base(s, "settings"));
      this.write = observable(this, { unit: "s" });
      computed(this, "unitLabel", "shortLabel");
    }

    get unitLabel(): string {
      return this.unit === "s" ? "seconds" : "milliseconds";
    }

    get shortLabel(): string {
      return `${this.unit}${String(this.twice.value)}`;
    }
  }
  const UNANNOUNCED =
    "Settings: registered state changed while the view-model was not activated, so its computeds (unitLabel, shortLabel) " +
    "were not announced; construct, bind, own or contain it, or call activate()";

  it.each<[string, (vm: Settings) => void]>([
    ["an assignment", (vm) => {
      vm.unit = "ms";
    }],
    ["the writer", (vm) => vm.write({ unit: "ms" })],
    ["a signal", (vm) => {
      vm.draft.value = 1;
    }],
    ["invalidate", (vm) => invalidate(vm, "unitLabel")],
    ["a memo", (vm) => vm.twice.invalidate()],
  ])("R19.7 X6b %s is reported once per class, one task later", (_, write) => {
    const vm = new Settings(services());
    write(vm);
    write(vm);
    expect(take()).toEqual([]);
    expect(waitingChecksForTests()).toBe(1);
    expect(flush()).toEqual([UNANNOUNCED]);
    vm.unit = "h";
    expect(waitingChecksForTests()).toBe(0);
  });

  it("R19.7 X6b one that is activated or disposed in time, has no computed or changed nothing is not reported", () => {
    const s = services();
    const constructed = new Settings(s);
    constructed.unit = "ms";
    constructed.construct();
    const disposed = new Settings(s);
    disposed.unit = "ms";
    disposed.dispose();
    expect(flush()).toEqual([]);
    new Gate(s).open = false;
    constructed.unit = "s";
    const unchanged = new Settings(s);
    unchanged.unit = "s";
    expect(waitingChecksForTests()).toBe(0);
  });
});

describe("R19.8 equal keys", () => {
  type Key = { readonly ids: readonly string[] };
  class Filtered extends ComponentVM {
    declare viewers: number;
    readonly loads: string[] = [];
    readonly query;
    #pending = deferred<string>();

    constructor(options: { equals?: (a: Key, b: Key) => boolean }) {
      super(base(services(), "filtered"));
      observable(this, { viewers: 1 });
      this.query = keyedResource(this, {
        key: () => ({ ids: ["1", "2"] }),
        enabled: () => this.viewers > 0,
        load: (key: Key) => {
          this.loads.push(key.ids.join());
          this.#pending = deferred();
          return this.#pending.promise;
        },
        autoLoad: true,
        ...options,
      });
    }

    async finish(): Promise<void> {
      this.#pending.resolve("data");
      await tick();
    }

    async fail(): Promise<void> {
      this.#pending.reject(new Error("offline"));
      await tick();
    }
  }
  const DEFAULT =
    "Filtered: a keyed resource reloaded because key() returned a new object that is structurally equal to the previous " +
    "key; pass equals: shallowEqual";
  const CUSTOM =
    "Filtered: a keyed resource reloaded with a key that is structurally equal to the key of its last load, because its " +
    "equals reported a difference; pass an equality that compares the nested values, or a primitive key";

  it.each<[string, { equals?: (a: Key, b: Key) => boolean }, string]>([
    ["the default equality", {}, DEFAULT],
    ["KD4 a custom equality", { equals: shallowEqual }, CUSTOM],
  ])("R19.8 with %s a reload for an equal key is reported once per class, and the equality still decides", async (_, options, text) => {
    const vm = new Filtered(options);
    vm.construct();
    await vm.finish();
    expect(take()).toEqual([]);
    vm.viewers = 2; // rule 2
    expect(take()).toEqual([text]);
    await vm.finish();
    vm.viewers = 3;
    await vm.finish();
    expect(vm.loads).toEqual(["1,2", "1,2", "1,2"]);
    expect(flush()).toEqual([]);
    resetReactiveReports();
    vm.viewers = 0;
    vm.viewers = 1; // rule 1
    expect(take()).toEqual([text]);
    // Each kind of equality has a report of its own.
    const other = new Filtered(text === DEFAULT ? { equals: shallowEqual } : {});
    other.construct();
    await other.finish();
    other.viewers = 2;
    expect(take()).toEqual([text === DEFAULT ? CUSTOM : DEFAULT]);
  });

  it("R19.8 a load that another rule starts, or that a different key starts, is not reported", async () => {
    const vm = new Filtered({});
    vm.construct();
    await vm.fail();
    vm.viewers = 0;
    vm.viewers = 1; // the Error starts the load
    vm.viewers = 0; // it cancels that load
    vm.viewers = 1; // the outdated mark starts the load
    expect(vm.loads).toHaveLength(3);
    expect(vm.query.state.status).toBe(AsyncResourceStatus.Loading);
    expect(flush()).toEqual([]);

    class Paged extends ComponentVM {
      declare page: number;
      readonly loads: number[] = [];

      constructor(equals?: (a: number, b: number) => boolean) {
        super(base(services(), "paged"));
        observable(this, { page: 1 });
        keyedResource(this, {
          key: () => this.page,
          load: (page) => {
            this.loads.push(page);
            return Promise.resolve(page);
          },
          autoLoad: true,
          ...(equals === undefined ? {} : { equals }),
        });
      }
    }
    const paged = new Paged();
    paged.construct();
    paged.page = 2;
    expect(paged.loads).toEqual([1, 2]);
    expect(take()).toEqual([]);
  });
});

describe("R19.9 late state", () => {
  it("R19.9 a state registration after the activation is reported once per class (R3.13)", () => {
    class Late extends ComponentVM {
      declare extra: number;

      constructor() {
        super(base(services(), "late"));
        computed(this, "label");
      }

      get label(): string {
        return `extra=${String(this.extra)}`;
      }

      protected override _onConstruct(): void {
        observable(this, { extra: 5 });
      }
    }
    for (let i = 0; i < 2; i += 1) {
      const vm = new Late();
      vm.construct();
      expect(vm.label).toBe("extra=5");
    }
    expect(take()).toEqual([
      "Late: state extra registered after activation; readers in other view-models that read it before are not " +
        "refreshed. Register state in the constructor",
    ]);
  });
});

describe("R19.10 asynchronous effects", () => {
  it("R19.10 MS1 an effect that returns a promise is reported once per class, and its runs do not change", async () => {
    class Host extends ComponentVM {
      declare a: number;
      declare b: number;
      runs = 0;

      constructor() {
        super(base(services(), "host"));
        observable(this, { a: 0, b: 0 });
        const body = async (): Promise<void> => {
          this.runs += 1;
          void this.a;
          await Promise.resolve();
          void this.b;
        };
        effect(this, body as unknown as () => void);
      }
    }
    const vm = new Host();
    vm.construct();
    await tick();
    vm.b = 1;
    expect(vm.runs).toBe(1);
    vm.a = 1;
    expect(vm.runs).toBe(2);
    expect(take()).toEqual([
      "Host: an effect returned a Promise; reads after its first await are not tracked. Read every input before the first " +
        "await, or use keyedResource() or asyncRelayCommand()",
    ]);
  });
});

describe("R19.11 the switch", () => {
  it("R19.11 without the override each view-model follows its own hub, and another hub the Node default", () => {
    setReactiveDevelopmentDiagnostics(null);
    const on = (hub: IMessageHub): boolean => {
      resetReactiveReports();
      const vm = new Listing({ ...services(), hub: hub as MessageHub });
      vm.shout();
      activate(vm);
      void vm.totalText;
      vm.add();
      const immediate = take().length;
      const later = flush().length;
      expect([immediate, later]).toEqual(immediate === 0 ? [0, 0] : [1, 2]);
      return immediate > 0;
    };
    expect(on(new MessageHub({ developmentDiagnostics: false }))).toBe(false);
    expect(on(new MessageHub({ developmentDiagnostics: true }))).toBe(true);
    expect(process.env["NODE_ENV"]).toBe("test");
    expect(on(new RecordingMessageHub())).toBe(true);
  });
});

describe("R19.12 the reports and the later task", () => {
  it("R19.12 a sink that throws changes nothing, and a reset allows a report again", () => {
    setReactiveReportSink((message) => {
      reports.push(message);
      throw new Error("sink failed");
    });
    const vm = active(new Listing(services()));
    vm.add();
    void vm.totalText;
    expect(() => vm.shout()).not.toThrow();
    expect(take()).toHaveLength(1);
    expect(flush()).toEqual([STALE]);
    vm.shout();
    expect(take()).toEqual([]);
    resetReactiveReports();
    vm.shout();
    expect(take()).toHaveLength(1);
  });

  it("R19.12 the default sink is console.warn", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    setReactiveReportSink(null);
    new Listing(services()).shout();
    expect(warn).toHaveBeenCalledOnce();
    warn.mockRestore();
  });

  it("R19.12 without a scheduler the later task is one macrotask", async () => {
    setReactiveDiagnosticsScheduler(null);
    activate(new Listing(services()));
    await Promise.resolve();
    expect(take()).toEqual([]);
    await tick();
    expect(take()).toEqual([UNPUBLISHED]);
  });

  it("R19.12 the sink runs untracked, and a report made in an evaluation reaches it on the later task", () => {
    const s = services();
    const log = active(new Gate(s, "log"));
    setReactiveReportSink((message) => {
      reports.push(message);
      log.open = !log.open;
    });
    const vm = new Listing(s);
    const watching = new Watch(s, () => {
      vm.shout();
      return 0;
    });
    const unhandled = captureRxUnhandledErrors(); // the helper call inside the evaluation (R16.7)
    void unhandled;
    activate(watching);
    expect(take()).toEqual([]);
    expect(flush()).toEqual(["Listing.widthText: hand-written _notifyPropertyChanged of a registered name; delete it"]);
    expect(log.open).toBe(false);
    expect(stateOf(watching).computeds[0]!.node.sources).toHaveLength(1);

    resetReactiveReports();
    invalidate(watching, "value");
    setReactiveDevelopmentDiagnostics(false);
    scheduler.flush();
    setReactiveDevelopmentDiagnostics(true);
    expect(take()).toEqual([]);

    // A run that calls the sink records no read of the sink.
    const read: boolean[] = [];
    setReactiveReportSink(() => read.push(log.open));
    const host = new (class Host extends ComponentVM {})(base(s, "host"));
    effect(host, () => vm.shout());
    resetReactiveReports();
    host.construct();
    expect(read).toHaveLength(1);
    expect(stateOf(host).reactions[0]!.sources).toEqual([]);
  });

  it("R19.12 what waits on a replaced scheduler runs on the next one", () => {
    const vm = active(new Listing(services()));
    vm.add();
    void vm.totalText;
    const next = new VirtualTimeScheduler();
    setReactiveDiagnosticsScheduler(next);
    void vm.totalText;
    next.flush();
    expect(take()).toEqual([STALE]);
  });

  it("R19.12 what a scheduler runs inside an evaluation waits for the next task", () => {
    setReactiveDiagnosticsScheduler(queueScheduler); // it runs a zero-delay action at once
    const s = services();
    const vm = new Listing(s);
    const outer = new Watch(s, () => {
      activate(vm);
      return 0;
    });
    setNativeTrackingForTests(false); // it would refuse the activation inside the evaluation (R5.7)
    activate(outer);
    expect(take()).toEqual([]);
    expect(waitingChecksForTests()).toBe(2); // the activations of both view-models
    void vm.totalText;
    expect(take()).toEqual([UNPUBLISHED]);
    expect(waitingChecksForTests()).toBe(0);
  });

  it("R19.12 a waiting check keeps nothing alive, and the list is bounded", async () => {
    const s = services();
    setFlagsFromString("--expose-gc");
    const gc = runInNewContext("gc") as () => void;
    const make = (): WeakRef<Listing> => {
      const vm = new Listing(s, "row");
      activate(vm);
      void vm.totalText;
      return new WeakRef(vm);
    };
    const ref = make();
    expect(waitingChecksForTests()).toBe(2);
    for (let i = 0; i < 10 && ref.deref() !== undefined; i += 1) {
      await tick();
      gc();
    }
    expect(ref.deref()).toBeUndefined();
    for (let i = 0; i < 1_000; i += 1) {
      make();
      if (i % 50 !== 49) continue;
      await tick();
      gc();
    }
    expect(waitingChecksForTests()).toBeLessThan(500);

    // The pruning drops no live check.
    scheduler.flush();
    const live = Array.from({ length: 200 }, (_, index) => new Listing(s, `live ${String(index)}`));
    for (const vm of live) activate(vm);
    scheduler.flush();
    for (const vm of live) void vm.totalText;
    expect(waitingChecksForTests()).toBe(200);
    scheduler.flush();
    expect(live.every(({ evaluations }) => evaluations === 2)).toBe(true);
  });
});

describe("R19.13 the override", () => {
  it("R19.13 with the diagnostics off the same misuses report nothing, and messages and values are equal", async () => {
    captureRxUnhandledErrors();
    const run = async (enabled: boolean): Promise<{ transcript: unknown[]; reported: string[] }> => {
      setReactiveDevelopmentDiagnostics(enabled);
      resetReactiveReports();
      const s = services();
      const transcript: unknown[] = hubLog(s.hub);
      class Misuse extends Listing {
        declare late: number;
        declare n: number;
        readonly bad = relayCommand(this, () => undefined, () => {
          this.n = 9;
          return true;
        });
        readonly loads: number[] = [];

        constructor() {
          super(s, "misuse");
          observable(this, { n: 0 });
          effect(this, (() => Promise.resolve(void this.n)) as unknown as () => void);
          keyedResource(this, {
            key: () => ({ page: this.n > 5 ? 2 : 1 }),
            load: ({ page }) => {
              this.loads.push(page);
              return Promise.resolve(page);
            },
            autoLoad: true,
          });
        }

        protected override _onConstruct(): void {
          observable(this, { late: 1 });
        }
      }
      const vm = new Misuse();
      vm.wide = true;
      scheduler.flush();
      vm.construct();
      await tick();
      vm.shout();
      vm.n = 1;
      await tick();
      vm.add();
      transcript.push(vm.totalText, vm.widthText, vm.widthHint, vm.bad.canExecute(), vm.n, [...vm.loads]);
      const idle = new Listing(s, "idle");
      idle.wide = true;
      expect(waitingChecksForTests() > 0).toBe(enabled); // off, nothing is scheduled either
      activate(idle);
      scheduler.flush();
      transcript.push(vm.totalText, vm.widthText);
      vm.dispose();
      scheduler.flush();
      return { transcript, reported: take() };
    };
    const on = await run(true);
    const off = await run(false);
    expect(off.reported).toEqual([]);
    expect(waitingChecksForTests()).toBe(0);
    expect(off.transcript).toEqual(on.transcript);
    // One report of each kind: R19.7, R19.9, R19.10, R19.3, R19.8, R19.6, R19.2 and R19.1.
    expect(on.reported.map((report) => /not activated|after activation|Promise|hand-written|keyed|predicate|not published|untracked|without a tracked/.exec(report)?.[0]))
      .toEqual(["not activated", "after activation", "Promise", "hand-written", "keyed", "predicate", "not published", "without a tracked"]);
  });
});
