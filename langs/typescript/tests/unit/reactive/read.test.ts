// `read(source, name)` and announcement nodes (R15.3, R15.4, proposal §6 question 1), with native tracking on (proposal
// §7.1) unless a test turns it off. Ported from the prototype: interop L27 to L140 (without the `explain` assertion,
// which is diagnostics), fix-r1 L182 and fix-r2 L299.
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { beforeEach, describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import {
  AggregateVM1,
  AsyncRelayCommand,
  AsyncResourceVM,
  ChangeSet,
  ChoiceState,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  DerivedProperty,
  DiscriminatorVM,
  ExpandableState,
  FilteredCompositeVM,
  FormVM,
  ForwardingComponentVM,
  GroupVM,
  HierarchicalVM,
  KeyedServicedObservableCollection,
  MessageHub,
  ModalVM,
  ObservableDictionary,
  ObservableList,
  PagedComposition,
  PropertyChangedMessage,
  ReadonlyComponentVMOf,
  SearchableState,
  SelectionSet,
  ServicedObservableCollection,
  TokenPagedComposition,
  TreeSelection,
} from "../../../src/index.js";
import { ConfirmationVM, Notification, NotificationHub, NotificationType } from "../../../src/notifications/index.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError, ReactiveWriteError } from "../../../src/reactive/errors.js";
import type { DerivedNode } from "../../../src/reactive/graph.js";
import { change, computed, invalidate, observable } from "../../../src/reactive/helpers.js";
import { nodeNamesForTests, setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { announcements } from "../../../src/reactive/nativeSwitch.js";
import { read } from "../../../src/reactive/read.js";
import { FakeScheduler } from "../notifications/fakeScheduler.js";
import { tick } from "./support.js";
import {
  base,
  captureReports,
  Recorder,
  type Services,
  services,
  Source,
  useNativeTracking,
  Watch,
  watch,
} from "./vmSupport.js";

useNativeTracking();

/** A view-model that notifies `count` by hand. */
class Legacy extends ComponentVM {
  #count = 0;

  get count(): number {
    return this.#count;
  }
  /** Changes `count` and sends it through the helper. */
  bump(): void {
    this.#count += 1;
    this._notifyPropertyChanged("count");
  }
  /** Changes `count` and raises it on the VM-local surface only. */
  bumpLocally(): void {
    this.#count += 1;
    this._raisePropertyChanged("count");
  }
}

/** A computed over twice the hand-notified `count` of `legacy`. */
function doubled(s: Services, legacy: Legacy): { vm: Watch; announced: unknown[] } {
  return watch(s, () => read(legacy, "count") * 2, "reactive");
}

/** The kinds of the nodes that the computed of `vm` read last, after its own invalidation node. */
function sourceKinds(vm: Watch): string[] {
  const node = viewModels().stateOf(vm)?.entries.get("value")?.node as DerivedNode;
  return node.sources.slice(1).map((source) => `${source.kind} ${source.name}`);
}

interface Doc {
  readonly title: string;
}

class DocVM extends ComponentVMOf<Doc> {
  constructor(s: Services) {
    super({ ...base(s, "doc"), model: { title: "draft" }, modeledHinter: (m) => m.title });
    computed(this, "upper", "ready");
  }
  get upper(): string {
    return this.model.title.toUpperCase();
  }
  get ready(): boolean {
    return this.isConstructed;
  }
}

describe("the library's own messages come before their dependents' messages (R15.2)", () => {
  it("R15.2 interop L27 a model assignment announces model and modeledHint, then the dependents", () => {
    const s = services();
    const doc = new DocVM(s);
    activate(doc);
    const rec = new Recorder(s.hub);

    doc.model = { title: "final" };
    expect(rec.hubNames()).toEqual(["doc.model", "doc.modeledHint", "doc.upper"]);
    expect(doc.upper).toBe("FINAL");
  });

  it("R15.2 interop L38 a status transition publishes its status message before a dependent computed", () => {
    const s = services();
    const doc = new DocVM(s);
    activate(doc);
    const rec = new Recorder(s.hub, { status: true });

    doc.construct();
    expect(rec.take()).toEqual(["status:doc.Constructing", "status:doc.Constructed", "hub:doc.ready"]);
  });
});

describe("read() follows a view-model that notifies by hand (R15.3, R15.4)", () => {
  it("R15.4 interop L60 a computed follows a hand-notifying view-model through read()", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const reactive = doubled(s, legacy);
    const rec = new Recorder(s.hub);

    legacy.bump();
    expect(rec.hubNames()).toEqual(["legacy.count", "reactive.value"]);
    expect(reactive.vm.value).toBe(2);
  });

  it("R15.4 interop L80 once the source registers the name, the same call tracks the node", () => {
    const s = services();
    class Migrated extends ComponentVM {
      declare count: number;
      constructor() {
        super(base(s, "migrated"));
        observable(this, { count: 0 });
      }
    }
    const migrated = new Migrated();
    const reactive = watch(s, () => read(migrated, "count") * 2, "reactive");
    expect(sourceKinds(reactive.vm)).toEqual(["state count"]);
    const rec = new Recorder(s.hub);

    migrated.count = 4;
    expect(rec.hubNames()).toEqual(["migrated.count", "reactive.value"]);
  });

  it("R15.3 interop L110 follows the nodes of the library's helpers, and rejects a plain object", async () => {
    const s = services();
    const expansion = new ExpandableState(false);
    const command = AsyncRelayCommand.builder()
      .task(async () => {
        await tick();
      })
      .build();
    watch(s, () => read(expansion, "isExpanded"), "open");
    watch(s, () => read(command, "isExecuting"), "busy");
    const rec = new Recorder(s.hub);

    expansion.expand();
    const running = command.executeAsync();
    expect(rec.hubNames()).toEqual(["open.value", "busy.value"]);
    await running;
    expect(rec.hubNames()).toEqual(["busy.value"]);
    expect(() => read({ topic: "t1" }, "topic")).toThrow(/not a VMx object/);
  });

  it("R15.1 fix-r1 L182 read(container, 'count') follows collectionChanged", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const summary = watch(s, () => `${String(read(list, "count"))} rows`);

    list.add(new ComponentVM(base(s, "row")));
    expect(summary.announced).toEqual(["1 rows"]);
  });

  it("R15.2 fix-r2 L299 a hub observer and a local observer of a hand-notifying view-model read a computed over it fresh", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const seen: string[] = [];
    let reactive: Watch | undefined;
    s.hub.messages.subscribe((message) => {
      if (message.sender === legacy) seen.push(`hub ${String(reactive?.value)}`);
    });
    legacy.propertyChanged.subscribe(() => seen.push(`local ${String(reactive?.value)}`));
    reactive = doubled(s, legacy).vm;

    legacy.bump();
    legacy.bumpLocally();
    expect(seen).toEqual(["hub 2", "local 2", "local 4"]);
  });

  it("R15.3 each emission of the name bumps the node once, and another name does not", () => {
    const s = services();
    class Pair extends Legacy {
      other(): void {
        this._notifyPropertyChanged("other");
      }
    }
    const legacy = new Pair(base(s, "legacy"));
    const reactive = doubled(s, legacy);
    const evaluations = reactive.vm.evaluations;

    legacy.bump();
    legacy.bumpLocally();
    expect(reactive.announced).toEqual([2, 4]);
    legacy.other();
    expect(reactive.vm.evaluations - evaluations).toBe(2);
  });

  it("R15.3 question 1: a dependency taken before the source registers the name follows the graph's announcement of it", () => {
    const s = services();
    class Later extends ComponentVM {
      declare count: number;
      register(): void {
        observable(this, { count: 1 });
      }
    }
    const later = new Later(base(s, "later"));
    const reactive = watch(s, () => read(later, "count"), "reactive");
    expect(sourceKinds(reactive.vm)).toEqual(["announcement count"]);
    const seen: unknown[] = [];
    s.hub.messages.subscribe((message) => {
      if (message.sender === later) seen.push(reactive.vm.value);
    });

    later.register();
    later.count = 2;
    expect(reactive.announced).toEqual([2]);
    expect(seen).toEqual([2]);
    expect(sourceKinds(reactive.vm)).toEqual(["state count"]);
    later.count = 3;
    expect(reactive.announced).toEqual([2, 3]);
  });

  it("R15.3 question 1: the registration on the view-model itself evaluates no reader, also not one through a decorator", () => {
    const s = services();
    class Later extends ComponentVMOf<number> {
      declare count: number;
      register(): void {
        observable(this, { count: 1 });
      }
    }
    const later = new Later({ ...base(s, "later"), model: 0 });
    class Decorator extends ForwardingComponentVM<number> {
      get count(): number {
        return later.count;
      }
    }
    const decorator = new Decorator(later);
    const reader = watch(s, () => read(decorator, "count"));

    later.register();
    expect(reader.vm.evaluations).toBe(1);
    later.count = 2;
    expect(reader.announced).toEqual([2]);
  });

  it("R15.3 question 1, R9.8 the graph's announcement that a flush delivers inside an evaluation still reaches the node", async () => {
    const errors = captureRxUnhandledErrors();
    const s = services();
    class Later extends ComponentVM {
      declare count: number;
      register(): void {
        observable(this, { count: 1 });
      }
      ping(): void {
        this._notifyPropertyChanged("ping");
      }
    }
    const later = new Later(base(s, "later"));
    const reactive = watch(s, () => read(later, "count"), "reactive");
    later.register();
    // A hub observer writes during a drain, so the announcement waits, and then evaluates a getter that sends for `later`.
    const trigger = new Later(base(s, "trigger"));
    trigger.register();
    const pinging = watch(s, () => {
      later.ping();
      return 0;
    }, "pinging");
    s.hub.messages.subscribe((message) => {
      if (message.sender !== trigger) return;
      later.count = 2;
      invalidate(pinging.vm, "value");
      void pinging.vm.value;
    });

    trigger.count = 2;
    expect(reactive.vm.value).toBe(2);
    expect(reactive.announced).toEqual([2]);
    await tick();
    expect(errors.every((error) => error instanceof ReactiveWriteError)).toBe(true);
  });

  it("R15.3 read() activates nothing, makes no node outside a frame, and returns the value", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    legacy.bump();

    expect(read(legacy, "count")).toBe(1);
    expect(nodeNamesForTests(legacy)).toEqual([]);
    doubled(s, legacy);
    expect(nodeNamesForTests(legacy)).toEqual(["count"]);
    expect(viewModels().isActivated(legacy)).toBe(false);
  });

  it("R3.10, R15.3 read() calls the getter of a registered computed that is not activated once", () => {
    const s = services();
    let calls = 0;
    class Sleeping extends ComponentVM {
      constructor() {
        super(base(s, "sleeping"));
        computed(this, "total");
      }
      get total(): number {
        calls += 1;
        return 1;
      }
    }
    const sleeping = new Sleeping();

    expect(watch(s, () => read(sleeping, "total")).vm.evaluations).toBe(1);
    expect(calls).toBe(1);
  });

  it("R16.1 the name is followed also when its getter throws", () => {
    const s = services();
    class Failing extends Legacy {
      override get count(): number {
        const value = super.count;
        if (value === 0) throw new Error("no count yet");
        return value;
      }
    }
    const legacy = new Failing(base(s, "legacy"));
    const reactive = doubled(s, legacy);
    expect(() => reactive.vm.value).toThrow("no count yet");

    legacy.bump();
    expect(reactive.announced).toEqual([2]);
  });

  it("R16.7 a helper call inside an evaluation bumps no announcement node and is reported, so a getter that notifies runs once", async () => {
    captureReports();
    const errors = captureRxUnhandledErrors();
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const reactive = watch(s, () => {
      const count = read(legacy, "count");
      legacy.bumpLocally();
      return count;
    });

    expect(reactive.vm.evaluations).toBe(1);
    expect(reactive.vm.value).toBe(0);
    expect(reactive.vm.evaluations).toBe(1);
    await tick();
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(ReactiveWriteError);
  });

  it("R15.3 an override of a native getter that announces by hand is followed through its native node", () => {
    const s = services();
    class Custom extends ComponentVM {
      #flag = false;
      override get isCurrent(): boolean {
        return this.#flag;
      }
      flip(): void {
        this.#flag = !this.#flag;
        this._notifyPropertyChanged("isCurrent");
      }
    }
    const vm = new Custom(base(s, "custom"));
    const current = watch(s, () => read(vm, "isCurrent"));
    expect(sourceKinds(current.vm)).toEqual(["native isCurrent"]);

    vm.flip();
    expect(current.announced).toEqual([true]);
  });
});

