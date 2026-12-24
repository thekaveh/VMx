// Native nodes of the view-model classes (R15.1) and state first (R15.2, R16.7), with native tracking on (proposal
// §7.1). One test per row of the native-node table; the prototype tests OR1 to OR4 (attack-r2-ordering) and fix-r1 L182
// (container membership), ported; and the commits that the reviews of the Swift and Rust ports checked: commits
// deferred inside evaluation frames, container batches and the explicit republish.
import { describe, expect, it } from "vitest";
import {
  AggregateVM1,
  AggregateVM2,
  AggregateVM3,
  AggregateVM4,
  AggregateVM5,
  AggregateVM6,
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVM,
  type ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  ForwardingComponentVM,
  GroupVM,
  HierarchicalVM,
  KeyedCompositeVM,
  KeyedRetention,
  PropertyChangedMessage,
  ReadonlyComponentVMOf,
  reconcile,
} from "../../../src/index.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import { computed, observable } from "../../../src/reactive/helpers.js";
import { isNativeTrackingEnabled, setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { read as readProperty } from "../../../src/reactive/read.js";
import { base, hubLog, type Services, services, Source, useNativeTracking, watch } from "./vmSupport.js";

useNativeTracking();

function row(s: Services, name: string): ComponentVM {
  return new ComponentVM(base(s, name));
}

/** A constructed composite with one child per name. */
function constructedList(s: Services, ...names: string[]): CompositeVM<ComponentVM> {
  const list = new CompositeVM<ComponentVM>(base(s, "list"));
  for (const name of names) list.add(row(s, name));
  list.construct();
  return list;
}

class Node extends HierarchicalVM<string, Node> {
  constructor(s: Services, model: string, factory: (parent: Node) => Iterable<Node> = () => []) {
    super({ ...base(s, model), model, childrenFactory: factory });
  }
}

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
  /** Changes the suffix and raises the name on the VM-local surface only. */
  renameLocally(suffix: string): void {
    this.#suffix = suffix;
    this._raisePropertyChanged("modeledHint");
  }
}

/** A resource whose loads wait for `resolve`, which resolves the latest load. */
function resource(s: Services): { vm: AsyncResourceVM<string>; resolve: (value: string) => void } {
  const resolvers: ((value: string) => void)[] = [];
  const vm = new AsyncResourceVM<string>({
    ...base(s, "query"),
    loader: () =>
      new Promise<string>((resolve) => {
        resolvers.push(resolve);
      }),
  });
  return { vm, resolve: (value) => resolvers.pop()?.(value) };
}

