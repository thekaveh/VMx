// Producer order at every view-model send path (R9.8), the flush before Disposed (R9.5), the publication hold
// (R15.2) and the development bound of a flush under that hold (R9.6), with native tracking on (proposal §7.1).
// Ported from the prototype: fix-r1 L26 (R9.8), fix-r2 L323 (R15.2), attack-r1-ordering O1, O1b, O2, O3, O4 and
// attack-r2-ordering OR5, OR5c, OR6, OR7; a hub observer of a registered announcement takes the place of `effect()`,
// which arrives with phase 6, so the observer runs while a graph drain is active.
import { describe, expect, it } from "vitest";
import {
  AsyncResourceVM,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  ForwardingComponentVM,
  GroupVM,
  HierarchicalVM,
  type IMessageHub,
  MessageHub,
  PropertyChangedMessage,
  StatusTransitionError,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { computed, observable } from "../../../src/reactive/helpers.js";
import { base, hubLog, type Services, services, Source, thrownBy, useNativeTracking, watch } from "./vmSupport.js";

useNativeTracking();

/** Registered state `n`, and a hand-written send and local raise. */
class Mixed extends ComponentVM {
  declare n: number;

  constructor(s: Services, name: string) {
    super(base(s, name));
    observable(this, { n: 0 });
  }

  ping(): void {
    this._notifyPropertyChanged("ping");
  }

  raise(): void {
    this._raisePropertyChanged("raised");
  }
}

/** Runs `fn` when `sender` sends `name` on its hub. */
function onHub(s: Services, sender: object, name: string, fn: () => void): void {
  s.hub.messages.subscribe((m) => {
    if (m instanceof PropertyChangedMessage && m.sender === sender && m.propertyName === name) fn();
  });
}

/** The entries of `log` whose sender is one of `names`. */
function of(log: readonly string[], ...names: string[]): string[] {
  return log.filter((entry) => names.some((name) => entry.startsWith(`${name}.`) || entry.startsWith(`${name}:`)));
}

describe("R9.8 producer order at each send path", () => {
  it("R9.8 fix-r1 L26 a direct send delivers the queued announcements before it, across producers, in queue order", () => {
    const s = services();
    const source = new Mixed(s, "source");
    class Doubler extends Mixed {
      constructor() {
        super(s, "mixed");
        computed(this, "doubled");
      }
      get doubled(): number {
        return source.n * 2;
      }
    }
    const mixed = new Doubler();
    activate(mixed);
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      source.n = 1; // settles; the announcements wait in the graph queue, as a drain is active
      mixed.ping(); // a direct send of mixed: source.n and mixed.doubled come first
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(log).toEqual(["trigger.n", "source.n", "mixed.doubled", "mixed.ping"]);
  });

  it("R9.8 O1 a view-model constructed during a graph drain announces its construct-hook write before Constructed", () => {
    const s = services();
    class ReactiveChild extends ComponentVM {
      declare ready: boolean;
      constructor() {
        super(base(s, "reactive"));
        observable(this, { ready: false });
      }
      protected override _onConstruct(): void {
        this.ready = true;
      }
    }
    class HandChild extends ComponentVM {
      #ready = false;
      constructor() {
        super(base(s, "hand"));
      }
      get ready(): boolean {
        return this.#ready;
      }
      protected override _onConstruct(): void {
        this.#ready = true;
        this._notifyPropertyChanged("ready");
      }
    }
    const trigger = new Source(s, "trigger");
    const reactive = new ReactiveChild();
    const hand = new HandChild();
    onHub(s, trigger, "n", () => {
      hand.construct();
      reactive.construct();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(of(log, "hand")).toEqual(["hand:Constructing", "hand.ready", "hand:Constructed"]);
    expect(of(log, "reactive")).toEqual(["reactive:Constructing", "reactive.ready", "reactive:Constructed"]);
  });

  it("R9.8 O1b the same construct at top level keeps that order", () => {
    const s = services();
    class ReactiveChild extends ComponentVM {
      declare ready: boolean;
      constructor() {
        super(base(s, "reactive"));
        observable(this, { ready: false });
      }
      protected override _onConstruct(): void {
        this.ready = true;
      }
    }
    const reactive = new ReactiveChild();
    const log = hubLog(s.hub);

    reactive.construct();
    expect(log).toEqual(["reactive:Constructing", "reactive.ready", "reactive:Constructed"]);
  });

  it("R9.8 O2 a registered write and a hand-written notification in one observer run reach the hub in statement order", () => {
    const s = services();
    class Copier extends ComponentVM {
      declare source: number;
      declare mirror: number;
      #legacy = 0;
      constructor() {
        super(base(s, "mixed"));
        observable(this, { source: 0, mirror: -1 });
      }
      get legacy(): number {
        return this.#legacy;
      }
      copy(): void {
        const value = this.source;
        this.mirror = value; // registered state (a partly migrated view-model)
        this.#legacy = value; // hand-written state
        this._notifyPropertyChanged("legacy");
      }
    }
    const vm = new Copier();
    const log = hubLog(s.hub);
    vm.copy();
    expect(log.splice(0)).toEqual(["mixed.mirror", "mixed.legacy"]);

    onHub(s, vm, "source", () => {
      vm.copy();
    });
    vm.source = 1;
    expect(log).toEqual(["mixed.source", "mixed.mirror", "mixed.legacy"]);
  });

  it("R9.8 OR5 an announcement settled during a producer flush still precedes the direct send that caused the flush", () => {
    const s = services();
    class Copier extends ComponentVM {
      declare source: number;
      declare mirror: number;
      declare other: number;
      #legacy = 0;
      constructor() {
        super(base(s, "mixed"));
        observable(this, { source: 0, mirror: 0, other: 0 });
      }
      get legacy(): number {
        return this.#legacy;
      }
      copy(): void {
        const value = this.source;
        this.mirror = value;
        this.#legacy = value;
        this._notifyPropertyChanged("legacy");
      }
    }
    const vm = new Copier();
    onHub(s, vm, "source", () => {
      vm.copy();
    });
    // An observer that writes the same view-model while the flush delivers `mirror`: the end is found again.
    vm.propertyChanged.subscribe((name) => {
      if (name === "mirror") vm.other = vm.mirror;
    });
    const log = hubLog(s.hub);

    vm.source = 1;
    expect(log).toEqual(["mixed.source", "mixed.mirror", "mixed.other", "mixed.legacy"]);
  });

  it("R9.8 OR5c control: the same run with hand-written sends only gives mirror, other, legacy", () => {
    const s = services();
    class Hand extends ComponentVM {
      #mirror = 0;
      #other = 0;
      get mirror(): number {
        return this.#mirror;
      }
      get other(): number {
        return this.#other;
      }
      setOther(value: number): void {
        this.#other = value;
        this._notifyPropertyChanged("other");
      }
      run(value: number): void {
        this.#mirror = value;
        this._notifyPropertyChanged("mirror");
        this._notifyPropertyChanged("legacy");
      }
    }
    const vm = new Hand(base(s, "hand"));
    onHub(s, vm, "mirror", () => {
      vm.setOther(vm.mirror);
    });
    const log = hubLog(s.hub);

    vm.run(1);
    expect(log).toEqual(["hand.mirror", "hand.other", "hand.legacy"]);
  });

  it("R9.8 OR6 producer order holds for user code that a model assignment calls (onModelChanged)", () => {
    const s = services();
    interface Doc {
      readonly title: string;
    }
    class DocVM extends ComponentVMOf<Doc> {
      declare title: string;
      #shout = "";
      constructor(onModelChanged: (model: Doc) => void) {
        super({ ...base(s, "doc"), model: { title: "a" }, onModelChanged });
        observable(this, { title: "a" });
      }
      get shout(): string {
        return this.#shout;
      }
      setShout(value: string): void {
        this.#shout = value;
        this._notifyPropertyChanged("shout");
      }
    }
    const doc: DocVM = new DocVM((model) => {
      doc.title = model.title; // registered (migrated)
      doc.setShout(model.title.toUpperCase()); // hand-written (not migrated yet)
    });
    const driver = new Source(s, "driver");
    onHub(s, driver, "n", () => {
      doc.model = { title: String(driver.n) };
    });
    const log = hubLog(s.hub);

    driver.n = 2;
    expect(of(log, "doc")).toEqual(["doc.model", "doc.title", "doc.shout"]);
  });

  it("R9.8 the local-only raise flushes", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const local: string[] = [];
    vm.propertyChanged.subscribe((name) => local.push(name));
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 5;
      vm.raise();
    });

    trigger.n = 2;
    expect(local).toEqual(["n", "raised"]);
  });

  it("R9.8 the collection sends of a composite and a group flush their container", () => {
    const s = services();
    class LabeledList extends CompositeVM<ComponentVM> {
      declare label: string;
      constructor() {
        super(base(s, "list"));
        observable(this, { label: "" });
      }
    }
    class LabeledGroup extends GroupVM<ComponentVM> {
      declare label: string;
      constructor() {
        super(base(s, "group"));
        observable(this, { label: "" });
      }
    }
    const list = new LabeledList();
    const group = new LabeledGroup();
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      list.label = "one";
      list.add(new ComponentVM(base(s, "a")));
      group.label = "two";
      group.add(new ComponentVM(base(s, "b")));
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(log).toEqual(["trigger.n", "list.label", "list:add", "group.label", "group:add"]);
  });

  it("R9.8, R15.2 a container and a resource commit before their flush, so the flushed observers read them fresh", () => {
    const s = services();
    class LabeledList extends CompositeVM<ComponentVM> {
      declare label: string;
      constructor() {
        super(base(s, "list"));
        observable(this, { label: "" });
      }
    }
    class Query extends AsyncResourceVM<string> {
      declare note: string;
      constructor() {
        super({ ...base(s, "query"), loader: () => new Promise<string>(() => undefined) });
        observable(this, { note: "" });
      }
    }
    const list = new LabeledList();
    const query = new Query();
    const count = watch(s, () => list.count, "count");
    const state = watch(s, () => query.state.status, "state");
    const seen: unknown[] = [];
    list.propertyChanged.subscribe((name) => {
      if (name === "label") seen.push(count.vm.value);
    });
    query.propertyChanged.subscribe((name) => {
      if (name === "note") seen.push(state.vm.value);
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      list.label = "x";
      list.add(new ComponentVM(base(s, "a")));
      query.note = "y";
      void query.load();
    });

    trigger.n = 2;
    expect(seen).toEqual([1, "Loading"]);
  });

  it("R9.8 a tree node whose flush disposes it sends nothing more", () => {
    const s = services();
    class Tree extends HierarchicalVM<string, Tree> {
      declare tag: string;
      constructor(model: string) {
        super({ ...base(s, model), model, childrenFactory: () => [] });
        observable(this, { tag: "" });
      }
    }
    const root = new Tree("root");
    const child = new Tree("child");
    root.addChild(child);
    root.propertyChanged.subscribe((name) => {
      if (name === "tag") root.dispose();
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      root.tag = "x";
      root.removeChild(child);
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(of(log, "root")).toEqual(["root.tag", "root:Disposed"]);
  });

  it("R9.8 the four tree sends flush their sender: the structure message, the child's parent and the children", () => {
    const s = services();
    class Tree extends HierarchicalVM<string, Tree> {
      declare tag: string;
      constructor(model: string) {
        super({ ...base(s, model), model, childrenFactory: () => [] });
        observable(this, { tag: "" });
      }
    }
    const root = new Tree("root");
    const child = new Tree("child");
    const trigger = new Source(s, "trigger");
    let step = (): void => undefined;
    onHub(s, trigger, "n", () => {
      step();
    });
    const log = hubLog(s.hub);

    step = () => {
      root.tag = "r1";
      child.tag = "c1";
      root.addChild(child);
    };
    trigger.n = 2;
    expect(log.splice(0)).toEqual(["trigger.n", "root.tag", "root:added", "child.tag", "child.parent"]);
    step = () => {
      root.tag = "r2";
      child.tag = "c2";
      root.removeChild(child);
    };
    trigger.n = 3;
    expect(log.splice(0)).toEqual(["trigger.n", "root.tag", "root:removed", "child.tag", "child.parent"]);
    root.addChild(child);
    log.length = 0;
    step = () => {
      root.tag = "r3";
      root.invalidateChildren();
    };
    trigger.n = 4;
    expect(log).toEqual(["trigger.n", "root.tag", "root.children"]);
  });

  it("R9.8 the state send of an AsyncResourceVM flushes it", () => {
    const s = services();
    class Query extends AsyncResourceVM<string> {
      declare note: string;
      constructor() {
        super({ ...base(s, "query"), loader: () => new Promise<string>(() => undefined) });
        observable(this, { note: "" });
      }
    }
    const query = new Query();
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      query.note = "loading";
      void query.load();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(log).toEqual(["trigger.n", "query.note", "query.state"]);
  });

  it("R9.8, R3.8 a send of a view-model also flushes the forwarding decorators that send through it", () => {
    const s = services();
    class Decorated extends ForwardingComponentVM<{ title: string }> {
      declare extra: number;
      constructor(wrapped: ComponentVMOf<{ title: string }>) {
        super(wrapped);
        observable(this, { extra: 0 });
      }
    }
    const doc = new ComponentVMOf<{ title: string }>({ ...base(s, "doc"), model: { title: "a" } });
    const decorated = new Decorated(doc);
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      decorated.extra = 1;
      doc.republishModel();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(log).toEqual(["trigger.n", "doc.extra", "doc.model"]);
  });

  it("R9.8, R15.2 a status transition flushes before the status is assigned", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const seen: string[] = [];
    vm.propertyChanged.subscribe((name) => {
      if (name === "n") seen.push(ConstructionStatus[vm.status]);
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 7;
      vm.construct();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(seen).toEqual(["Destructed"]);
    expect(of(log, "vm")).toEqual(["vm.n", "vm:Constructing", "vm:Constructed"]);
  });
});

describe("a flush that disposes the sender (R9.8)", () => {
  it("R9.8 a status transition whose flush disposes the view-model publishes nothing more", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    vm.propertyChanged.subscribe((name) => {
      if (name === "n") vm.dispose();
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 7;
      vm.construct();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(of(log, "vm")).toEqual(["vm.n", "vm:Disposed"]);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });

  it("R9.8 a helper call or a local raise whose flush disposes the view-model delivers nothing", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const local: string[] = [];
    vm.propertyChanged.subscribe((name) => {
      local.push(name);
      if (name === "n") vm.dispose();
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 7;
      vm.ping();
      vm.raise();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(of(log, "vm")).toEqual(["vm.n", "vm:Disposed"]);
    // The Disposed transition's own raises, and no ping or raised after them.
    expect(local).toEqual(["n", "status", "isConstructed"]);
  });

  it("R9.8 a local raise whose flush disposes the view-model inside an open helper pair emits nothing more", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const local: string[] = [];
    vm.propertyChanged.subscribe((name) => {
      local.push(name);
      if (name === "n") vm.dispose();
    });
    onHub(s, vm, "ping", () => {
      vm.n = 7;
      vm.raise();
    });

    vm.ping();
    // The ping pair was admitted before the disposal, so it completes; the raise comes after Disposed.
    expect(local).toEqual(["n", "status", "isConstructed", "ping"]);
  });
});

describe("R9.5 disposal", () => {
  it("R9.5 the queued announcements reach the hub before Disposed, and nothing of the view-model after it", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 5;
      vm.dispose();
    });
    s.hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage && m.sender === vm) vm.n = 9;
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(of(log, "vm")).toEqual(["vm.n", "vm:Disposed"]);
    expect(vm.n).toBe(5);
  });

  it("R9.5 a disposal that flushes admits no lifecycle transition from the flushed observers", () => {
    const s = services();
    const vm = new Mixed(s, "vm");
    const attempts: unknown[] = [];
    vm.propertyChanged.subscribe((name) => {
      if (name === "n") attempts.push(thrownBy(() => vm.construct()));
    });
    const trigger = new Source(s, "trigger");
    onHub(s, trigger, "n", () => {
      vm.n = 5;
      vm.dispose();
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(attempts).toHaveLength(1);
    expect(attempts[0]).toBeInstanceOf(StatusTransitionError);
    expect(of(log, "vm")).toEqual(["vm.n", "vm:Disposed"]);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });
});

describe("R15.2 the publication hold", () => {
  it("R15.2 fix-r2 L323 a write by a hub observer during a publication is announced after the library's own local emission", () => {
    const s = services();
    const mirror = new Mixed(s, "mirror");
    const legacy = new Mixed(s, "legacy");
    const order: string[] = [];
    onHub(s, legacy, "ping", () => {
      mirror.n = 1;
    });
    legacy.propertyChanged.subscribe((name) => order.push(`legacy:${name}`));
    mirror.propertyChanged.subscribe((name) => order.push(`mirror:${name}`));

    legacy.ping();
    expect(order).toEqual(["legacy:ping", "mirror:n"]);
  });

  it("R15.2 OR7 inside hub.batch the reactive and hand-written sends of a view-model keep statement order", () => {
    const s = services();
    class Pair extends Mixed {
      declare b: number;
      constructor() {
        super(s, "mixed");
        observable(this, { b: 0 });
      }
    }
    const vm = new Pair();
    const log = hubLog(s.hub);

    s.hub.batch(() => {
      vm.n = 1;
      vm.ping();
      vm.b = 2;
      expect(log).toEqual([]);
    });
    expect(log).toEqual(["mixed.n", "mixed.ping", "mixed.b"]);
  });

  it("R9.7 O3 inside hub.batch with a re-entrant local observer, the hub later delivers in the local order", () => {
    const s = services();
    class Pair extends ComponentVM {
      declare a: number;
      declare b: number;
      constructor() {
        super(base(s, "pair"));
        observable(this, { a: 0, b: 0 });
        computed(this, "sum");
      }
      get sum(): number {
        return this.a + this.b;
      }
    }
    const vm = new Pair();
    const local: string[] = [];
    vm.propertyChanged.subscribe((name) => {
      local.push(`pair.${name}`);
      if (name === "a" && vm.b === 0) vm.b = 1;
    });
    const log = hubLog(s.hub);

    s.hub.batch(() => {
      vm.a = 1;
      expect(log).toEqual([]);
    });
    expect(local).toEqual(["pair.a", "pair.sum", "pair.b", "pair.sum"]);
    expect(log).toEqual(local);
  });

  it("R8.1 O4 one write announces across view-models by height, then creation order", () => {
    const s = services();
    class Settings extends ComponentVM {
      declare theme: string;
      constructor() {
        super(base(s, "settings"));
        observable(this, { theme: "light" });
      }
    }
    const settings = new Settings();
    class Item extends ComponentVM {
      constructor(name: string) {
        super(base(s, name));
        computed(this, "label", "badge");
      }
      get label(): string {
        return `${this.name}:${settings.theme}`;
      }
      get badge(): string {
        return this.label.toUpperCase();
      }
    }
    const second = new Item("itemB");
    const first = new Item("itemA");
    activate(first);
    activate(second);
    const log = hubLog(s.hub);

    settings.theme = "dark";
    expect(log).toEqual(["settings.theme", "itemB.label", "itemA.label", "itemB.badge", "itemA.badge"]);
  });

  it("R15.2 a publication whose delivery throws releases its hold", () => {
    const s = services();
    let failing = true;
    const hub: IMessageHub = {
      messages: s.hub.messages,
      send: (message) => {
        if (failing) throw new Error("hub failed");
        s.hub.send(message);
      },
    };
    class Legacy extends ComponentVM {
      ping(): void {
        this._notifyPropertyChanged("ping");
      }
    }
    const legacy = new Legacy({ name: "legacy", hub, dispatcher: s.dispatcher });
    const source = new Mixed(s, "source");
    const log = hubLog(s.hub);

    expect(() => legacy.ping()).toThrow("hub failed");
    failing = false;
    source.n = 3;
    expect(log).toEqual(["source.n"]);
  });

  it("R19.11 a drain that a publication held takes the bound owner of the first write that asked for it", () => {
    setReactiveDevelopmentDiagnostics(null);
    const s = services();
    const quietHub: Services = { hub: new MessageHub({ developmentDiagnostics: false }), dispatcher: s.dispatcher };
    const legacy = new Mixed(s, "legacy");
    const quiet = new Mixed(quietHub, "quiet");
    const loud = new Mixed(s, "loud");
    quiet.propertyChanged.subscribe((name) => {
      if (name === "n" && quiet.n < 12_000) quiet.n += 1;
    });
    legacy.propertyChanged.subscribe((name) => {
      if (name !== "ping") return;
      quiet.n = 1; // the first write: the held drain's bound owner has no bound
      loud.n = 1;
    });

    expect(thrownBy(() => legacy.ping())).toBeUndefined();
    expect(quiet.n).toBe(12_000);
  });

  it("R9.6, R9.8 a producer flush under a publication hold counts its deliveries toward the bound of the held drain", () => {
    /** The legacy publication holds the drain; each delivery of p.n that p's flush makes writes p.n again. */
    const flushLoop = (diagnostics: boolean): { error: unknown; n: number } => {
      setReactiveDevelopmentDiagnostics(diagnostics);
      const s = services();
      const legacy = new Mixed(s, "legacy");
      const p = new Mixed(s, "p");
      legacy.propertyChanged.subscribe((name) => {
        if (name !== "ping") return;
        p.n = 1;
        p.ping();
      });
      p.propertyChanged.subscribe((name) => {
        if (name === "n" && p.n < 12_000) p.n += 1;
      });
      const error = thrownBy(() => {
        legacy.ping();
      });
      return { error, n: p.n };
    };

    const on = flushLoop(true);
    expect(on.error).toBeInstanceOf(ReactiveOverflowError);
    expect((on.error as Error).message).toMatch(/cycle involving: Mixed\(p\)\.n x10001/);

    const off = flushLoop(false);
    expect(off.error).toBeUndefined();
    expect(off.n).toBe(12_000);
  });
});