/** A wrapped view-model whose `label` is a plain property that it sends by hand. */
class HandInner extends ComponentVMOf<number> {
  label = "inner";

  constructor(s: Services) {
    super({ ...base(s, "inner"), model: 0 });
  }
  rename(label: string): void {
    this.label = label;
    this._notifyPropertyChanged("label");
  }
}

/** A wrapped view-model that registers `label`. */
class RegisteredInner extends ComponentVMOf<number> {
  declare label: string;

  constructor(s: Services) {
    super({ ...base(s, "inner"), model: 0 });
    observable(this, { label: "inner" });
  }
  rename(label: string): void {
    this.label = label;
  }
}

const INNERS: readonly (readonly [string, new (s: Services) => HandInner | RegisteredInner])[] = [
  ["the wrapped view-model sends it by hand", HandInner],
  ["the wrapped view-model registers it", RegisteredInner],
];

/** A decorator that overrides `label` with a plain field of its own, which it sends by hand. */
class Labelled extends ForwardingComponentVM<number> {
  text = "plain";

  get label(): string {
    return this.text;
  }
  rename(text: string): void {
    this.text = text;
    this._notifyPropertyChanged("label");
  }
  /** Changes `label` and raises it on the VM-local surface only. */
  renameLocally(text: string): void {
    this.text = text;
    this._raisePropertyChanged("label");
  }
}