describe("one native node per property of the table (R15.1)", () => {
  it("R15.1, R15.2 status and isConstructed: a status transition is one write, so a computed over status is announced once per transition", () => {
    const s = services();
    const vm = row(s, "vm");
    const status = watch(s, () => ConstructionStatus[vm.status], "status");
    const constructed = watch(s, () => vm.isConstructed, "constructed");

    vm.construct();
    expect(status.announced).toEqual(["Constructing", "Constructed"]);
    expect(constructed.announced).toEqual([true]);
    vm.destruct();
    expect(status.announced.splice(0)).toEqual(["Constructing", "Constructed", "Destructing", "Destructed"]);
    expect(constructed.announced.splice(0)).toEqual([true, false]);
    vm.dispose();
    expect(status.announced).toEqual(["Disposed"]);
    expect(constructed.announced).toEqual([]);
  });

  it("R15.2 a transition commits isConstructed only when it changes: its own local raise commits nothing more", () => {
    const s = services();
    const vm = row(s, "vm");
    const constructed = watch(s, () => vm.isConstructed, "constructed");
    const evaluations = constructed.vm.evaluations;

    vm.construct();
    // Constructing leaves isConstructed false; only Constructed changes it.
    expect(constructed.vm.evaluations - evaluations).toBe(1);
  });

  it("R15.1 isCurrent: a computed over a row's flag is announced once when the selection moves", () => {
    const s = services();
    const list = constructedList(s, "a", "b");
    const [a, b] = list.snapshot() as [ComponentVM, ComponentVM];
    const flags = watch(s, () => `${String(a.isCurrent)}/${String(b.isCurrent)}`);

    list.selectComponent(a);
    list.selectComponent(b);
    b.deselect();
    expect(flags.announced).toEqual(["true/false", "false/true", "false/false"]);
  });

  it("R15.1 model and modeledHint: a computed over each is announced once per assignment", () => {
    const s = services();
    const doc = new ComponentVMOf<{ title: string }>({
      ...base(s, "doc"),
      model: { title: "a" },
      modeledHinter: (model) => model.title.toUpperCase(),
    });
    const title = watch(s, () => doc.model.title, "title");
    const hint = watch(s, () => doc.modeledHint, "hint");

    doc.model = { title: "b" };
    doc.model = { title: "c" };
    expect(title.announced).toEqual(["b", "c"]);
    expect(hint.announced).toEqual(["B", "C"]);
  });

  it("R15.1 model: an explicit republish commits model and modeledHint, on both modeled classes", () => {
    const s = services();
    const doc = new ComponentVMOf<{ title: string }>({ ...base(s, "doc"), model: { title: "a" } });
    const fixed = new ReadonlyComponentVMOf<{ count: number }>({ ...base(s, "fixed"), model: { count: 0 } });
    const title = watch(s, () => doc.model.title, "title");
    const count = watch(s, () => fixed.model.count, "count");
    const hint = watch(s, () => doc.modeledHint, "hint");
    const hintEvaluations = hint.vm.evaluations;

    doc.model.title = "changed in place";
    doc.republishModel();
    fixed.model.count = 1;
    fixed.republishModel();
    expect(title.announced).toEqual(["changed in place"]);
    expect(count.announced).toEqual([1]);
    // The hint is committed too; its value did not change, so it is evaluated again and not announced.
    expect(hint.vm.evaluations - hintEvaluations).toBe(1);
    expect(hint.announced).toEqual([]);
  });

  it("R15.1 modeledHint: a computed that reads it directly on a decorator follows the decorator's own sends of it", () => {
    const s = services();
    const suffixed = new Suffixed(new ComponentVMOf<number>({ ...base(s, "inner"), model: 0, modeledHinter: String }));
    const direct = watch(s, () => [suffixed.modeledHint]);

    suffixed.rename("a");
    suffixed.renameLocally("b");
    expect(direct.announced).toEqual([["0a"], ["0b"]]);
    expect(direct.vm.evaluations).toBe(3);
  });

  it("R15.2 a commit that the library made for its own send does not outlive its operation", () => {
    const s = services();
    class Doc extends ComponentVMOf<string> {
      notifyHint(): void {
        this._notifyPropertyChanged("modeledHint");
      }
    }
    const doc = new Doc({ ...base(s, "doc"), model: "a" });
    const hint = watch(s, () => doc.modeledHint);
    doc.republishModel();
    const evaluations = hint.vm.evaluations;

    // A later helper call of a name that the republish committed but did not send commits it again.
    doc.notifyHint();
    expect(hint.vm.evaluations).toBe(evaluations + 1);
  });

  it("R15.1 current: a computed over a composite's current is announced once per selection", () => {
    const s = services();
    const list = constructedList(s, "a", "b");
    const current = watch(s, () => list.current?.name ?? null);

    list.selectComponent(list.at(0));
    list.current = list.at(1);
    list.deselectComponent(list.at(1));
    expect(current.announced).toEqual(["a", "b", null]);
  });

  it("R15.1 membership: count, iteration, at() and snapshot() of a composite and a group are one node", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const group = new GroupVM<ComponentVM>(base(s, "group"));
    const count = watch(s, () => list.count, "count");
    const names = watch(s, () => [...list].map((child) => child.name).join(","), "names");
    const first = watch(s, () => {
      try {
        return group.at(0).name;
      } catch {
        return null;
      }
    }, "first");
    const snapshot = watch(s, () => group.snapshot().length, "snapshot");

    list.add(row(s, "a"));
    list.insert(0, row(s, "b"));
    group.add(row(s, "c"));
    group.clear();
    expect(count.announced).toEqual([1, 2]);
    expect(names.announced).toEqual(["a", "b,a"]);
    expect(first.announced).toEqual(["c", null]);
    expect(snapshot.announced).toEqual([1, 0]);
  });

  it("R15.1 fix-r1 L182: a computed over list.count follows collectionChanged", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const rows = watch(s, () => `${String(list.count)} rows`, "summary");

    list.add(row(s, "row"));
    expect(rows.announced).toEqual(["1 rows"]);
    expect(rows.vm.value).toBe("1 rows");
  });

  it("R15.1 the tree: children, iteration, parent, depth, isRoot, isLeaf, isFirst, isLast and path follow each structural change", () => {
    const s = services();
    const root = new Node(s, "root");
    const other = new Node(s, "other");
    const a = new Node(s, "a");
    const b = new Node(s, "b");
    root.addChild(a);
    const names = (nodes: Iterable<Node>): string => [...nodes].map((node) => node.model).join("/");
    const children = watch(s, () => names(root.children), "children");
    const iteration = watch(s, () => [...root].length, "iteration");
    const parent = watch(s, () => b.parent?.model ?? "-", "parent");
    const depth = watch(s, () => b.depth, "depth");
    const isRoot = watch(s, () => b.isRoot, "isRoot");
    const isLeaf = watch(s, () => root.isLeaf, "isLeaf");
    const isFirst = watch(s, () => b.isFirst, "isFirst");
    const isLast = watch(s, () => b.isLast, "isLast");
    const path = watch(s, () => names(b.path), "path");

    root.addChild(b);
    root.removeChild(a);
    other.reparentChild(b);
    root.addChild(other);
    // The factory returns no children, so `other` is a root again.
    root.invalidateChildren();
    expect(children.announced).toEqual(["a/b", "b", "", "other", ""]);
    expect(iteration.announced).toEqual([2, 1, 0, 1, 0]);
    expect(parent.announced).toEqual(["root", "other"]);
    expect(depth.announced).toEqual([1, 2, 1]);
    expect(isRoot.announced).toEqual([false]);
    expect(isLeaf.announced).toEqual([true, false, true]);
    expect(isFirst.announced).toEqual([true]);
    expect(isLast.announced).toEqual([true]);
    expect(path.announced).toEqual(["root/b", "other/b", "root/other/b", "other/b"]);
  });

  it("R15.1 component1 to component6: a computed over each slot of each arity is announced once per replacement", () => {
    const s = services();
    let generation = 0;
    const classes = [AggregateVM1, AggregateVM2, AggregateVM3, AggregateVM4, AggregateVM5, AggregateVM6];
    const slotWatches: { announced: unknown[] }[] = [];
    const aggregates = classes.map((Aggregate, index) => {
      const arity = index + 1;
      const options: Record<string, unknown> = base(s, `agg${String(arity)}`);
      for (let slot = 1; slot <= arity; slot += 1) {
        options[`component${String(slot)}`] = () => row(s, `${String(arity)}.${String(slot)}.${String(generation)}`);
      }
      const aggregate = new (Aggregate as unknown as new (options: Record<string, unknown>) => ComponentVMBase)(options);
      const slots = aggregate as unknown as Readonly<Record<string, ComponentVM | null>>;
      for (let slot = 1; slot <= arity; slot += 1) {
        slotWatches.push(watch(s, () => slots[`component${String(slot)}`]?.name ?? "-", `slot${String(slot)}`));
      }
      return aggregate;
    });

    for (const aggregate of aggregates) aggregate.construct();
    generation = 1;
    for (const aggregate of aggregates) aggregate.reconstruct();
    expect(slotWatches.map((slot) => slot.announced.length)).toEqual(new Array<number>(21).fill(2));
    expect(slotWatches[20]?.announced).toEqual(["6.6.0", "6.6.1"]);
  });

  it("R15.1 currentChild reads the current node, and the deprecated _setIsCurrent commits isCurrent", () => {
    const s = services();
    const list = constructedList(s, "a");
    const loose = row(s, "loose");
    const child = watch(s, () => list.currentChild?.name ?? null, "child");
    const flag = watch(s, () => loose.isCurrent, "flag");

    list.selectComponent(list.at(0));
    loose._setIsCurrent(true);
    expect(child.announced).toEqual(["a"]);
    expect(flag.announced).toEqual([true]);
  });

  it("R15.1 state: a computed over a resource's state is announced once per intent and per completion", async () => {
    const s = services();
    const query = resource(s);
    const status = watch(s, () => query.vm.state.status);

    const load = query.vm.load();
    query.resolve("data");
    await load;
    query.vm.reset();
    expect(status.announced).toEqual([
      AsyncResourceStatus.Loading,
      AsyncResourceStatus.Ready,
      AsyncResourceStatus.Idle,
    ]);

    status.announced.length = 0;
    void query.vm.ensureLoaded();
    query.vm.cancel();
    const refresh = query.vm.refresh();
    query.resolve("again");
    await refresh;
    expect(status.announced).toEqual([
      AsyncResourceStatus.Loading,
      AsyncResourceStatus.Idle,
      AsyncResourceStatus.Loading,
      AsyncResourceStatus.Ready,
    ]);
  });
});

