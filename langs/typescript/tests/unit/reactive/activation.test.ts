// Activation of registered reactive state (R4.1 to R4.6, R3.8): the triggers, the container cascade, silent
// baselines and memoization, ported from the prototype's activation.test.ts, with the container and decorator cases of
// phase 2.
import { describe, expect, it } from "vitest";
import { Subject, type Observable, type SchedulerLike } from "rxjs";
import { captureRxUnhandledErrors } from "../../setup.js";
import { DeferredScheduler } from "../../support/helpers.js";
import {
  AggregateVM1,
  AggregateVM2,
  AggregateVM3,
  AggregateVM4,
  AggregateVM5,
  AggregateVM6,
  CollectionChangedMessage,
  type ComponentVMBase,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  ForwardingComponentVM,
  ForwardingCompositeVM,
  GroupVM,
  HierarchicalVM,
  type IDispatcher,
  type IMessage,
  type IMessageHub,
  PropertyChangedMessage,
  RxDispatcher,
  TreeStructureChangedMessage,
} from "../../../src/index.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { computed, observable, signal } from "../../../src/reactive/helpers.js";
import { containerChildren } from "../../../src/reactive/library.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { base, Recorder, type Services, services, Source, thrownBy } from "./vmSupport.js";

/** A leaf whose computed `twice` reads `source.n` and logs each evaluation by the leaf's name. */
class Leaf extends ComponentVM {
  constructor(
    s: { readonly hub: IMessageHub; readonly dispatcher: IDispatcher },
    name: string,
    readonly source: Source,
    readonly log: string[],
    options: { readonly background?: boolean; readonly onConstruct?: () => void } = {},
  ) {
    super({ ...base(s as Services, name), ...options });
    computed(this, "twice");
  }

  get twice(): number {
    this.log.push(this.name);
    return this.source.n * 2;
  }
}

function isActivated(vm: ComponentVMBase): boolean {
  return viewModels().isActivated(vm);
}

/** A hub that throws on the messages that `fails` selects, once armed. */
class FailingHub implements IMessageHub {
  readonly #subject = new Subject<IMessage>();
  armed = false;

  constructor(private readonly fails: (message: IMessage) => boolean) {}

  get messages(): Observable<IMessage> {
    return this.#subject.asObservable();
  }

  send(message: IMessage): void {
    if (this.armed && this.fails(message)) throw new Error("publication failed");
    this.#subject.next(message);
  }
}