/** A decorator that registers `label` when it is made. */
class RegisteredLabel extends ForwardingComponentVM<number> {
  declare label: string;

  constructor(inner: ComponentVMOf<number>) {
    super(inner);
    observable(this, { label: "registered" });
  }
}

/** A decorator that can register a state `count` and a computed `total` over a plain field late. */
class Late extends ForwardingComponentVM<number> {
  declare count: number;
  factor = 2;

  get total(): number {
    return this.factor;
  }
  registerCount(): void {
    observable(this, { count: 1 });
  }
  registerTotal(): void {
    computed(this, "total");
  }
}

/** `reader`, activated: without an observer on the hub, only what it reads refers to it. */
function activated(reader: Watch): Watch {
  activate(reader);
  return reader;
}

/** Collects every object that nothing refers to any more. */
async function collectGarbage(): Promise<void> {
  await tick(); // a WeakRef holds its target until the job that made it ends
  setFlagsFromString("--expose-gc");
  (runInNewContext("gc") as () => void)();
}

// Several readers below return an array: it is a new value at each evaluation, so an evaluation without a cause is
// announced, and a change that reached the reader twice is announced twice.
describe.each([true, false])("read() through a forwarding decorator (R15.3, R3.8; native tracking %s)", (on) => {
  beforeEach(() => {
    setNativeTrackingForTests(on);
  });

  it("R3.8 it follows a registered, a native and an announced name of the wrapped view-model, and one of the decorator", () => {
    const s = services();
    class Wrapped extends ComponentVMOf<number> {
      declare registered: number;
      #hand = 0;
      constructor() {
        super({ ...base(s, "wrapped"), model: 0 });
        observable(this, { registered: 0 });
      }
      get hand(): number {
        return this.#hand;
      }
      set hand(value: number) {
        this.#hand = value;
        this._notifyPropertyChanged("hand");
      }
    }
    const inner = new Wrapped();
    class Decorator extends ForwardingComponentVM<number> {
      declare extra: number;
      /** A copy that the decorator keeps: its getter does not read the accessor of the view-model. */
      copy = 0;
      constructor() {
        super(inner);
        observable(this, { extra: 0 });
      }
      get registered(): number {
        return this.copy;
      }
      get hand(): number {
        return inner.hand;
      }
    }
    const decorator = new Decorator();
    const registered = watch(s, () => read(decorator, "registered"), "registered");
    const model = watch(s, () => read(decorator, "model"), "model");
    const hand = watch(s, () => read(decorator, "hand"), "hand");
    const extra = watch(s, () => read(decorator, "extra"), "extra");

    decorator.copy = 1;
    inner.registered = 1;
    inner.model = 2;
    inner.hand = 3;
    decorator.extra = 4;
    // With the switch off, a native name is followed through no node.
    expect([registered.announced, model.announced, hand.announced, extra.announced]).toEqual([[1], on ? [2] : [], [3], [4]]);
    expect(nodeNamesForTests(inner)).toEqual(on ? ["model", "hand"] : ["hand"]);
    expect(nodeNamesForTests(decorator)).toEqual(["registered", "model", "hand"]);
  });

  it("R15.3 other decorators that register the name announce nothing to a reader", () => {
    const s = services();
    const inner = new HandInner(s);
    const decorator = new Labelled(inner);
    const reader = watch(s, () => [read(decorator, "label")]);

    for (let i = 0; i < 100; i += 1) new RegisteredLabel(inner);
    expect(reader.announced).toEqual([]);
    expect(reader.vm.evaluations).toBe(1);
  });

  it("R15.3 an observer of a reader that makes a decorator which registers the name runs once per change", () => {
    const s = services();
    const inner = new HandInner(s);
    const decorator = new Labelled(inner);
    const source = new Source(s);
    const reader = watch(s, () => [read(decorator, "label"), source.n]);
    let made = 0;
    reader.vm.propertyChanged.subscribe(() => {
      if (made === 20) return; // the cap ends the program when the observer would run without end
      made += 1;
      new RegisteredLabel(inner);
    });

    source.n = 2;
    expect(made).toBe(1);
  });

  it.each(INNERS)("R15.3 a name that a decorator overrides and sends by hand is followed: %s", (_, Inner) => {
    const s = services();
    const decorator = new Labelled(new Inner(s));
    const reader = watch(s, () => [read(decorator, "label")]);

    decorator.rename("mine");
    decorator.renameLocally("mine too");
    expect(reader.announced).toEqual([["mine"], ["mine too"]]);
  });

  it("R15.3 a native name that a decorator overrides and sends by hand is followed", () => {
    const s = services();
    class Suffixed extends ForwardingComponentVM<number> {
      #suffix = "a";
      override get modeledHint(): string {
        return this.#suffix;
      }
      rename(suffix: string): void {
        this.#suffix = suffix;
        this._notifyPropertyChanged("modeledHint");
      }
    }
    const decorator = new Suffixed(new HandInner(s));
    const reader = watch(s, () => [read(decorator, "modeledHint")]);

    decorator.rename("b");
    expect(reader.announced).toEqual([["b"]]);
  });

  it("R15.3 what a decorator sends reaches no reader of the wrapped view-model or of another decorator", () => {
    const s = services();
    const inner = new HandInner(s);
    const decorator = new Labelled(inner);
    const sibling = new Labelled(inner);
    const direct = watch(s, () => read(inner, "label"), "direct");
    const readers = [
      direct.vm,
      watch(s, () => read(decorator, "label"), "own").vm,
      watch(s, () => read(sibling, "label"), "other").vm,
    ];
    const evaluations = (): number[] => readers.map((reader) => reader.evaluations);

    decorator.rename("mine");
    expect(evaluations()).toEqual([1, 2, 1]);
    // A decorator can pass the property on, so a change of the wrapped view-model reaches the readers of each one.
    inner.rename("changed");
    expect(evaluations()).toEqual([2, 3, 2]);
    // What an observer of the decorator's send makes the view-model send is the view-model's own.
    let once = true;
    inner.propertyChanged.subscribe((name) => {
      if (name !== "label" || !once) return;
      once = false;
      inner.rename("changed again");
    });
    decorator.rename("mine again");
    expect(direct.announced).toEqual(["changed", "changed again"]);
  });

  it("R15.3 a wrapped view-model that sends more in its own helper sends that for itself", () => {
    const s = services();
    const peer = new HandInner(s);
    class Overriding extends HandInner {
      size = 0;
      protected override _notifyPropertyChanged(name: string): void {
        this.size += 1;
        super._notifyPropertyChanged("size");
        peer.rename(`peer ${String(this.size)}`);
        super._notifyPropertyChanged(name);
      }
    }
    const inner = new Overriding(s);
    const decorator = new Labelled(inner);
    const own = watch(s, () => read(decorator, "label"), "own");
    const size = watch(s, () => read(inner, "size"), "size");
    const other = watch(s, () => read(peer, "label"), "other");

    decorator.rename("mine");
    expect([own.announced, size.announced, other.announced]).toEqual([["mine"], [1], ["peer 1"]]);
  });

  it("R15.3 a decorator's send that the wrapped view-model drops leaves its next send its own", () => {
    const s = services();
    class Dropping extends HandInner {
      dropped = false;
      protected override _notifyPropertyChanged(name: string): void {
        if (!this.dropped) super._notifyPropertyChanged(name);
      }
    }
    const inner = new Dropping(s);
    const decorator = new Labelled(inner);
    const label = watch(s, () => read(inner, "label"));

    inner.dropped = true;
    decorator.rename("mine");
    inner.dropped = false;
    inner.rename("changed");
    expect(label.announced).toEqual(["changed"]);
  });

  it("R3.8, R9.8 the announcements of a decorator keep their order", () => {
    const s = services();
    class Two extends ForwardingComponentVM<number> {
      declare first: number;
      declare second: number;
      constructor() {
        super(new HandInner(s));
        observable(this, { first: 0, second: 0 });
      }
    }
    const decorator = new Two();
    watch(s, () => read(new Labelled(decorator), "label")); // installs the announcement nodes with the switch off
    const rec = new Recorder(s.hub);

    change(decorator, () => {
      decorator.first = 1;
      decorator.second = 1;
    });
    expect(rec.hubNames()).toEqual(["inner.first", "inner.second"]);
  });

  it.each(INNERS)("R15.3 each of two stacked decorators and the view-model below them is followed, each change once: %s", (_, Inner) => {
    const s = services();
    const inner = new Inner(s);
    const middle = new Labelled(inner);
    const outer = new Labelled(middle);
    const top = watch(s, () => [read(outer, "label")], "top");
    const below = watch(s, () => [read(middle, "label")], "below");

    outer.rename("outer");
    expect([top.announced.length, below.announced.length]).toEqual([1, 0]);
    middle.rename("middle");
    expect([top.announced.length, below.announced.length]).toEqual([2, 1]);
    inner.rename("changed");
    expect([top.announced.length, below.announced.length]).toEqual([3, 2]);
  });

  it("R15.3 a decorator below that registered the name is followed through its own node: a change is announced once", () => {
    const s = services();
    const middle = new RegisteredLabel(new HandInner(s));
    const outer = new Labelled(middle);
    const reader = watch(s, () => [read(outer, "label")]);

    middle.label = "changed";
    expect(reader.announced).toHaveLength(1);
    outer.rename("outer");
    expect(reader.announced).toHaveLength(2);
    expect(nodeNamesForTests(middle)).toEqual([]);
  });

  it("R15.3 question 1: a reader follows a later registration of the name, at the decorator or below it, and each change", () => {
    const s = services();
    const inner = new HandInner(s);
    const [late, sibling] = [new Late(inner), new Late(inner)];
    class Outer extends ForwardingComponentVM<number> {
      get count(): number {
        return late.count;
      }
    }
    const outer = new Outer(late);
    const reader = watch(s, () => [read(late, "count")], "reader");
    const nested = watch(s, () => [read(outer, "count")], "nested");
    const other = watch(s, () => [read(sibling, "count")], "other");

    late.registerCount();
    expect([reader.announced, nested.announced]).toEqual([[[1]], [[1]]]);
    late.count = 2;
    expect([reader.announced, nested.announced]).toEqual([[[1], [2]], [[1], [2]]]);
    expect(other.vm.evaluations).toBe(1);
  });

  it("R15.3 question 1: a reader follows a later registration also when the wrapped view-model registered the name first", () => {
    const s = services();
    class Inner extends ComponentVMOf<number> {
      declare count: number;
      declare total: number;
      constructor() {
        super({ ...base(s, "inner"), model: 0 });
        observable(this, { count: 10, total: 1 });
      }
    }
    const inner = new Inner();
    const late = new Late(inner);
    const count = watch(s, () => read(late, "count"), "count");
    const total = watch(s, () => read(late, "total"), "total");

    late.registerCount();
    late.count = 2;
    inner.count = 11;
    expect(count.vm.value).toBe(2);
    expect(count.announced.at(-1)).toBe(2);
    late.registerTotal();
    late.factor = 4;
    invalidate(late, "total"); // not activated yet
    expect(total.announced).toEqual([4]);
    activate(late);
    late.factor = 5;
    invalidate(late, "total");
    expect(total.announced).toEqual([4, 5]);
  });

  it("R15.3 question 1: a reader follows a later registration also when the name is native on the wrapped view-model", () => {
    const s = services();
    const inner = new CompositeVM<ComponentVM>(base(s, "inner"));
    const late = new Late(inner as unknown as ComponentVMOf<number>);
    const count = watch(s, () => read(late, "count"), "count");

    late.registerCount();
    late.count = 2;
    expect(count.announced).toEqual([1, 2]);
  });

  it("R3.13, R9.6 a registration stands when the drain that it starts fails, and the failure is reported", async () => {
    setReactiveDevelopmentDiagnostics(true);
    const errors = captureRxUnhandledErrors();
    const s = services();
    const late = new Late(new HandInner(s));
    const reader = watch(s, () => read(late, "count"));
    const loop = new Source(s, "loop");
    let looping = true;
    s.hub.messages.subscribe((message) => {
      if (looping && (message.sender === reader.vm || message.sender === loop)) loop.n += 1;
    });

    late.registerCount();
    looping = false;
    late.count = 2;
    expect(reader.announced.at(-1)).toBe(2);
    await tick();
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(ReactiveOverflowError);
  });

  it.each([false, true])("R15.3 a decorator's computed over the property of the same name below it does not follow itself (another decorator between: %s)", (between) => {
    setReactiveDevelopmentDiagnostics(true);
    const s = services();
    class Rows extends ComponentVMOf<number> {
      rows: readonly number[] = [];
      add(row: number): void {
        this.rows = [...this.rows, row];
        this._notifyPropertyChanged("rows");
      }
    }
    const inner = new Rows({ ...base(s, "rows"), model: 0 });
    class Plain extends ForwardingComponentVM<number> {
      get rows(): readonly number[] {
        return inner.rows;
      }
    }
    const below = between ? new Plain(inner) : inner;
    let evaluations = 0;
    class Doubling extends ForwardingComponentVM<number> {
      constructor() {
        super(below);
        computed(this, "rows");
      }
      get rows(): readonly number[] {
        evaluations += 1;
        return read(below, "rows").map((row) => row * 2);
      }
    }
    const decorator = new Doubling();
    activate(decorator);
    evaluations = 0;

    inner.add(1);
    inner.add(2);
    expect(decorator.rows).toEqual([2, 4]);
    expect(evaluations).toBe(2);
  });

  it("R16.1 a computed below the decorator that fails does not fail the read of a name that the decorator overrides", () => {
    const s = services();
    class Failing extends ComponentVMOf<number> {
      text: string | null = null;
      constructor() {
        super({ ...base(s, "inner"), model: 0 });
        computed(this, "label");
      }
      get label(): string {
        if (this.text === null) throw new Error("no label yet");
        return this.text;
      }
    }
    const inner = new Failing();
    activate(inner);
    const decorator = new Labelled(inner);
    const reader = watch(s, () => [read(decorator, "label")]);
    expect(reader.vm.value).toEqual(["plain"]);

    inner.text = "inner";
    invalidate(inner, "label");
    expect(reader.announced).toHaveLength(1);
  });

  it("R16.7 a decorator's send inside an evaluation bumps no node and is reported, so a getter that sends runs once", async () => {
    const errors = captureRxUnhandledErrors();
    const s = services();
    const decorator = new Labelled(new HandInner(s));
    const reader = watch(s, () => {
      const label = read(decorator, "label");
      decorator.renameLocally(label);
      return label;
    });

    expect(reader.vm.evaluations).toBe(1);
    expect(reader.vm.value).toBe("plain");
    expect(reader.vm.evaluations).toBe(1);
    await tick();
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(ReactiveWriteError);
  });

  it("R15.3 a disposed view-model keeps no node of its decorators, and a read through one records nothing", async () => {
    const s = services();
    const inner = new HandInner(s);
    const decorator = new Labelled(inner);
    const reader = new WeakRef(activated(new Watch(s, () => read(decorator, "label"))));
    expect([nodeNamesForTests(decorator), nodeNamesForTests(inner)]).toEqual([["label"], ["label"]]);
    await collectGarbage();
    expect(reader.deref()).toBeDefined(); // a followed source refers to its readers

    inner.dispose();
    expect(nodeNamesForTests(decorator)).toBeNull();
    decorator.rename("mine");
    expect(sourceKinds(watch(s, () => read(decorator, "label")).vm)).toEqual([]);
    await collectGarbage();
    expect(reader.deref()).toBeUndefined();
    expect(decorator.label).toBe("mine");
  });

  it("R15.3, R17.2 a node keeps neither its decorator nor the wrapped view-model alive", async () => {
    const s = services();
    let source: Labelled | null = new Labelled(new HandInner(s));
    const refs = [new WeakRef<object>(source), new WeakRef<object>(source.wrappedBase)];
    const reader = watch(s, () => (source === null ? null : read(source, "label")));
    expect(sourceKinds(reader.vm)).toEqual(["announcement label", "announcement label"]);

    source = null; // the reader is not evaluated again, so it still depends on both nodes
    await collectGarbage();
    expect(refs.map((ref) => ref.deref())).toEqual([undefined, undefined]);
    expect(sourceKinds(reader.vm)).toEqual(["announcement label", "announcement label"]);
  });

  it("R15.3 20,000 short-lived decorators leave no nodes behind", async () => {
    const s = services();
    const inner = new HandInner(s);
    const refs: WeakRef<object>[] = [];
    const reader = watch(s, () => {
      const decorator = new Late(inner);
      refs.push(new WeakRef(decorator));
      return read(decorator, "factor");
    });

    for (let i = 1; i < 20_000; i += 1) invalidate(reader.vm, "value");
    expect(refs).toHaveLength(20_000);
    expect(nodeNamesForTests(inner)).toEqual(["factor"]);
    expect(sourceKinds(reader.vm)).toEqual(["announcement factor", "announcement factor"]);
    await collectGarbage();
    expect(refs.filter((ref) => ref.deref() !== undefined)).toEqual([]);
  });
});

