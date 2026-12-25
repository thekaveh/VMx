// Library operations and deliveries run untracked (R5.7, R5.8), and a library operation inside an evaluation frame
// throws ReactiveWriteError before it changes anything (R5.7, R16.7), with native tracking on (proposal §7.1). Ported
// from the prototype: fix-r1 L72 with a view-model mutation, and fix-r1 L91 with the graph's frame primitive in place
// of `effect()`.
import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import {
  AggregateVM1,
  AsyncResourceVM,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  FilteredCompositeVM,
  GroupVM,
  HierarchicalVM,
  KeyedCompositeVM,
  PropertyChangedMessage,
  ReadonlyComponentVMOf,
  ScoredFilteredCompositeVM,
  reconcile,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { observable } from "../../../src/reactive/helpers.js";
import { read, stateNode, StubEffect, TestVM, tick, write } from "./support.js";
import { base, hubLog, type Services, services, Source, thrownBy, useNativeTracking, watch } from "./vmSupport.js";

useNativeTracking();

/**
 * Runs `operation` inside the evaluation of a registered computed and returns what reading the computed throws. The
 * hub must stay silent: the operation changed nothing.
 */
function refusedInComputed(s: Services, operation: () => unknown): unknown {
  const log = hubLog(s.hub);
  const reader = watch(s, () => {
    operation();
    return true;
  });
  const error = thrownBy(() => reader.vm.value);
  expect(log).toEqual([]);
  return error;
}

class Node extends HierarchicalVM<string, Node> {
  constructor(s: Services, model: string, factory: () => Iterable<Node> = () => []) {
    super({ ...base(s, model), model, childrenFactory: factory });
  }
}

describe("R5.7, R16.7 a library operation inside an evaluation frame throws before it changes anything", () => {
  it("R5.7 fix-r1 L72 a container mutation inside a computed throws, and the container is unchanged", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const row = new ComponentVM(base(s, "row"));

    expect(refusedInComputed(s, () => list.add(row))).toBeInstanceOf(ReactiveWriteError);
    expect(list.count).toBe(0);
    expect(row._parent).toBeNull();
  });

  it("R5.7 the lifecycle family: construct, destruct, reconstruct, dispose, select, deselect and activate()", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const leaf = new ComponentVM(base(s, "leaf"));
    const child = new ComponentVM(base(s, "child"));
    list.add(child);
    list.construct();
    const constructed = new ComponentVM(base(s, "constructed"));
    constructed.construct();
    const aggregate = new AggregateVM1<ComponentVM>({ ...base(s, "agg"), component1: () => new ComponentVM(base(s, "slot")) });
    const group = new GroupVM<ComponentVM>(base(s, "group"));
    const operations: (() => unknown)[] = [
      () => leaf.construct(),
      () => constructed.destruct(),
      () => constructed.reconstruct(),
      () => leaf.dispose(),
      () => list.dispose(),
      () => group.dispose(),
      () => aggregate.dispose(),
      () => child.select(),
      () => activate(leaf),
    ];
    for (const operation of operations) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    list.selectComponent(child);
    expect(refusedInComputed(s, () => child.deselect())).toBeInstanceOf(ReactiveWriteError);
    expect(leaf.status).toBe(ConstructionStatus.Destructed);
    expect(constructed.status).toBe(ConstructionStatus.Constructed);
    expect(list.status).toBe(ConstructionStatus.Constructed);
    expect(group.status).toBe(ConstructionStatus.Destructed);
    expect(aggregate.status).toBe(ConstructionStatus.Destructed);
    expect(list.current).toBe(child);
  });

  it("R5.7 the container family: each structural call, batchUpdate and each selection call of a composite and a group", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const group = new GroupVM<ComponentVM>(base(s, "group"));
    const [a, b, c, d] = ["a", "b", "c", "d"].map((name) => new ComponentVM(base(s, name))) as [
      ComponentVM,
      ComponentVM,
      ComponentVM,
      ComponentVM,
    ];
    list.add(a);
    list.add(b);
    group.add(c);
    group.add(d);
    list.construct();
    const spare = new ComponentVM(base(s, "spare"));
    for (const container of [list, group] as const) {
      const first = container.at(0);
      for (const operation of [
        () => container.add(spare),
        () => container.insert(0, spare),
        () => container.setAt(0, spare),
        () => container.remove(first),
        () => container.removeAt(0),
        () => container.clear(),
        () => container.move(0, 1),
        () => container.batchUpdate(),
        () => {
          reconcile(container, [first.name], {
            itemKey: (name) => name,
            childKey: (child: ComponentVM) => child.name,
            create: () => spare,
          });
        },
      ]) {
        expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
      }
    }
    for (const operation of [
      () => list.selectComponent(a),
      () => (list.current = a),
      () => list.deselectComponent(a),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(list.snapshot()).toEqual([a, b]);
    expect(group.snapshot()).toEqual([c, d]);
    expect(list.current).toBeNull();
    expect(spare._parent).toBeNull();
  });

  it("R5.7 a keyed composite: open and close, before create runs", () => {
    const s = services();
    const pages = new KeyedCompositeVM<string, ComponentVM>(base(s, "pages"));
    const create = (name: string): ComponentVM => new ComponentVM(base(s, name));
    const a = pages.open("a", create);
    for (const operation of [
      () => pages.open("a", create),
      () => pages.open("b", () => {
        throw new Error("create ran");
      }),
      () => pages.close("a"),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect([...pages]).toEqual([a]);
    expect(pages.current).toBe(a);
  });

  it("R5.7 the hierarchical family: each structural call", () => {
    const s = services();
    const root = new Node(s, "root");
    const other = new Node(s, "other");
    const child = new Node(s, "child");
    root.addChild(child);
    const loose = new Node(s, "loose");
    for (const operation of [
      () => root.addChild(loose),
      () => root.removeChild(child),
      () => other.reparentChild(child),
      () => root.attachMany([loose], { keyOf: (node) => node.model, parentKeyOf: () => null }),
      () => root.invalidateChildren(),
      () => root.invalidateSubtree(),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(root.children).toEqual([child]);
    expect(child.parent).toBe(root);
    expect(loose.parent).toBeNull();
  });

  it("R5.7 the model family: an assignment and the explicit republish of both modeled classes", () => {
    const s = services();
    const doc = new ComponentVMOf<{ title: string }>({ ...base(s, "doc"), model: { title: "a" } });
    const fixed = new ReadonlyComponentVMOf<string>({ ...base(s, "fixed"), model: "x" });
    for (const operation of [
      () => (doc.model = { title: "b" }),
      () => doc.republishModel(),
      () => fixed.republishModel(),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(doc.model.title).toBe("a");
  });

  it("R5.7 the resource family: each of the six intents throws at the call, and the loader is not called", async () => {
    const s = services();
    let loads = 0;
    const query = new AsyncResourceVM<string>({
      ...base(s, "query"),
      loader: () => {
        loads += 1;
        return Promise.resolve("data");
      },
    });
    for (const operation of [
      () => query.load(),
      () => query.reload(),
      () => query.refresh(),
      () => query.ensureLoaded(),
      () => query.cancel(),
      () => query.reset(),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(loads).toBe(0);
    await query.load();
    expect(loads).toBe(1);
    expect(refusedInComputed(s, () => query.reset())).toBeInstanceOf(ReactiveWriteError);
    expect(query.state.status).toBe("Ready");
  });

  it("R5.7 the filtered-view family: each projection and cursor change", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    list.add(new ComponentVM(base(s, "a")));
    list.add(new ComponentVM(base(s, "b")));
    const view = new FilteredCompositeVM(list);
    const scored = new ScoredFilteredCompositeVM(list, { scorer: () => 1 });
    const changes: string[] = [];
    view.changed.subscribe(() => changes.push("view"));
    scored.changed.subscribe(() => changes.push("scored"));
    for (const operation of [
      () => view.setPredicate(() => false),
      () => view.setComparer(() => 0),
      () => view.refresh(),
      () => view.setCurrent(null),
      () => (view.current = null),
      () => view.moveToNextVisible(),
      () => view.moveToPreviousVisible(),
      () => scored.refreshScores(),
      () => view.dispose(),
    ]) {
      expect(refusedInComputed(s, operation)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(changes).toEqual([]);
    expect(view.current).toBe(list.at(0));
  });

  it("R16.7 a library publication inside an evaluation frame delivers, commits no native node and is reported", async () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    class Legacy extends ComponentVM {
      notify(name: string): void {
        this._notifyPropertyChanged(name);
      }
    }
    const legacy = new Legacy(base(s, "legacy"));
    const flag = watch(s, () => legacy.isCurrent, "flag");
    const log = hubLog(s.hub);
    const evaluations = flag.vm.evaluations;

    // The notifier's baseline calls the helper for a native node inside its evaluation.
    watch(s, () => {
      legacy.notify("isCurrent");
      return true;
    }, "notifier");
    expect(log.splice(0)).toEqual(["legacy.isCurrent"]);
    expect(flag.vm.evaluations).toBe(evaluations);
    await tick();
    expect(reports).toHaveLength(1);
    expect(reports[0]).toBeInstanceOf(ReactiveWriteError);

    // Control: outside a frame the same call commits the node.
    legacy.notify("isCurrent");
    expect(flag.vm.evaluations).toBe(evaluations + 1);
  });

  it("R16.7, R9.8 a graph announcement that a flush delivers inside an evaluation frame is not reported", async () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    class Legacy extends ComponentVM {
      declare n: number;
      constructor() {
        super(base(s, "legacy"));
        observable(this, { n: 0 });
      }
      notify(name: string): void {
        this._notifyPropertyChanged(name);
      }
    }
    const legacy = new Legacy();
    const gate = new Source(s, "gate");
    watch(s, () => {
      // The settle of gate.n evaluates this while legacy.n waits in the queue: the helper call flushes it here.
      if (gate.n > 1) legacy.notify("ping");
      return gate.n;
    }, "reader");
    const trigger = new Source(s, "trigger");
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === trigger) {
        legacy.n = 5;
        gate.n = 2;
      }
    });
    const log = hubLog(s.hub);

    trigger.n = 2;
    expect(log.slice(0, 3)).toEqual(["trigger.n", "legacy.n", "legacy.ping"]);
    await tick();
    expect(reports).toHaveLength(1);
    expect((reports[0] as Error).message).toContain("legacy.ping");
  });
});

describe("R15.2, R7.3 a library mutation that fails", () => {
  it("R15.2, R7.3 a model assignment whose callback throws settles what it committed, and the error propagates", () => {
    const s = services();
    const doc = new ComponentVMOf<string>({
      ...base(s, "doc"),
      model: "a",
      onModelChanged: () => {
        throw new Error("callback failed");
      },
    });
    const model = watch(s, () => doc.model);

    expect(() => (doc.model = "b")).toThrow("callback failed");
    expect(model.announced).toEqual(["b"]);
  });
});

describe("R5.7, R5.8 library operations and deliveries run untracked", () => {
  it("R5.8 fix-r1 L91 an observer that reads state during a delivery that a frame caused adds nothing to the frame", () => {
    const s = services();
    const other = new Source(s, "other");
    class Legacy extends ComponentVM {
      bump(): void {
        this._notifyPropertyChanged("count");
      }
    }
    const legacy = new Legacy(base(s, "legacy"));
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === legacy) void other.n;
    });
    const host = new TestVM("host");
    const go = stateNode(host, "go", 0);
    let runs = 0;
    const effect = new StubEffect(host.owner, () => {
      runs += 1;
      read(go);
      legacy.bump();
    });

    effect.start();
    other.n = 2;
    expect(runs).toBe(1);
    write(go, 1);
    expect(runs).toBe(2);
  });

  it("R5.8 a hub send that user code makes inside a computed delivers untracked", () => {
    const s = services();
    const other = new Source(s, "other");
    const sender = new ComponentVM(base(s, "sender"));
    s.hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage && m.sender === sender) void other.n;
    });
    const reader = watch(s, () => {
      s.hub.send(PropertyChangedMessage.create(sender, "sender", "direct"));
      return 1;
    });
    const evaluations = reader.vm.evaluations;

    other.n = 2;
    expect(reader.vm.evaluations).toBe(evaluations);
  });

  it("R5.7 a lifecycle call and a model assignment that a frame makes record nothing of the user code they run", () => {
    const s = services();
    const other = new Source(s, "other");
    const vm = new ComponentVM({ ...base(s, "vm"), onConstruct: () => void other.n });
    const doc = new ComponentVMOf<number>({ ...base(s, "doc"), model: 0, onModelChanged: () => void other.n });
    const host = new TestVM("host");
    const go = stateNode(host, "go", 0);
    let runs = 0;
    const effect = new StubEffect(host.owner, () => {
      runs += 1;
      const value = read(go) as number;
      if (value === 0) vm.construct();
      else doc.model = value;
    });

    effect.start();
    write(go, 1);
    expect(runs).toBe(2);
    other.n = 2;
    expect(runs).toBe(2);
  });

  it("R5.7 a lazy children factory that a computed runs is not refused, and its reads are no dependency", () => {
    const s = services();
    const other = new Source(s, "other");
    const root = new Node(s, "root", () => {
      void other.n;
      return [];
    });
    const size = watch(s, () => root.children.length);
    const evaluations = size.vm.evaluations;

    expect(size.vm.value).toBe(0);
    other.n = 2;
    expect(size.vm.evaluations).toBe(evaluations);
  });
});