describe("triggers (R4.2, R4.3, R4.6)", () => {
  it("R4.2 (a) the first construct takes the baselines after Constructing is published and before _onConstruct runs", () => {
    const s = services();
    const source = new Source(s);
    const rec = new Recorder(s.hub, { status: true });
    class Reader extends Leaf {
      protected override _onConstruct(): void {
        this.log.push("onConstruct");
      }
    }
    // The reader logs its baselines into the recorder's events.
    const reader = new Reader(s, "reader", source, rec.events);
    source.n = 2;
    expect(rec.take()).toEqual(["hub:source.n"]);

    reader.construct();
    expect(rec.take()).toEqual([
      "status:reader.Constructing",
      "reader",
      "onConstruct",
      "status:reader.Constructed",
    ]);
    source.n = 3;
    expect(rec.hubNames()).toEqual(["source.n", "reader.twice"]);
  });

  it("R4.2 (a) a background construct takes the baselines in its hook, before _onConstruct", () => {
    const s = services();
    const background = new DeferredScheduler();
    const dispatcher = new RxDispatcher(s.dispatcher.foreground, background as unknown as SchedulerLike);
    const log: string[] = [];
    const reader = new Leaf({ hub: s.hub, dispatcher }, "reader", new Source(s), log, {
      background: true,
      onConstruct: () => log.push("onConstruct"),
    });
    reader.construct();
    expect(reader.status).toBe(ConstructionStatus.Constructing);
    expect(log).toEqual([]);
    background.runAll();
    expect(log).toEqual(["reader", "onConstruct"]);
    expect(reader.status).toBe(ConstructionStatus.Constructed);
  });

  it("R4.2 (b) the first propertyChanged subscription activates the view-model", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const reader = new Leaf(s, "reader", source, log);
    const rec = new Recorder(s.hub);
    source.n = 5;
    expect(rec.hubNames()).toEqual(["source.n"]);
    expect(log).toEqual([]);
    const subscription = reader.propertyChanged.subscribe(() => undefined);
    expect(log).toEqual(["reader"]);
    source.n = 6;
    expect(rec.hubNames()).toEqual(["source.n", "reader.twice"]);
    subscription.unsubscribe();
  });

  it("R4.3 activation is idempotent and does nothing once disposal started", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const reader = new Leaf(s, "reader", source, log);
    activate(reader);
    activate(reader);
    reader.construct();
    reader.propertyChanged.subscribe(() => undefined);
    expect(log).toEqual(["reader"]);

    const other = new Leaf(s, "other", source, log);
    other.dispose();
    activate(other);
    other.propertyChanged.subscribe(() => undefined);
    expect(log).toEqual(["reader"]);
    const rec = new Recorder(s.hub);
    source.n = 2;
    expect(rec.hubNames()).toEqual(["source.n", "reader.twice"]);
  });

  it("R4.1 step 3, R16.3 baselines are silent; a throwing baseline leaves an error node with no report and no announcement", async () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const reader = new Leaf(s, "reader", source, log);
    class Fragile extends ComponentVM {
      constructor() {
        super(base(s, "fragile"));
        computed(this, "value");
      }
      get value(): number {
        if (source.n < 0) throw new Error("negative");
        return source.n;
      }
    }
    source.n = -1;
    const fragile = new Fragile();
    const rec = new Recorder(s.hub, { status: true });
    activate(fragile);
    reader.construct();
    fragile.construct();
    expect(rec.take().filter((event) => event.startsWith("hub:"))).toEqual([]);
    expect(log).toEqual(["reader"]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toEqual([]);
    expect(() => fragile.value).toThrow("negative");
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toEqual([]);

    source.n = 4;
    expect(rec.hubNames()).toEqual(["source.n", "reader.twice", "fragile.value"]);
    expect(fragile.value).toBe(4);
  });

  it("R4.1 step 3, R3.9 activation evaluates each computed once, also when an earlier baseline pulled it", () => {
    const s = services();
    const calls: string[] = [];
    class Chain extends ComponentVM {
      declare readonly n: number;
      constructor() {
        super(base(s, "chain"));
        observable(this, { n: 1 });
        computed(this, "top", "low");
      }
      get top(): number {
        calls.push("top");
        return this.low + 1;
      }
      get low(): number {
        calls.push("low");
        return this.n;
      }
    }
    const vm = new Chain();
    activate(vm);
    expect(calls).toEqual(["top", "low"]);
    for (let i = 0; i < 3; i += 1) expect(vm.top).toBe(2);
    expect(calls).toEqual(["top", "low"]);
  });

  it("R4.1, R4.4 an activation runs untracked and as one evaluation frame: a write during its cascade throws ReactiveWriteError", () => {
    const s = services();
    const attempts: unknown[] = [];
    class Writing extends AggregateVM1<ComponentVM> {
      readonly sig = signal(this, 0);
      override components(): readonly ComponentVMBase[] {
        attempts.push(thrownBy(() => (this.sig.value = this.sig.peek() + 1)));
        // A read here is no dependency of the frame that caused the activation.
        void this.sig.value;
        return super.components();
      }
    }
    const aggregate = new Writing({ ...base(s, "agg"), component1: () => new ComponentVM(base(s, "slot")) });
    class Caller extends ComponentVM {
      evaluations = 0;
      constructor() {
        super(base(s, "caller"));
        computed(this, "value");
      }
      get value(): number {
        this.evaluations += 1;
        // Trigger (b): a subscription activates inside a frame; `activate()` would be refused there (R5.7).
        aggregate.propertyChanged.subscribe().unsubscribe();
        return 1;
      }
    }
    const caller = new Caller();
    activate(caller);
    expect(attempts).toHaveLength(1);
    expect(attempts[0]).toBeInstanceOf(ReactiveWriteError);
    expect(aggregate.sig.peek()).toBe(0);
    aggregate.sig.value = 5;
    expect(caller.evaluations).toBe(1);
  });

  it("R4.6 a destructed view-model that is still held keeps computing and announcing", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const reader = new Leaf(s, "reader", source, log);
    reader.construct();
    reader.destruct();
    expect(reader.status).toBe(ConstructionStatus.Destructed);
    const rec = new Recorder(s.hub);
    source.n = 7;
    expect(rec.hubNames()).toEqual(["source.n", "reader.twice"]);
    expect(log).toEqual(["reader", "reader"]);
    expect(reader.twice).toBe(14);
  });
});