describe("a decorator's own sends of a name that is native below it (R15.1, R15.3)", () => {
  /** A decorator that adds a suffix of its own to the native modeledHint, and sends it by hand. */
  class Suffixed extends ForwardingComponentVM<number> {
    #suffix = "";
    override get modeledHint(): string {
      return super.modeledHint + this.#suffix;
    }
    rename(suffix: string): void {
      this.#suffix = suffix;
      this._notifyPropertyChanged("modeledHint");
    }
  }

  function hinted(s: Services): ComponentVMOf<number> {
    return new ComponentVMOf<number>({ ...base(s, "inner"), model: 0, modeledHinter: String });
  }

  it("R15.3 a computed that reads the name directly and through read() is announced once per send", () => {
    const s = services();
    const decorator = new Suffixed(hinted(s));
    const both = watch(s, () => [decorator.modeledHint, read(decorator, "modeledHint")]);

    decorator.rename("a");
    decorator.rename("b");
    expect(both.announced).toEqual([["0a", "0a"], ["0b", "0b"]]);
    expect(both.vm.evaluations).toBe(3);
  });

  it("R15.2 a send that an observer of the wrapped view-model's assignment makes commits the name again", () => {
    const s = services();
    const inner = hinted(s);
    const decorator = new Suffixed(inner);
    const direct = watch(s, () => decorator.modeledHint);
    const seen: unknown[] = [];
    s.hub.messages.subscribe((message) => {
      if (!(message instanceof PropertyChangedMessage) || message.sender !== inner) return;
      seen.push(direct.vm.value);
      // The assignment committed model and modeledHint already, and has yet to send modeledHint.
      if (message.propertyName === "model") decorator.rename("a");
    });

    inner.model = 1;
    expect(seen).toEqual(["1", "1a", "1a"]);
    expect(direct.announced).toEqual(["1a"]);
  });

  it("R15.2 such a send leaves the commit of the assignment to the view-model's own send, which commits nothing more", () => {
    const s = services();
    const inner = hinted(s);
    const decorator = new Suffixed(inner);
    const direct = watch(s, () => decorator.modeledHint);
    const names: string[] = [];
    s.hub.messages.subscribe((message) => {
      if (!(message instanceof PropertyChangedMessage) || message.sender !== inner) return;
      names.push(message.propertyName);
      void direct.vm.value;
      if (message.propertyName === "model") decorator.rename("a");
    });

    inner.model = 1;
    expect(names).toEqual(["model", "modeledHint", "modeledHint"]);
    // The first one, one for the assignment and one for the decorator's send: none for the last message.
    expect(direct.vm.evaluations).toBe(3);
  });

  it.each<[string, (s: Services) => [below: ComponentVMOf<number>, name: "count" | "label", change: () => void]]>([
    ["a native name", (s) => {
      const rows = new CompositeVM<ComponentVM>(base(s, "rows"));
      return [rows as unknown as ComponentVMOf<number>, "count", () => rows.add(new ComponentVM(base(s, "row")))];
    }],
    ["a name that is sent by hand", (s) => {
      const inner = new HandInner(s);
      return [inner, "label", () => inner.rename("changed")];
    }],
  ])("R15.3 a decorator's computed over the property of the same name below it does not follow itself, also when the decorator sends it: %s", (_, make) => {
    captureReports();
    setReactiveDevelopmentDiagnostics(true);
    const s = services();
    const [below, name, change] = make(s);
    let evaluations = 0;
    /** Its value is a new array at each evaluation, so each evaluation is announced. */
    class Same extends ForwardingComponentVM<number> {
      constructor() {
        super(below);
        computed(this, name);
      }
      get count(): unknown {
        return this.#below();
      }
      get label(): unknown {
        return this.#below();
      }
      #below(): unknown {
        evaluations += 1;
        return [read(below as unknown as Record<string, unknown> & ComponentVM, name)];
      }
      send(): void {
        this._notifyPropertyChanged(name);
      }
    }
    const decorator = new Same();
    activate(decorator);
    evaluations = 0;

    change();
    void decorator[name]; // the announcement left the computed clean
    expect(evaluations).toBe(1);
    decorator.send();
    void decorator[name];
    // The send commits a native name below, so the computed over it evaluates once more, and its announcement ends there.
    expect(evaluations).toBe(name === "count" ? 2 : 1);
  });
});