describe("state first: observers of a library message read the computeds over it fresh (R15.2)", () => {
  /** A view-model whose registered computed derives from a resource's state. */
  class Item extends ComponentVM {
    constructor(
      s: Services,
      readonly query: AsyncResourceVM<string>,
    ) {
      super(base(s, "item"));
      computed(this, "statusText");
    }

    get statusText(): string {
      return this.query.state.status;
    }
  }

  it("R15.2 OR1 a hub observer of the resource's state message reads the owner's computed over that state fresh", async () => {
    const s = services();
    const query = resource(s);
    const item = new Item(s, query.vm);
    activate(item);
    const seen: string[] = [];
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === query.vm && m.propertyName === "state") {
        seen.push(`state=${query.vm.state.status} statusText=${item.statusText}`);
      }
    });

    const load = query.vm.load();
    query.resolve("data");
    await load;
    expect(seen).toEqual(["state=Loading statusText=Loading", "state=Ready statusText=Ready"]);
  });

  it("R15.2 OR2 a hub observer of a status message reads a computed over isConstructed fresh", () => {
    const s = services();
    class Lamp extends ComponentVM {
      constructor() {
        super(base(s, "lamp"));
        computed(this, "label");
      }
      get label(): string {
        return this.isConstructed ? "on" : "off";
      }
    }
    const lamp = new Lamp();
    activate(lamp);
    const seen: string[] = [];
    s.hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage && m.sender === lamp) {
        seen.push(`${ConstructionStatus[m.status]}: isConstructed=${String(lamp.isConstructed)} label=${lamp.label}`);
      }
    });

    lamp.construct();
    lamp.destruct();
    expect(seen).toEqual([
      "Constructing: isConstructed=false label=off",
      "Constructed: isConstructed=true label=on",
      "Destructing: isConstructed=false label=off",
      "Destructed: isConstructed=false label=off",
    ]);
  });

  it("R15.2 OR3 a local observer of the resource that subscribed before the owner activated reads the owner's computed fresh", async () => {
    const s = services();
    const query = resource(s);
    const item = new Item(s, query.vm);
    const seen: string[] = [];
    query.vm.propertyChanged.subscribe((name) => {
      if (name === "state") seen.push(`state=${query.vm.state.status} statusText=${item.statusText}`);
    });
    activate(item);

    const load = query.vm.load();
    query.resolve("data");
    await load;
    expect(seen).toEqual(["state=Loading statusText=Loading", "state=Ready statusText=Ready"]);
  });

  it("R15.2 OR4 moving the selection is one write: a computed over the rows' isCurrent whose value stays is not announced", () => {
    const s = services();
    const list = constructedList(s, "a", "b");
    const [a, b] = list.snapshot() as [ComponentVM, ComponentVM];
    list.selectComponent(a);
    const selected = watch(s, () => [a, b].filter((child) => child.isCurrent).length);
    expect(selected.vm.value).toBe(1);

    list.selectComponent(b);
    expect(selected.vm.value).toBe(1);
    expect(selected.announced).toEqual([]);
  });

  it("R15.2 a selection commits current and both flags before its first delivery: a hub observer of the old row's flag reads them fresh", () => {
    const s = services();
    const list = constructedList(s, "a", "b");
    const [a, b] = list.snapshot() as [ComponentVM, ComponentVM];
    list.selectComponent(a);
    const current = watch(s, () => list.current?.name ?? null, "current");
    const newFlag = watch(s, () => b.isCurrent, "flag");
    const seen: unknown[] = [];
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === a && m.propertyName === "isCurrent") {
        seen.push(current.vm.value, newFlag.vm.value);
      }
    });

    list.selectComponent(b);
    expect(seen).toEqual(["b", true]);
    expect(current.announced).toEqual(["b"]);
  });

  it("R15.2 a slot replacement commits every slot before its first send", () => {
    const s = services();
    const pair = new AggregateVM2<ComponentVM, ComponentVM>({
      ...base(s, "pair"),
      component1: () => row(s, "c1"),
      component2: () => row(s, "c2"),
    });
    const second = watch(s, () => pair.component2?.name ?? "-");
    const seen: unknown[] = [];
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === pair && m.propertyName === "component1") {
        seen.push(second.vm.value);
      }
    });

    pair.construct();
    expect(seen).toEqual(["c2"]);
  });

  it("R15.2 a selection commits the old row's flag before that row's flush delivers its queued announcements", () => {
    const s = services();
    class TaggedRow extends ComponentVM {
      declare tag: string;
      constructor(name: string) {
        super(base(s, name));
        observable(this, { tag: "" });
      }
    }
    const list = new CompositeVM<TaggedRow>(base(s, "list"));
    const a = new TaggedRow("a");
    const b = new TaggedRow("b");
    list.add(a);
    list.add(b);
    list.construct();
    list.selectComponent(a);
    const flag = watch(s, () => a.isCurrent);
    const seen: unknown[] = [];
    a.propertyChanged.subscribe((name) => {
      if (name === "tag") seen.push(flag.vm.value);
    });
    const trigger = new Source(s, "trigger");
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === trigger) {
        a.tag = "moved"; // queued, as a drain is active: the old row's flush delivers it
        list.selectComponent(b);
      }
    });

    trigger.n = 2;
    expect(seen).toEqual([false]);
  });

  it("R15.2 a reset commits the resource's state where it stores it, before the cleanup of the released value runs", async () => {
    const s = services();
    const seen: unknown[] = [];
    let status: { vm: { value: unknown } } | null = null;
    const query = new AsyncResourceVM<string>({
      ...base(s, "query"),
      loader: () => Promise.resolve("data"),
      cleanupValue: () => seen.push(status?.vm.value),
    });
    status = watch(s, () => query.state.status);

    await query.load();
    query.reset();
    expect(seen).toEqual([AsyncResourceStatus.Idle]);
  });

  it("R15.2 a model assignment commits model and modeledHint before its first delivery (ADR-0282)", () => {
    const s = services();
    const doc = new ComponentVMOf<{ title: string }>({
      ...base(s, "doc"),
      model: { title: "a" },
      modeledHinter: (model) => model.title.toUpperCase(),
    });
    const hint = watch(s, () => doc.modeledHint);
    const seen: unknown[] = [];
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === doc && m.propertyName === "model") {
        seen.push(hint.vm.value);
      }
    });

    doc.model = { title: "b" };
    expect(seen).toEqual(["B"]);
  });

  it("R15.2 a container commits its membership before the local emission, which comes before the hub message", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const count = watch(s, () => list.count);
    const seen: unknown[] = [];
    list.collectionChanged.subscribe(() => seen.push(count.vm.value));

    list.add(row(s, "a"));
    expect(seen).toEqual([1]);
  });

  it("R15.2 a tree commits every changed node before its first send", () => {
    const s = services();
    const root = new Node(s, "root");
    const other = new Node(s, "other");
    const child = new Node(s, "child");
    root.addChild(child);
    const shape = watch(s, () => `${String(root.children.length)}:${String(other.children.length)}:${child.depth}`);
    const seen: unknown[] = [];
    s.hub.messages.subscribe((m) => {
      if (m.sender !== shape.vm) seen.push(shape.vm.value);
    });

    other.reparentChild(child);
    expect(seen).toEqual(["0:1:1", "0:1:1"]);
  });
});