describe("the container cascade (R4.1 step 2, R4.2 c and d)", () => {
  it("R4.2 (a), (c) a CompositeVM that registers nothing is constructed, and a child with a registered computed added later is activated at once", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const container = new CompositeVM<ComponentVM>(base(s, "container"));
    container.construct();
    expect(isActivated(container)).toBe(true);
    container.add(new Leaf(s, "late", source, log));
    expect(log).toEqual(["late"]);
    const rec = new Recorder(s.hub);
    source.n = 2;
    expect(rec.hubNames()).toEqual(["source.n", "late.twice"]);
  });

  it("R4.1 step 2 an activated CompositeVM activates its children depth-first, before its own baselines", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    class Shell extends CompositeVM<ComponentVM> {
      constructor(name: string) {
        super(base(s, name));
        computed(this, "summary");
      }
      get summary(): number {
        log.push(this.name);
        return source.n;
      }
    }
    const outer = new Shell("outer");
    const inner = new Shell("inner");
    inner.add(new Leaf(s, "a", source, log));
    outer.add(new Leaf(s, "first", source, log));
    outer.add(inner);
    outer.add(new Leaf(s, "last", source, log));
    expect(log).toEqual([]);
    activate(outer);
    expect(log).toEqual(["first", "a", "inner", "last", "outer"]);
  });

  it.each(["composite", "group"] as const)(
    "R4.2 (c) a %s that is activated activates each child of add, insert and setAt after the commit and before its change send",
    (kind) => {
      const s = services();
      const source = new Source(s);
      const log: string[] = [];
      const container =
        kind === "composite" ? new CompositeVM<ComponentVM>(base(s, "box")) : new GroupVM<ComponentVM>(base(s, "box"));
      // Each baseline logs whether the membership has committed: the child holds its parent link.
      class Linked extends Leaf {
        override get twice(): number {
          this.log.push(`${this.name}:${this._parent === null ? "detached" : "linked"}`);
          return this.source.n * 2;
        }
      }
      container.collectionChanged.subscribe((event) => log.push(`changed:${event.action}`));
      activate(container);
      container.add(new Linked(s, "added", source, log));
      container.insert(0, new Linked(s, "inserted", source, log));
      container.setAt(1, new Linked(s, "replacing", source, log));
      expect(log).toEqual([
        "added:linked",
        "changed:add",
        "inserted:linked",
        "changed:add",
        "replacing:linked",
        "changed:remove",
        "changed:add",
      ]);
    },
  );

  it.each(["composite", "group"] as const)(
    "R4.2 (c) the population of an activated %s activates its children, also a background child whose own construct has not run",
    (kind) => {
      const s = services();
      const background = new DeferredScheduler();
      const dispatcher = new RxDispatcher(s.dispatcher.foreground, background as unknown as SchedulerLike);
      const source = new Source(s);
      const log: string[] = [];
      const children = (): Leaf[] => [
        new Leaf({ hub: s.hub, dispatcher }, "one", source, log, { background: true }),
        new Leaf({ hub: s.hub, dispatcher }, "two", source, log, { background: true }),
      ];
      const container =
        kind === "composite"
          ? new CompositeVM<ComponentVM>({ ...base(s, "box"), children })
          : new GroupVM<ComponentVM>({ ...base(s, "box"), children });
      container.collectionChanged.subscribe(() => log.push("changed"));
      container.construct();
      // Each child published Constructing; its hook, with its own trigger (a), waits on the background.
      expect(container.status).toBe(ConstructionStatus.Constructing);
      expect(log).toEqual(["one", "two", "changed", "changed"]);
      background.runAll();
      expect(container.status).toBe(ConstructionStatus.Constructed);
      expect(log).toEqual(["one", "two", "changed", "changed"]);
    },
  );

  /** A leaf whose class field replaced its registered accessor (R3.12). */
  class Shadowed extends ComponentVM {
    declare x: number;
    constructor(s: Services, name: string) {
      super(base(s, name));
      observable(this, { x: 0 });
    }
  }
  class ShadowedByField extends Shadowed {
    override x = 5;
  }

  it("R3.12, R4.1 step 2 a child's usage error does not stop the cascade, and the activation raises the first one when it completes", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const container = new CompositeVM<ComponentVM>(base(s, "box"));
    const first = new ShadowedByField(s, "first");
    container.add(first);
    container.add(new ShadowedByField(s, "second"));
    container.add(new Leaf(s, "fine", source, log));
    expect(() => {
      activate(container);
    }).toThrow("ShadowedByField(first): 'x' is shadowed by a class field; declare it with 'declare'");
    expect(isActivated(container)).toBe(true);
    expect(isActivated(first)).toBe(false);
    expect(log).toEqual(["fine"]);
    // The child stays unactivated, so its own next trigger raises again.
    expect(() => {
      first.construct();
    }).toThrow("ShadowedByField(first): 'x' is shadowed");
  });

  it("R3.12, R4.2 (c) a child's usage error does not fail the container operation; the child's own next trigger raises it", () => {
    const s = services();
    const container = new GroupVM<ComponentVM>(base(s, "box"));
    activate(container);
    const child = new ShadowedByField(s, "child");
    container.add(child);
    expect(container.count).toBe(1);
    expect(isActivated(child)).toBe(false);
    expect(() => {
      activate(child);
    }).toThrow("ShadowedByField(child): 'x' is shadowed");
  });

  it("R3.12 a container's wait for a background child activates nothing: a child whose activation fails rolls the container back", () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    const background = new DeferredScheduler();
    const dispatcher = new RxDispatcher(s.dispatcher.foreground, background as unknown as SchedulerLike);
    class BackgroundShadowed extends ComponentVM {
      declare x: number;
      constructor() {
        super({ name: "child", hub: s.hub, dispatcher, background: true });
        observable(this, { x: 0 });
      }
    }
    class WithField extends BackgroundShadowed {
      override x = 5;
    }
    const child = new WithField();
    const container = new CompositeVM<ComponentVM>({ ...base(s, "box"), children: () => [child] });
    container.construct();
    expect(child.status).toBe(ConstructionStatus.Constructing);
    expect(container.status).toBe(ConstructionStatus.Constructing);
    // The child's own hook raises the usage error and rolls it back; the container's walk sees it and rolls back.
    expect(() => {
      background.runAll();
    }).toThrow("WithField(child): 'x' is shadowed");
    expect(child.status).toBe(ConstructionStatus.Destructed);
    expect(container.status).toBe(ConstructionStatus.Destructed);
    expect(reports).toEqual([]);
  });

  it("R3.12 the wait of a failed attach for its auto-constructed background child activates nothing", async () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    const background = new DeferredScheduler();
    const dispatcher = new RxDispatcher(s.dispatcher.foreground, background as unknown as SchedulerLike);
    class BackgroundShadowed extends ComponentVM {
      declare x: number;
      constructor() {
        super({ name: "child", hub: s.hub, dispatcher, background: true });
        observable(this, { x: 0 });
      }
    }
    class WithField extends BackgroundShadowed {
      override x = 5;
    }
    const child = new WithField();
    const container = new CompositeVM<ComponentVM>({ ...base(s, "box"), autoConstructOnAdd: true });
    container.construct();
    // The child's Constructing publication disposes the container, so the attach fails and its compensation waits.
    s.hub.messages.subscribe((message) => {
      if (
        message instanceof ConstructionStatusChangedMessage &&
        message.sender === child &&
        message.status === ConstructionStatus.Constructing
      ) {
        container.dispose();
      }
    });
    expect(() => {
      container.add(child);
    }).toThrow("Cannot attach a child while the container is disposing");
    expect(child.status).toBe(ConstructionStatus.Constructing);
    expect(() => {
      background.runAll();
    }).toThrow("WithField(child): 'x' is shadowed");
    expect(child.status).toBe(ConstructionStatus.Destructed);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toEqual([]);
  });

  it("R4.2 (c) a population that a subclass attaches outside a construct activates its children", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    class Loader extends CompositeVM<ComponentVM> {
      load(children: ComponentVM[]): void {
        this._attachPopulation(children);
      }
    }
    const loader = new Loader(base(s, "loader"));
    activate(loader);
    loader.load([new Leaf(s, "one", source, log), new Leaf(s, "two", source, log)]);
    expect(log).toEqual(["one", "two"]);
    expect([...loader].every((child) => child.status === ConstructionStatus.Destructed)).toBe(true);
  });

  it("R4.2 (c) a transfer into an activated container activates the child", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const from = new GroupVM<ComponentVM>(base(s, "from"));
    const to = new CompositeVM<ComponentVM>(base(s, "to"));
    const child = new Leaf(s, "moved", source, log);
    from.add(child);
    activate(to);
    expect(log).toEqual([]);
    to.add(child);
    expect(log).toEqual(["moved"]);
    expect(from.count).toBe(0);
  });

  it("R4.2 (c) a child committed by an attach whose publication then throws is still activated", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    const failing = new FailingHub((message) => message instanceof CollectionChangedMessage);
    const from = new GroupVM<ComponentVM>({ name: "from", hub: failing, dispatcher: s.dispatcher });
    const to = new CompositeVM<ComponentVM>(base(s, "to"));
    const child = new Leaf(s, "moved", source, log);
    from.add(child);
    activate(to);
    failing.armed = true;
    // The old parent's remove publication fails after the transfer committed.
    expect(() => {
      to.add(child);
    }).toThrow("publication failed");
    expect(to.count).toBe(1);
    expect(log).toEqual(["moved"]);

    const treeHub = new FailingHub((message) => message instanceof TreeStructureChangedMessage);
    class Node extends HierarchicalVM<string, Node> {
      constructor(model: string) {
        super({ name: model, hub: treeHub, dispatcher: s.dispatcher, model, childrenFactory: () => [] });
        computed(this, "label");
      }
      get label(): string {
        log.push(this.model);
        return this.model;
      }
    }
    const root = new Node("root");
    activate(root);
    treeHub.armed = true;
    const added = new Node("added");
    expect(() => {
      root.addChild(added);
    }).toThrow("publication failed");
    expect(root.children).toEqual([added]);
    expect(log).toEqual(["moved", "root", "added"]);
  });

  const aggregates: readonly (readonly [number, (s: Services, slots: (() => Leaf)[]) => ComponentVMBase])[] = [
    [1, (s, f) => new AggregateVM1({ ...base(s, "agg"), component1: f[0]! })],
    [2, (s, f) => new AggregateVM2({ ...base(s, "agg"), component1: f[0]!, component2: f[1]! })],
    [3, (s, f) => new AggregateVM3({ ...base(s, "agg"), component1: f[0]!, component2: f[1]!, component3: f[2]! })],
    [
      4,
      (s, f) =>
        new AggregateVM4({
          ...base(s, "agg"),
          component1: f[0]!,
          component2: f[1]!,
          component3: f[2]!,
          component4: f[3]!,
        }),
    ],
    [
      5,
      (s, f) =>
        new AggregateVM5({
          ...base(s, "agg"),
          component1: f[0]!,
          component2: f[1]!,
          component3: f[2]!,
          component4: f[3]!,
          component5: f[4]!,
        }),
    ],
    [
      6,
      (s, f) =>
        new AggregateVM6({
          ...base(s, "agg"),
          component1: f[0]!,
          component2: f[1]!,
          component3: f[2]!,
          component4: f[3]!,
          component5: f[4]!,
          component6: f[5]!,
        }),
    ],
  ];

  it.each(aggregates)(
    "R4.2 (c) an AggregateVM%i whose slots are populated during an activated construct activates each slot before its change sends",
    (arity, make) => {
      const s = services();
      const source = new Source(s);
      const rec = new Recorder(s.hub);
      const names = Array.from({ length: arity }, (_, index) => `slot${String(index + 1)}`);
      // Each slot logs its baseline into the recorder's events, before the slot's own construct.
      const aggregate = make(
        s,
        names.map((name) => () => new Leaf(s, name, source, rec.events)),
      );
      aggregate.construct();
      const events = rec.take();
      expect(events.slice(0, arity + 1)).toEqual([...names, "hub:agg.component1"]);
      expect(events.filter((event) => !event.startsWith("hub:"))).toEqual(names);
    },
  );

  it.each(aggregates)(
    "R4.1 step 2 the cascade reads the component slots of an AggregateVM%i, and only those",
    (arity, make) => {
      const s = services();
      const source = new Source(s);
      const names = Array.from({ length: arity }, (_, index) => `slot${String(index + 1)}`);
      const aggregate = make(
        s,
        names.map((name) => () => new Leaf(s, name, source, [])),
      );
      expect([...containerChildren(aggregate)]).toEqual([]);
      aggregate.construct();
      expect([...containerChildren(aggregate)].map((slot) => (slot as Leaf).name)).toEqual(names);
    },
  );

  it("R4.2 (c) a slot that an aggregate commits while a previous slot fails to dispose is still activated", () => {
    const s = services();
    const source = new Source(s);
    const log: string[] = [];
    let generation = 0;
    class Brittle extends Leaf {
      override dispose(): void {
        super.dispose();
        throw new Error("dispose failed");
      }
    }
    const aggregate = new AggregateVM1<Leaf>({
      ...base(s, "agg"),
      component1: () => {
        generation += 1;
        return new Brittle(s, `slot${String(generation)}`, source, log);
      },
    });
    aggregate.construct();
    expect(log).toEqual(["slot1"]);
    expect(() => {
      aggregate.reconstruct();
    }).toThrow("dispose failed");
    expect(aggregate.component1?.name).toBe("slot2");
    expect(log).toEqual(["slot1", "slot2"]);
  });

  class TreeNode extends HierarchicalVM<string, TreeNode> {
    constructor(
      s: Services,
      model: string,
      readonly log: string[],
      factory: (parent: TreeNode) => Iterable<TreeNode> = () => [],
    ) {
      super({ ...base(s, model), model, childrenFactory: factory });
      computed(this, "label");
    }

    get label(): string {
      this.log.push(this.model);
      return this.model;
    }
  }

  it("R4.1 step 2 the cascade of a HierarchicalVM reaches its materialized children and never calls a children factory", () => {
    const s = services();
    const log: string[] = [];
    let factoryCalls = 0;
    const factory = (): TreeNode[] => {
      factoryCalls += 1;
      return [];
    };
    const root = new TreeNode(s, "root", log, factory);
    const child = new TreeNode(s, "child", log, factory);
    root.addChild(child);
    expect(factoryCalls).toBe(1);
    expect(child.isChildrenMaterialized).toBe(false);
    activate(root);
    expect(log).toEqual(["child", "root"]);
    expect(factoryCalls).toBe(1);
    const unmaterialized = new TreeNode(s, "alone", log, factory);
    activate(unmaterialized);
    expect(factoryCalls).toBe(1);
    expect(unmaterialized.isChildrenMaterialized).toBe(false);
  });

  it("R4.2 (c) a HierarchicalVM child that materializes under an activated tree is activated at once, after the assignment", () => {
    const s = services();
    const log: string[] = [];
    let factoryCalls = 0;
    class Reading extends TreeNode {
      override get label(): string {
        // A baseline that reads its parent's children does not run the parent's factory again.
        return `${super.label}/${String(this.parent?.children.length)}`;
      }
    }
    const root = new TreeNode(s, "root", log, (parent) => {
      factoryCalls += 1;
      return [new Reading(s, "a", parent.log), new Reading(s, "b", parent.log)];
    });
    activate(root);
    expect(log).toEqual(["root"]);
    expect(root.children.map((child) => child.label)).toEqual(["a/2", "b/2"]);
    expect(log).toEqual(["root", "a", "b"]);
    expect(factoryCalls).toBe(1);
  });

  it("R4.2 (c) every materialization of an activated HierarchicalVM activates the new children: addChild on an unmaterialized node activates all three", () => {
    const s = services();
    const log: string[] = [];
    const root = new TreeNode(s, "root", log);
    const node = new TreeNode(s, "node", log, (parent) => [
      new TreeNode(s, `${parent.model}.1`, log),
      new TreeNode(s, `${parent.model}.2`, log),
    ]);
    root.addChild(node);
    activate(root);
    expect(node.isChildrenMaterialized).toBe(false);
    expect(log).toEqual(["node", "root"]);
    const added = new TreeNode(s, "added", log);
    node.addChild(added);
    expect(log).toEqual(["node", "root", "node.1", "node.2", "added"]);
    expect(node.children.map((child) => child.model)).toEqual(["node.1", "node.2", "added"]);
    expect(node.children.every(isActivated)).toBe(true);
  });

  it("R4.2 (c) reparentChild and attachMany activate the children they link", () => {
    const s = services();
    const log: string[] = [];
    const root = new TreeNode(s, "root", log);
    const other = new TreeNode(s, "other", log);
    const moved = new TreeNode(s, "moved", log);
    other.addChild(moved);
    activate(root);
    root.reparentChild(moved);
    expect(log).toEqual(["root", "moved"]);
    const result = root.attachMany([new TreeNode(s, "batch", log)], {
      keyOf: (node) => node.model,
      parentKeyOf: () => null,
    });
    expect(result.added.map((node) => node.model)).toEqual(["batch"]);
    expect(log).toEqual(["root", "moved", "batch"]);
  });

  it("R4.1 step 2 the cascade over a deep hierarchy uses an explicit stack", () => {
    const s = services();
    const log: string[] = [];
    const root = new TreeNode(s, "0", log);
    let tip = root;
    const depth = 20_000;
    for (let level = 1; level <= depth; level += 1) {
      const next = new TreeNode(s, String(level), log);
      tip.addChild(next);
      tip = next;
    }
    activate(root);
    expect(log).toHaveLength(depth + 1);
    expect(log[0]).toBe(String(depth));
    expect(log[depth]).toBe("0");
  });

  it.each(["composite", "group"] as const)(
    "R4.3, R13.3 step 1 a %s whose dispose() a membership transaction defers refuses activation and registration from that call",
    (kind) => {
      const s = services();
      const source = new Source(s);
      const log: string[] = [];
      const container =
        kind === "composite" ? new CompositeVM<ComponentVM>(base(s, "box")) : new GroupVM<ComponentVM>(base(s, "box"));
      const child = new Leaf(s, "child", source, log);
      const seen: unknown[] = [];
      container.collectionChanged.subscribe(() => {
        // The add's transaction is open, so the disposal is deferred.
        container.dispose();
        seen.push(container.status);
        activate(container);
        seen.push(isActivated(container));
        observable(container as typeof container & { late: number }, { late: 1 });
        seen.push(Object.getOwnPropertyDescriptor(container, "late"));
      });
      container.add(child);
      expect(seen).toEqual([ConstructionStatus.Destructed, false, undefined]);
      expect(log).toEqual([]);
      expect(container.status).toBe(ConstructionStatus.Disposed);
    },
  );
});