describe("disposal (R15.3, R5.6)", () => {
  it("R15.3 a disposed view-model keeps no announcement node, and a read of it records nothing", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    legacy.bump();
    const reactive = doubled(s, legacy);
    expect(nodeNamesForTests(legacy)).toEqual(["count"]);

    legacy.dispose();
    expect(nodeNamesForTests(legacy)).toBeNull();
    legacy.bump();
    expect(reactive.announced).toEqual([]);
    invalidate(reactive.vm, "value");
    expect(reactive.vm.value).toBe(4); // the getter still answers
    expect(sourceKinds(reactive.vm)).toEqual([]);
  });

  it.each([true, false])("R5.6 a view-model that was disposed before anything read it gets no node (native tracking %s)", (on) => {
    setNativeTrackingForTests(on);
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    legacy.dispose();

    expect(sourceKinds(doubled(s, legacy).vm)).toEqual([]);
    expect(nodeNamesForTests(legacy) ?? []).toEqual([]);
  });

  it("R15.3 a view-model that a hub observer disposes inside a helper pair still releases its node", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const reactive = doubled(s, legacy);
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.sender === legacy) legacy.dispose();
    });

    legacy.bump();
    expect(reactive.announced).toEqual([2]);
    expect(nodeNamesForTests(legacy)).toBeNull();
  });

  it("R15.3, R17.2 the owner of an announcement node does not refer to the view-model", () => {
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const reactive = doubled(s, legacy);
    const node = (viewModels().stateOf(reactive.vm)?.entries.get("value")?.node as DerivedNode).sources[1];

    expect(node?.kind).toBe("announcement");
    expect(Object.values(node?.owner ?? {})).toEqual([false, "Legacy(legacy)", expect.any(Boolean)]);
  });
});