describe("one write per library mutation, and commits outside a settle (R15.2)", () => {
  it("R15.2 a selection move, a model assignment and a slot replacement each settle once, after their own messages", () => {
    const s = services();
    const list = constructedList(s, "a", "b");
    const [a, b] = list.snapshot() as [ComponentVM, ComponentVM];
    list.selectComponent(a);
    const doc = new ComponentVMOf<string>({
      ...base(s, "doc"),
      model: "x",
      modeledHinter: (model) => model.toUpperCase(),
      onModelChanged: () => s.hub.send(PropertyChangedMessage.create(doc, "doc", "callback")),
    });
    const pair = new AggregateVM2<ComponentVM, ComponentVM>({
      ...base(s, "pair"),
      component1: () => row(s, "c1"),
      component2: () => row(s, "c2"),
    });
    watch(s, () => `${String(a.isCurrent)} ${String(b.isCurrent)} ${list.current?.name ?? "-"}`, "selection");
    watch(s, () => `${doc.model} ${doc.modeledHint}`, "model");
    watch(s, () => `${pair.component1?.name ?? "-"} ${pair.component2?.name ?? "-"}`, "slots");
    const log = hubLog(s.hub);

    list.selectComponent(b);
    doc.model = "y";
    pair.construct();
    expect(log).toEqual([
      "a.isCurrent",
      "b.isCurrent",
      "list.current",
      "selection.value",
      "doc.model",
      "doc.modeledHint",
      "doc.callback",
      "model.value",
      "pair:Constructing",
      "pair.component1",
      "pair.component2",
      "slots.value",
      "c1:Constructing",
      "c1:Constructed",
      "c2:Constructing",
      "c2:Constructed",
      "pair:Constructed",
    ]);
  });

  it("R15.2 a mutation inside an open batch keeps reads fresh and settles once, after the batch's reset", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const group = new GroupVM<ComponentVM>(base(s, "group"));
    const count = watch(s, () => list.count + group.count, "count");
    const log = hubLog(s.hub);

    const outer = list.batchUpdate();
    const inner = list.batchUpdate();
    const groupBatch = group.batchUpdate();
    list.add(row(s, "a"));
    expect(count.vm.value).toBe(1);
    group.add(row(s, "b"));
    expect(count.vm.value).toBe(2);
    list.add(row(s, "c"));
    inner.dispose();
    expect(count.vm.value).toBe(3);
    expect(log).toEqual([]);
    groupBatch.dispose();
    outer.dispose();
    expect(log).toEqual(["group:reset", "count.value", "list:reset"]);
    expect(count.announced).toEqual([3]);
  });

  it("R15.2 a reconcile settles once, after its reset, and reads untracked", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    list.add(row(s, "a"));
    const names = watch(s, () => [...list].map((child) => child.name).join(""), "names");
    const log = hubLog(s.hub);

    reconcile(list, "xyz", {
      itemKey: (name) => name,
      childKey: (child) => child.name,
      create: (name) => row(s, name),
    });

    const settled = log.filter((entry) => entry === "names.value" || entry === "list:reset");
    expect(settled).toEqual(["list:reset", "names.value"]);
    expect(names.announced).toEqual(["xyz"]);
  });

  it("R15.1, R15.2 activeKey and get() of a keyed composite follow each open, close, leave and disposal", () => {
    const s = services();
    const pages = new KeyedCompositeVM<string, ComponentVM>({ ...base(s, "pages"), retention: KeyedRetention.RetainAll });
    pages.construct();
    const active = watch(s, () => pages.activeKey, "active");
    const read = watch(s, () => readProperty(pages, "activeKey"), "read");
    const found = watch(s, () => pages.get("a")?.name ?? null, "found");
    const create = (key: string): ComponentVM => row(s, key);

    const a = pages.open("a", create);
    pages.open("b", create);
    pages.open("a", create);
    pages.remove(a);
    pages.open("b", create);
    pages.open("a", create);
    pages.dispose();

    expect(active.announced).toEqual(["a", "b", "a", null, "b", "a", null]);
    expect(read.announced).toEqual(active.announced);
    expect(found.announced).toEqual(["a", null, "a", null]);
  });

  it("R15.2 a computed over get() of a keyed composite is fresh when a construct hook read it before the key changed", () => {
    const s = services();
    const pages = new KeyedCompositeVM<string, ComponentVM>({ ...base(s, "pages"), retention: KeyedRetention.RetainAll });
    pages.construct();
    const other = new CompositeVM<ComponentVM>({ ...base(s, "other"), autoConstructOnAdd: true });
    other.construct();
    const found = watch(s, () => ["a", "b"].map((key) => pages.get(key)?.name ?? "-").join(""), "found");
    const reading = (name: string): ComponentVM =>
      new ComponentVM({ ...base(s, name), onConstruct: () => void found.vm.value });

    pages.open("a", reading);
    expect(found.vm.value).toBe("a-");
    pages.setAt(0, reading("n"));
    expect(found.vm.value).toBe("--");
    const moved = pages.open("b", reading);
    moved.destruct();
    other.add(moved); // constructs it again, before the transfer commits
    expect(found.vm.value).toBe("--");
    expect(found.announced).toEqual(["a-", "--", "-b", "--"]);
  });

  it("R15.2 a write that user code makes while a batch is open settles the batch's commits with it", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const other = new Source(s, "other");
    watch(s, () => list.count, "count");
    const log = hubLog(s.hub);

    const batch = list.batchUpdate();
    list.add(row(s, "a"));
    // Its own write, which settles at once together with the native commits made before it.
    other.n = 2;
    batch.dispose();
    expect(log).toEqual(["other.n", "count.value", "list:reset"]);
  });

  it("R15.2 invalidateSubtree and attachMany are each one write, settled after their last message", () => {
    const s = services();
    const grandchild = new Node(s, "grandchild");
    const child = new Node(s, "child", () => [grandchild]);
    const root = new Node(s, "root", () => [child]);
    void root.children;
    void child.children;
    watch(s, () => `${child.parent?.model ?? "-"}/${grandchild.parent?.model ?? "-"}`, "links");
    const tree = new Node(s, "tree");
    watch(s, () => tree.children.length, "size");
    const log = hubLog(s.hub);

    root.invalidateSubtree();
    expect(log.splice(0)).toEqual(["child.children", "root.children", "links.value"]);
    tree.attachMany([new Node(s, "x"), new Node(s, "y")], { keyOf: (node) => node.model, parentKeyOf: () => null });
    expect(log).toEqual(["tree:added", "x.parent", "tree:added", "y.parent", "size.value"]);
  });

  it("R15.2 a factory population of a composite and of a group is one write", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>({ ...base(s, "list"), children: () => [row(s, "a"), row(s, "b")] });
    const group = new GroupVM<ComponentVM>({ ...base(s, "group"), children: () => [row(s, "c"), row(s, "d")] });
    watch(s, () => list.count, "listCount");
    watch(s, () => group.count, "groupCount");
    const log = hubLog(s.hub);

    list.construct();
    group.construct();
    // The population commits every child before its first message and settles after its last one.
    expect(log.filter((entry) => !entry.includes(":Construct"))).toEqual([
      "list:add",
      "list:add",
      "listCount.value",
      "group:add",
      "group:add",
      "groupCount.value",
    ]);
  });

  it("R15.2 a resource's state publication and its command raises are one write, also when a load completes", async () => {
    const s = services();
    const query = resource(s);
    watch(s, () => query.vm.state.status);
    const log = hubLog(s.hub);
    query.vm.reloadCommand.canExecuteChanged.subscribe(() => log.push("reload raised"));

    const load = query.vm.load();
    expect(log.splice(0)).toEqual(["query.state", "reload raised", "watch.value"]);
    query.resolve("data");
    await load;
    expect(log).toEqual(["query.state", "reload raised", "watch.value"]);
  });

  it("R15.2 a lazy children factory run by a computed commits after the outermost evaluation returns", () => {
    const s = services();
    const loose = new Node(s, "loose");
    const root = new Node(s, "root", () => [loose]);
    const parent = watch(s, () => loose.parent?.model ?? null, "parent");

    // The baseline of the second computed materializes root's children inside its evaluation.
    const size = watch(s, () => root.children.length, "size");
    expect(size.vm.value).toBe(1);
    expect(parent.announced).toEqual(["root"]);
  });

  it("R15.2 a lazy children factory run by a computed during a settle joins that settle", () => {
    const s = services();
    const gate = new Source(s, "gate");
    gate.n = 0;
    const loose = new Node(s, "loose");
    const root = new Node(s, "root", () => [loose]);
    const parent = watch(s, () => loose.parent?.model ?? null, "parent");
    const size = watch(s, () => (gate.n > 0 ? root.children.length : 0), "size");
    const log = hubLog(s.hub);

    gate.n = 1;
    // One settle announces both, by height and then creation order (R8.1); a write of its own would come after size.
    expect(log).toEqual(["gate.n", "parent.value", "size.value"]);
    expect(parent.vm.value).toBe("root");
    expect(size.vm.value).toBe(1);
  });

  it("R15.1, R17.1 a read outside every frame makes no node, and the view-model keeps no state for it", () => {
    const s = services();
    const vm = row(s, "vm");
    void vm.status;
    void vm.isCurrent;
    expect(viewModels().stateOf(vm)).toBeNull();
  });

  it("R15.1, R5.6 a read after Disposed records nothing", () => {
    const s = services();
    const vm = row(s, "vm");
    vm.dispose();
    const status = watch(s, () => vm.status);
    expect(status.vm.value).toBe(ConstructionStatus.Disposed);
    expect(viewModels().stateOf(vm)).toBeNull();
  });
});

describe("the switch off (proposal §7.1)", () => {
  it("with the switch off no node is made, nothing is committed, and a library operation inside a frame is not refused", () => {
    expect(isNativeTrackingEnabled()).toBe(true);
    setNativeTrackingForTests(false);
    expect(isNativeTrackingEnabled()).toBe(false);
    const s = services();
    const vm = row(s, "vm");
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const status = watch(s, () => vm.status);
    const adding = watch(s, () => {
      if (list.count === 0) list.add(row(s, "added"));
      return list.count;
    });

    vm.construct();
    expect(status.announced).toEqual([]);
    expect(viewModels().stateOf(vm)).toBeNull();
    expect(adding.vm.value).toBe(1);
    expect(list.count).toBe(1);
  });

  it("an intent called without its receiver still rejects instead of throwing, with the switch off and on", async () => {
    const s = services();
    const { load, refresh } = resource(s).vm;
    await expect(load()).rejects.toThrow(TypeError);
    setNativeTrackingForTests(false);
    await expect(refresh()).rejects.toThrow(TypeError);
  });
});