describe("forwarding decorators (R3.8, R4.5)", () => {
  class Wrapped extends ComponentVMOf<number> {
    declare n: number;

    constructor(s: Services, name = "wrapped") {
      super({ ...base(s, name), model: 0 });
      observable(this, { n: 1 });
    }
  }

  class Doubling extends ForwardingComponentVM<number> {
    constructor(
      wrapped: ComponentVMOf<number>,
      readonly log: string[],
    ) {
      super(wrapped);
      computed(this, "doubled");
    }

    get doubled(): number {
      this.log.push("doubled");
      return (this._wrapped as Wrapped).n * 2;
    }
  }

  it("R3.8 a computed registered on a forwarding decorator announces through the wrapped view-model as sender", () => {
    const s = services();
    const wrapped = new Wrapped(s);
    const log: string[] = [];
    const decorator = new Doubling(wrapped, log);
    const senders: unknown[] = [];
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "doubled") senders.push(message.sender);
    });
    decorator.construct();
    expect(log).toEqual(["doubled"]);
    wrapped.n = 5;
    expect(senders).toEqual([wrapped]);
    expect(decorator.doubled).toBe(10);
    decorator.dispose();
    wrapped.n = 6;
    expect(senders).toEqual([wrapped]);
    expect(stateOf(decorator).disposing).toBe(true);
  });

  it("R4.2 (b), R3.8 the first propertyChanged subscription through a forwarding decorator activates the wrapped view-model and the decorator", () => {
    const s = services();
    const wrapped = new Wrapped(s);
    const log: string[] = [];
    const decorator = new Doubling(wrapped, log);
    const rec = new Recorder(s.hub);
    wrapped.n = 2;
    expect(rec.hubNames()).toEqual(["wrapped.n"]);
    decorator.propertyChanged.subscribe(() => undefined);
    expect(log).toEqual(["doubled"]);
    expect(isActivated(wrapped)).toBe(true);
    wrapped.n = 3;
    expect(rec.hubNames()).toEqual(["wrapped.n", "wrapped.doubled"]);
  });

  type Trigger = (wrapped: Wrapped, decorator: Doubling, s: Services) => void;
  /** Each trigger, and whether the identity is Constructed (else only activated) when the decorator is made. */
  const triggers: readonly (readonly [string, boolean, Trigger])[] = [
    ["a construct", false, (wrapped) => {
      wrapped.construct();
    }],
    ["a construct of the Constructed identity", true, (wrapped) => {
      wrapped.construct();
    }],
    ["a construct through the decorator", false, (_wrapped, decorator) => {
      decorator.construct();
    }],
    ["a reconstruct", true, (wrapped) => {
      wrapped.reconstruct();
    }],
    ["a propertyChanged subscription", true, (wrapped) => {
      wrapped.propertyChanged.subscribe(() => undefined);
    }],
    ["activate(identity)", false, (wrapped) => {
      activate(wrapped);
    }],
    ["activate(decorator)", false, (_wrapped, decorator) => {
      activate(decorator);
    }],
    ["an add to an activated container", false, (wrapped, _decorator, s) => {
      const container = new CompositeVM<ComponentVMBase>(base(s, "box"));
      activate(container);
      container.add(wrapped);
    }],
    ["the first activation of a container that holds the activated identity", true, (wrapped, _decorator, s) => {
      const container = new GroupVM<ComponentVMBase>(base(s, "box"));
      container.add(wrapped);
      activate(container);
    }],
  ];

  it.each(triggers)(
    "R3.8, R4.5 a decorator made after its identity was activated is activated at the identity's next trigger: %s, never in its constructor",
    (_name, constructed, trigger) => {
      const s = services();
      const wrapped = new Wrapped(s);
      if (constructed) wrapped.construct();
      else activate(wrapped);
      const log: string[] = [];
      const decorator = new Doubling(wrapped, log);
      expect(log).toEqual([]);
      expect(isActivated(decorator)).toBe(false);
      trigger(wrapped, decorator, s);
      expect(log).toEqual(["doubled"]);
      expect(isActivated(decorator)).toBe(true);
      const rec = new Recorder(s.hub);
      wrapped.n = 4;
      expect(rec.hubNames()).toEqual(["wrapped.n", "wrapped.doubled"]);
    },
  );

  it("R3.8, R4.5 a background construct of the identity activates a late decorator in its hook", () => {
    const s = services();
    const background = new DeferredScheduler();
    const dispatcher = new RxDispatcher(s.dispatcher.foreground, background as unknown as SchedulerLike);
    class BackgroundWrapped extends ComponentVMOf<number> {
      declare n: number;
      constructor() {
        super({ name: "wrapped", hub: s.hub, dispatcher, model: 0, background: true });
        observable(this, { n: 1 });
      }
    }
    const wrapped = new BackgroundWrapped();
    activate(wrapped);
    const log: string[] = [];
    const decorator = new Doubling(wrapped, log);
    wrapped.construct();
    expect(log).toEqual([]);
    background.runAll();
    expect(log).toEqual(["doubled"]);
    expect(isActivated(decorator)).toBe(true);
  });

  it("R3.4, R4.3, R3.8 a decorator follows the disposal of its identity: from the identity's dispose() it registers nothing and is not activated", () => {
    const s = services();
    class Watching extends ForwardingCompositeVM<ComponentVMBase> {
      constructor(
        holder: CompositeVM<ComponentVMBase>,
        readonly log: string[],
      ) {
        super(holder);
        computed(this, "size");
      }
      get size(): number {
        this.log.push("size");
        return this.count;
      }
    }
    const holder = new CompositeVM<ComponentVMBase>(base(s, "holder"));
    activate(holder);
    const log: string[] = [];
    const pending = new Watching(holder, log);
    let late: Watching | null = null;
    class Hook extends ComponentVM {
      protected override _onDispose(): void {
        // The holder's disposal started; it has not published Disposed.
        activate(holder);
        late = new Watching(holder, log);
      }
    }
    holder.add(new Hook(base(s, "hook")));
    holder.dispose();
    expect(log).toEqual([]);
    expect(isActivated(pending)).toBe(false);
    expect(late).not.toBeNull();
    expect(Object.getOwnPropertyDescriptor(late!, "size")).toBeUndefined();
  });

  it("R3.12, R3.8 a decorator whose activation fails stays pending: each trigger of its identity raises the error again, and a construct of the Constructed identity does not fail", () => {
    const s = services();
    const wrapped = new Wrapped(s);
    wrapped.construct();
    class Shadowing extends Doubling {
      constructor() {
        super(wrapped, []);
        Object.defineProperty(this, "doubled", { value: 0, writable: true, enumerable: true, configurable: true });
      }
    }
    const decorator = new Shadowing();
    const message = "Shadowing(wrapped): 'doubled' is shadowed by a class field; declare it with 'declare'";
    expect(() => {
      activate(wrapped);
    }).toThrow(message);
    expect(() => {
      activate(decorator);
    }).toThrow(message);
    const errors: unknown[] = [];
    wrapped.propertyChanged.subscribe({ error: (error: unknown) => errors.push(error) });
    expect((errors[0] as Error | undefined)?.message).toBe(message);
    expect(() => {
      wrapped.construct();
    }).not.toThrow();
    expect(wrapped.status).toBe(ConstructionStatus.Constructed);
    expect(isActivated(decorator)).toBe(false);
  });

  it("R3.8 the weak list of decorators drops the released ones", () => {
    const s = services();
    const wrapped = new Wrapped(s);
    const state = stateOf(wrapped);
    const first = new Doubling(wrapped, []);
    expect(state.decorators.map((ref) => ref.deref())).toEqual([first]);
    // A released decorator: its reference no longer resolves. The next join drops it.
    state.decorators[0]!.deref = () => undefined;
    const second = new Doubling(wrapped, []);
    expect(state.decorators.map((ref) => ref.deref())).toEqual([second]);
    state.decorators[0]!.deref = () => undefined;
    expect(state.takeDecorators()).toEqual([]);
    expect(state.decorators).toEqual([]);
  });
});