describe("the names that read() takes (R15.3)", () => {
  class Tree extends HierarchicalVM<string, Tree> {
    constructor(s: Services) {
      super({ ...base(s, "tree"), model: "root", childrenFactory: () => [] });
    }
  }

  it("R15.1 every native name of every class is read and its node is recorded; another name of a library object is a usage error", () => {
    const s = services();
    const hub = new NotificationHub();
    const item = new Notification(NotificationType.Confirmation, "message");
    hub.post(item);
    const list = new ObservableList<string>();
    const map = new ObservableDictionary<string, number, string>();
    map.set("a", 1, "a1");
    const vm = ["status", "isConstructed", "isCurrent"];
    const rows: readonly (readonly [source: object, names: readonly string[]])[] = [
      [new ComponentVM(base(s, "vm")), vm],
      [new ComponentVMOf({ ...base(s, "of"), model: 1 }), [...vm, "model", "modeledHint"]],
      [new ReadonlyComponentVMOf({ ...base(s, "readonly"), model: 1 }), [...vm, "model", "modeledHint"]],
      [new CompositeVM(base(s, "composite")), [...vm, "current", "count"]],
      [new GroupVM(base(s, "group")), [...vm, "count"]],
      [new Tree(s), [...vm, "children", "parent", "depth", "isRoot", "isLeaf", "isFirst", "isLast", "path"]],
      [new AggregateVM1({ ...base(s, "aggregate"), component1: () => new ComponentVM(base(s, "slot")) }), [...vm, "component1"]],
      [new AsyncResourceVM({ ...base(s, "resource"), loader: () => Promise.resolve(1) }), [...vm, "state"]],
      [new ExpandableState(), ["isExpanded"]],
      [new DiscriminatorVM("a"), ["activeKey", "modalDepth"]],
      [new FormVM({ initial: 1, persister: () => Promise.resolve() }), ["model", "snapshot", "isDirty", "errors", "isValid", "isApproving"]],
      [new SearchableState({ items: () => [], predicate: () => true }), ["searchTerm"]],
      [new PagedComposition(["a"], 1), ["pageSize", "currentPageIndex", "pageCount", "isPagingEnabled", "items", "count"]],
      [new TokenPagedComposition(() => Promise.resolve({ items: [], nextToken: null })), ["items", "currentToken", "hasMore"]],
      [new ServicedObservableCollection(), ["length"]],
      [new KeyedServicedObservableCollection({ keyOf: (value) => value }), ["length"]],
      [list, ["length"]],
      [map, ["size", "keys1", "keys2"]],
      [map.keys1, ["length"]],
      [new SelectionSet(), ["items", "count"]],
      [new ChangeSet(), ["count", "isEmpty"]],
      [new ChoiceState(["a", "b"]), ["current", "options"]],
      [AsyncRelayCommand.builder().build(), ["isExecuting"]],
      [new ConfirmationVM(item, hub, new FakeScheduler()), ["isResolved", "remainingMs", "opacity"]],
      [new FilteredCompositeVM(new CompositeVM(base(s, "source"))), ["visible", "visibleCount", "current"]],
      [new TreeSelection(new Tree(s)), ["current"]],
      [new ModalVM("cancelled"), ["isDismissed", "result"]],
    ];
    for (const [source, names] of rows) {
      for (const name of names) {
        const reader = watch(s, () => {
          const value = read(source as Record<string, unknown>, name);
          return Array.isArray(value) ? value.length : value;
        });
        const kinds = sourceKinds(reader.vm);
        expect(reader.vm.value, name).toBeDefined();
        // The getter of a key view returns the view, whose own reads are tracked.
        expect(kinds.length > 0 || name.startsWith("keys"), `${source.constructor.name}.${name}`).toBe(true);
        expect(kinds.every((kind) => kind.startsWith("native ")), `${source.constructor.name}.${name}`).toBe(true);
      }
      if (viewModels().isViewModel(source)) continue;
      expect(() => read(source as Record<string, unknown>, "unknown"), source.constructor.name).toThrow(/not a VMx object/);
    }
  });

  it("R15.1 the value of a derived property is a native name", () => {
    const s = services();
    const hub = new MessageHub();
    const property = new DerivedProperty<unknown>(hub.messages);
    const message = PropertyChangedMessage.create(property, "sender", "name");
    hub.send(message);
    const value = watch(s, () => read(property, "value"));
    expect(value.vm.value).toBe(message);
    expect(sourceKinds(value.vm)).toEqual(["native value"]);
  });
});

