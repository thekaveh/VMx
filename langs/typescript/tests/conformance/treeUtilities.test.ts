import { describe, it, expect } from "vitest";
import {
  MessageHub,
  ComponentVM,
  CompositeVM,
  AggregateVM2,
  AggregateVM3,
  AggregateVM6,
  ComponentVMBase,
  GroupVM,
  HierarchicalVM,
  ViewModelType,
  childrenOf,
  walk,
  walkExpanded,
  find,
} from "../../src/index.js";
import type { IDispatcher } from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

function makeChild(hub: MessageHub, name: string) {
  return ComponentVM.builder().name(name).services(hub, makeDispatcher()).build();
}

// ---------------------------------------------------------------------------
// UTIL-001
// ---------------------------------------------------------------------------

describe("UTIL-001", () => {
  it("walk yields root then descendants in DFS pre-order", () => {
    const hub = makeHub();
    const disp = makeDispatcher();

    const leaf1 = makeChild(hub, "leaf1");
    const leaf2 = makeChild(hub, "leaf2");
    const leaf3 = makeChild(hub, "leaf3");

    const inner = CompositeVM.builder<ComponentVM>()
      .name("inner")
      .services(hub, disp)
      .children(() => [leaf1, leaf2])
      .build();
    inner.construct();

    const root = CompositeVM.builder<ComponentVM>()
      .name("root")
      .services(hub, disp)
      .children(() => [inner, leaf3])
      .build();
    root.construct();

    const visited: string[] = [];
    for (const node of walk(root)) {
      visited.push(node.name);
    }

    // DFS pre-order: root → inner → leaf1 → leaf2 → leaf3
    expect(visited).toEqual(["root", "inner", "leaf1", "leaf2", "leaf3"]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-002
// ---------------------------------------------------------------------------

describe("UTIL-002", () => {
  it("walk skips empty aggregate slots", () => {
    const hub = makeHub();
    const disp = makeDispatcher();

    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const c3 = makeChild(hub, "c3");
    // TS aggregate slots are truly-private (#componentN) and `_onConstruct` fills
    // every slot non-optionally, so — unlike Python's settable `_component2` — a
    // single null *middle* slot cannot be forced from a test. Before `construct()`
    // ALL slots are null, which exercises the same declaration-order null-filter
    // (`childrenOf` skips null slots) the catalog scenario targets.
    const agg = AggregateVM3.builder<ComponentVM, ComponentVM, ComponentVM>()
      .name("agg")
      .services(hub, disp)
      .component1(() => c1)
      .component2(() => c2)
      .component3(() => c3)
      .build();

    // Pre-construct: all three slots are null → walk skips them and yields only
    // the aggregate (no undefined/null entries).
    expect([...walk(agg)].map((n) => n.name)).toEqual(["agg"]);

    // Post-construct: every populated slot is reachable in declaration order.
    agg.construct();
    expect([...walk(agg)].map((n) => n.name)).toEqual(["agg", "c1", "c2", "c3"]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-002 (AggregateVM6 reachability)
// ---------------------------------------------------------------------------

describe("UTIL-002 (AggregateVM6 reachability)", () => {
  it("walk visits component_6 slot on AggregateVM6", () => {
    const hub = makeHub();
    const disp = makeDispatcher();

    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const c3 = makeChild(hub, "c3");
    const c4 = makeChild(hub, "c4");
    const c5 = makeChild(hub, "c5");
    const c6 = makeChild(hub, "c6");

    const agg = AggregateVM6.builder<
      ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM
    >()
      .name("agg6")
      .services(hub, disp)
      .component1(() => c1)
      .component2(() => c2)
      .component3(() => c3)
      .component4(() => c4)
      .component5(() => c5)
      .component6(() => c6)
      .build();
    agg.construct();

    const visited: string[] = [];
    for (const node of walk(agg)) visited.push(node.name);

    expect(visited).toEqual(["agg6", "c1", "c2", "c3", "c4", "c5", "c6"]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-003
// ---------------------------------------------------------------------------

describe("UTIL-003", () => {
  it("find returns first matching node and short-circuits", () => {
    const hub = makeHub();
    const disp = makeDispatcher();

    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const c3 = makeChild(hub, "c3");

    const agg = AggregateVM2.builder<ComponentVM, ComponentVM>()
      .name("agg")
      .services(hub, disp)
      .component1(() => c1)
      .component2(() => c2)
      .build();
    agg.construct();

    const root = CompositeVM.builder<ComponentVMBase>()
      .name("root")
      .services(hub, disp)
      .children(() => [agg, c3])
      .build();
    root.construct();

    const visited: string[] = [];
    const result = find(root, (vm) => {
      visited.push(vm.name);
      return vm.name === "c2";
    });
    expect(result).toBe(c2);
    // Short-circuits: the predicate is not invoked after the first match, so
    // c3 (traversed after the matched c2) is never visited and c2 is the last
    // predicate call — matches the Python/C# UTIL-003 visited-order assertion.
    expect(visited[visited.length - 1]).toBe("c2");
    expect(visited).not.toContain("c3");

    // When nothing matches, returns null.
    const missing = find(root, (vm) => vm.name === "ghost");
    expect(missing).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// VMX-023 — arity-independent aggregate traversal via the typed components()
// accessor (no `component${i}` slot-name reflection bounded at 6).
// The fixture is not a VMx aggregate, so it uses the deprecated 3.x route that
// reads components() from any view-model (ADR-0009 §2.47, #2788).
// ---------------------------------------------------------------------------

class _Arity7Aggregate extends ComponentVMBase {
  readonly #slots: readonly ComponentVMBase[];
  constructor(opts: {
    name: string;
    hub: MessageHub;
    dispatcher: IDispatcher;
    slots: readonly ComponentVMBase[];
  }) {
    super({
      name: opts.name,
      hint: "",
      hub: opts.hub,
      dispatcher: opts.dispatcher,
    });
    this.#slots = opts.slots;
  }
  get type(): ViewModelType {
    return ViewModelType.Aggregate;
  }
  components(): readonly ComponentVMBase[] {
    return this.#slots;
  }
}

describe("VMX-023", () => {
  it("walk descends into aggregate slots via components() even beyond arity 6", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const slots = Array.from({ length: 7 }, (_, i) =>
      makeChild(hub, `c${String(i + 1)}`),
    );
    const agg = new _Arity7Aggregate({
      name: "agg7",
      hub,
      dispatcher: disp,
      slots,
    });

    // The old reflection (`component${i}` for i=1..6) would have silently
    // dropped the seventh slot; the typed accessor yields all of them.
    const visited = [...walk(agg)].map((vm) => vm.name);
    expect(visited).toEqual([
      "agg7",
      "c1",
      "c2",
      "c3",
      "c4",
      "c5",
      "c6",
      "c7",
    ]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-004
// ---------------------------------------------------------------------------

class WalkNode extends HierarchicalVM<string, WalkNode> {
  constructor(name: string, factory: (self: WalkNode) => Iterable<WalkNode> = () => []) {
    super({ model: name, childrenFactory: factory, name });
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

describe("UTIL-004", () => {
  it("walks report invalid factory output, assign no parent and stay retryable", () => {
    const a = new WalkNode("a");
    const c = new WalkNode("c");
    const d = new WalkNode("d");
    let snapshot: WalkNode[] = [c, c];
    let calls = 0;
    const b = new WalkNode("b", () => {
      calls += 1;
      return snapshot;
    });
    const root = new WalkNode("root", () => [a, b]);
    // Identity checks only: a deep equality on a node iterates its children.
    expect(root.children.length).toBe(2);
    expect(root.children[0]).toBe(a);
    expect(root.children[1]).toBe(b);

    const duplicateChild = "children factory returned duplicate child identity";
    expect(() => [...walk(root)]).toThrow(duplicateChild);
    expect(() => [...walkExpanded(root)]).toThrow(duplicateChild);
    expect(() => find(root, () => false)).toThrow(duplicateChild);
    expect(calls).toBe(3);
    expect(c.parent).toBeNull();
    // B keeps no children cache: a direct read runs the factory again.
    expect(() => b.children).toThrow(duplicateChild);
    expect(calls).toBe(4);

    expect(find(root, (node) => node === a)).toBe(a);
    expect(calls).toBe(4);

    snapshot = [c, d];
    expect([...walk(root)].map((node) => node.name)).toEqual(["root", "a", "b", "c", "d"]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-005
// ---------------------------------------------------------------------------

describe("UTIL-005", () => {
  it("walk yields a node once per path that reaches it", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const n = new WalkNode("n");
    const root = new WalkNode("root", () => [n]);
    void root.children;
    void n.children;
    const favorites = CompositeVM.builder<WalkNode>()
      .name("favorites")
      .services(hub, disp)
      .children(() => [])
      .build();
    favorites.add(n);
    const app = CompositeVM.builder<ComponentVMBase>()
      .name("app")
      .services(hub, disp)
      .children(() => [])
      .build();
    app.add(root);
    app.add(favorites);

    expect([...walk(app)].map((node) => node.name)).toEqual([
      "app",
      "root",
      "n",
      "favorites",
      "n",
    ]);
    expect(find(app, (node) => node === n)).toBe(n);
  });
});

// ---------------------------------------------------------------------------
// UTIL-006
// ---------------------------------------------------------------------------

/** A view-model that is not a container and lists its children through
 * `[Symbol.iterator]`, its tree-children hook (spec/13 §2, ADR-0402). */
class Panel extends ComponentVMBase {
  readonly #kids: readonly ComponentVMBase[];
  constructor(
    name: string,
    hub: MessageHub,
    dispatcher: IDispatcher,
    kids: readonly ComponentVMBase[],
  ) {
    super({ name, hint: "", hub, dispatcher });
    this.#kids = kids;
  }
  get type(): ViewModelType {
    return ViewModelType.Component;
  }
  *[Symbol.iterator](): Iterator<ComponentVMBase> {
    yield* this.#kids;
  }
}

describe("UTIL-006", () => {
  it("a view-model contributes children through its tree-children hook", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const b = makeChild(hub, "B");
    const c = makeChild(hub, "C");
    const a = new Panel("A", hub, disp, [c]);
    const panel = new Panel("Panel", hub, disp, [a, b]);
    const d = makeChild(hub, "D");

    expect([...walk(panel)].map((node) => node.name)).toEqual(["Panel", "A", "C", "B"]);
    expect(find(panel, (node) => node.name === "C")).toBe(c);
    expect([...walkExpanded(panel)].map((node) => node.name)).toEqual([
      "Panel",
      "A",
      "C",
      "B",
    ]);
    expect([...walk(d)].map((node) => node.name)).toEqual(["D"]);
  });
});

// ---------------------------------------------------------------------------
// UTIL-007
// ---------------------------------------------------------------------------

describe("UTIL-007", () => {
  it("childrenOf lists the children that walk visits, in walk order", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const a = makeChild(hub, "a");
    const g1 = makeChild(hub, "g1");
    const g2 = makeChild(hub, "g2");
    const s1 = makeChild(hub, "s1");
    const s2 = makeChild(hub, "s2");
    const s3 = makeChild(hub, "s3");
    const group = GroupVM.builder<ComponentVM>()
      .name("group")
      .services(hub, disp)
      .children(() => [g1, g2])
      .build();
    const agg = AggregateVM3.builder<ComponentVM, ComponentVM, ComponentVM>()
      .name("agg")
      .services(hub, disp)
      .component1(() => s1)
      .component2(() => s2)
      .component3(() => s3)
      .build();
    const c = new WalkNode("c");
    const t = new WalkNode("t", () => [c]);
    const panel = new Panel("panel", hub, disp, [makeChild(hub, "p")]);
    const root = CompositeVM.builder<ComponentVMBase>()
      .name("root")
      .services(hub, disp)
      .children(() => [a, group, agg, t, panel])
      .build();
    const names = (node: ComponentVMBase): string[] =>
      [...childrenOf(node)].map((child) => child.name);

    expect(names(agg)).toEqual([]); // not constructed: every slot is empty
    root.construct();

    expect(names(root)).toEqual(["a", "group", "agg", "t", "panel"]);
    expect(names(group)).toEqual(["g1", "g2"]);
    expect(names(agg)).toEqual(["s1", "s2", "s3"]);
    expect(names(t)).toEqual(["c"]);
    expect(names(panel)).toEqual(["p"]);
    expect(names(a)).toEqual([]);

    const closure = (node: ComponentVMBase): ComponentVMBase[] => [
      node,
      ...[...childrenOf(node)].flatMap(closure),
    ];
    const listed = closure(root);
    const walked = [...walk(root)];
    // Identity checks only: a deep equality on a node iterates its children.
    expect(listed).toHaveLength(walked.length);
    expect(listed.every((node, index) => node === walked[index])).toBe(true);

    const c2 = new WalkNode("c2");
    const invalid = new WalkNode("invalid", () => [c2, c2]);
    expect(() => [...childrenOf(invalid)]).toThrow(
      "children factory returned duplicate child identity",
    );
  });
});