describe("with the switch off (proposal §7.1)", () => {
  it("R15.3 read() of a native name records nothing, and of a plain object still throws", () => {
    captureReports();
    setNativeTrackingForTests(false);
    const s = services();
    const vm = new ComponentVM(base(s, "vm"));
    const expansion = new ExpandableState();
    const status = watch(s, () => read(vm, "status"));
    const open = watch(s, () => read(expansion, "isExpanded"));

    expect(open.vm.value).toBe(false);
    expect([sourceKinds(status.vm), sourceKinds(open.vm)]).toEqual([[], []]);
    vm.construct();
    expansion.expand();
    expect([...status.announced, ...open.announced]).toEqual([]);
    expect(() => read({ topic: "t1" }, "topic")).toThrow(/not a VMx object/);
    expect(() => watch(s, () => read({ topic: "t1" }, "topic")).vm.value).toThrow(/not a VMx object/);
  });

  it("R15.3 an announcement node needs no switch: it follows a hand-notifying view-model, and it is released", () => {
    setNativeTrackingForTests(false);
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    legacy.bump();
    expect(announcements).toBeNull();
    const seen: unknown[] = [];
    let reactive: Watch | undefined;
    s.hub.messages.subscribe((message) => {
      if (message.sender === legacy) seen.push(reactive?.value);
    });
    const watched = doubled(s, legacy);
    reactive = watched.vm;

    legacy.bump();
    legacy.bumpLocally();
    expect(watched.announced).toEqual([4, 6]);
    expect(seen).toEqual([4]);
    legacy.dispose();
    expect(nodeNamesForTests(legacy)).toBeNull();
  });

  it("R16.7 with the switch off, a helper call of a followed name inside an evaluation also bumps nothing and is reported", async () => {
    setNativeTrackingForTests(false);
    const errors = captureRxUnhandledErrors();
    const s = services();
    const legacy = new Legacy(base(s, "legacy"));
    const reactive = watch(s, () => {
      const count = read(legacy, "count");
      legacy.bump();
      return count;
    });

    expect(reactive.vm.evaluations).toBe(1);
    await tick();
    expect(errors).toHaveLength(1);
    expect(errors[0]).toBeInstanceOf(ReactiveWriteError);
  });
});

describe("the bound owner of a drain that a hand-written notification starts (R19.11)", () => {
  it("R9.6, R19.11 the drain takes the development switch of the announcing view-model's hub", () => {
    setReactiveDevelopmentDiagnostics(null);
    const run = (developmentDiagnostics: boolean): unknown => {
      const s = { ...services(), hub: new MessageHub({ developmentDiagnostics }) };
      const legacy = new Legacy(base(s, "legacy"));
      class Loop extends ComponentVM {
        declare n: number;
        constructor() {
          super(base(s, "loop"));
          observable(this, { n: 0 });
        }
      }
      const loop = new Loop();
      doubled(s, legacy);
      let deliveries = 0;
      s.hub.messages.subscribe((message) => {
        deliveries += 1;
        if (message.sender !== legacy && deliveries < 12_000) loop.n += 1;
      });
      try {
        legacy.bump();
      } catch (error) {
        return error;
      }
      return undefined;
    };

    expect(run(true)).toBeInstanceOf(ReactiveOverflowError);
    expect(run(false)).toBeUndefined();
  });
});
