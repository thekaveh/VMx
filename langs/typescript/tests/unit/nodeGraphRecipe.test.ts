/**
 * Checked source of the "Node Graphs" recipe in
 * docs/content/primitives/viewmodel-families/choosing-a-type.md (ADR-0461). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  ConstructionStatus,
  MessageHub,
  NullDispatcher,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start node-graph
/** A node record. `parent` is the one group that contains it, or null. */
interface GraphNode<N> {
  readonly id: string;
  readonly parent: string | null;
  readonly data: N;
}

/** An edge record. Ports, shapes and labels are fields of `data`. */
interface GraphEdge<E> {
  readonly id: string;
  readonly source: string;
  readonly target: string;
  readonly data: E;
}

interface GraphModel<N, E> {
  readonly nodes: readonly GraphNode<N>[];
  readonly edges: readonly GraphEdge<E>[];
}

/** One drawn edge. More than one member is a merged edge. */
interface VisibleEdge {
  readonly source: string;
  readonly target: string;
  readonly members: readonly string[];
}

interface VisibleGraph {
  readonly nodes: readonly string[];
  readonly edges: readonly VisibleEdge[];
}

/** The nodes and edges to draw. Refuses a graph with a parent cycle. */
function visibleGraph<N, E>(
  graph: GraphModel<N, E>,
  expanded: ReadonlySet<string>,
): VisibleGraph {
  const parentOf = new Map(graph.nodes.map((node) => [node.id, node.parent]));
  /** The outermost collapsed group above `id`, or `id` itself. */
  const shownAs = (id: string): string => {
    let shown = id;
    let steps = 0;
    let up = parentOf.get(id) ?? null;
    while (up !== null && parentOf.has(up)) {
      steps += 1;
      if (steps > parentOf.size) throw new Error("the graph has a parent cycle");
      if (!expanded.has(up)) shown = up;
      up = parentOf.get(up) ?? null;
    }
    return shown;
  };
  const nodes = graph.nodes.filter((node) => shownAs(node.id) === node.id).map((node) => node.id);
  const merged = new Map<string, { source: string; target: string; members: string[] }>();
  for (const edge of graph.edges) {
    if (!parentOf.has(edge.source) || !parentOf.has(edge.target)) continue;
    const source = shownAs(edge.source);
    const target = shownAs(edge.target);
    const moved = source !== edge.source || target !== edge.target;
    if (moved && source === target) continue; // inside a collapsed group
    const key = JSON.stringify([source, target]);
    const entry = merged.get(key) ?? { source, target, members: [] };
    entry.members.push(edge.id);
    merged.set(key, entry);
  }
  return { nodes, edges: [...merged.values()] };
}

interface GraphViewState<N, E> {
  readonly graph: GraphModel<N, E>;
  readonly expanded: ReadonlySet<string>;
  readonly visible: VisibleGraph;
  readonly selected: string | null;
}

/** One view-model for the whole graph; nodes and edges stay data rows. */
class GraphViewVM<N, E> extends ComponentVMOf<GraphViewState<N, E>> {
  /** The only node-level view-model: it shows the selected node. */
  readonly inspector: ComponentVMOf<GraphNode<N> | null>;

  constructor(name: string, graph: GraphModel<N, E>, hub: IMessageHub, dispatcher: IDispatcher) {
    const expanded = new Set<string>();
    super({
      name,
      model: { graph, expanded, visible: visibleGraph(graph, expanded), selected: null },
      hub,
      dispatcher,
      // The inspector follows the selection. When a subscriber changes the
      // model again, this runs once, for the last change.
      onModelChanged: (state) => {
        this.inspector.model = state.graph.nodes.find((node) => node.id === state.selected) ?? null;
      },
    });
    this.inspector = this.ownMember(
      new ComponentVMOf<GraphNode<N> | null>({
        name: `${name}.inspector`,
        model: null,
        hub,
        dispatcher,
      }),
    );
  }

  toggleGroup(group: string): void {
    const expanded = new Set(this.model.expanded);
    if (!expanded.delete(group)) expanded.add(group);
    this.model = { ...this.model, expanded, visible: visibleGraph(this.model.graph, expanded) };
  }

  /** Selects a node of the graph. Null or an unknown id clears the selection. */
  selectNode(id: string | null): void {
    const selected = this.model.graph.nodes.some((node) => node.id === id) ? id : null;
    if (selected !== this.model.selected) this.model = { ...this.model, selected };
  }

  /** An edit replaces the whole graph. It clears the selection of a removed node. */
  replaceGraph(graph: GraphModel<N, E>): void {
    const { expanded, selected } = this.model;
    this.model = {
      graph,
      expanded,
      visible: visibleGraph(graph, expanded),
      selected: graph.nodes.some((node) => node.id === selected) ? selected : null,
    };
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    this._transitionChildren([this.inspector], true);
  }

  protected override _onDestruct(): void {
    this._transitionChildren([this.inspector], false, () => super._onDestruct());
  }
}
// docs-snippet:end node-graph

interface Layer {
  readonly kind: string;
}

const node = (id: string, parent: string | null = null): GraphNode<Layer> => ({
  id,
  parent,
  data: { kind: id },
});
const edge = (id: string, source: string, target: string): GraphEdge<null> => ({
  id,
  source,
  target,
  data: null,
});

// Group g holds a and b. Group outer holds group inner, which holds c.
const sample: GraphModel<Layer, null> = {
  nodes: [
    node("in"),
    node("g"),
    node("a", "g"),
    node("b", "g"),
    node("outer"),
    node("inner", "outer"),
    node("c", "inner"),
    node("out"),
  ],
  edges: [
    edge("e1", "in", "a"),
    edge("e2", "a", "b"),
    edge("e3", "in", "b"),
    edge("e4", "b", "c"),
    edge("e5", "c", "out"),
  ],
};
const without = (graph: GraphModel<Layer, null>, id: string): GraphModel<Layer, null> => ({
  ...graph,
  nodes: graph.nodes.filter((other) => other.id !== id),
});
const build = (graph: GraphModel<Layer, null> = sample, hub: IMessageHub = new MessageHub()) =>
  new GraphViewVM("network", graph, hub, NullDispatcher.INSTANCE);

/** The model changes and the inspector changes of `vm`, in order. */
function record(vm: GraphViewVM<Layer, null>): string[] {
  const changes: string[] = [];
  vm.propertyChanged.subscribe((name) => changes.push(`graph ${name}`));
  vm.inspector.propertyChanged.subscribe((name) => changes.push(`inspector ${name}`));
  return changes;
}

describe("node-graph recipe", () => {
  it("moves, hides and merges edges, and hides groups inside a collapsed group", () => {
    const view = visibleGraph(sample, new Set());
    expect(view.nodes).toEqual(["in", "g", "outer", "out"]);
    expect(view.edges).toEqual([
      { source: "in", target: "g", members: ["e1", "e3"] },
      { source: "g", target: "outer", members: ["e4"] },
      { source: "outer", target: "out", members: ["e5"] },
    ]);
    const open = visibleGraph(sample, new Set(["g"]));
    expect(open.edges.map((drawn) => drawn.members)).toEqual([["e1"], ["e2"], ["e3"], ["e4"], ["e5"]]);
    expect(visibleGraph(sample, new Set(["inner"])).nodes).toEqual(["in", "g", "outer", "out"]);
    expect(visibleGraph(sample, new Set(["outer", "inner"])).nodes).toEqual([
      "in",
      "g",
      "outer",
      "inner",
      "c",
      "out",
    ]);
  });

  it("draws a self-loop of a shown node and hides one inside a collapsed group", () => {
    const loops: GraphModel<Layer, null> = {
      nodes: [node("r"), node("g"), node("a", "g")],
      edges: [edge("r", "r", "r"), edge("a", "a", "a"), edge("up", "a", "g"), edge("down", "g", "a")],
    };
    expect(visibleGraph(loops, new Set()).edges.map((drawn) => drawn.members)).toEqual([["r"]]);
    expect(visibleGraph(loops, new Set(["g"])).edges.map((drawn) => drawn.members)).toEqual([
      ["r"],
      ["a"],
      ["up"],
      ["down"],
    ]);
  });

  it("draws only edges between nodes of the graph, and keeps a node without its parent", () => {
    const partial: GraphModel<Layer, null> = {
      nodes: [node("a", "missing"), node("b")],
      edges: [edge("ab", "a", "b"), edge("ghost", "b", "gone"), edge("ghost2", "gone", "b")],
    };
    expect(visibleGraph(partial, new Set())).toEqual({
      nodes: ["a", "b"],
      edges: [{ source: "a", target: "b", members: ["ab"] }],
    });
    // Removing a node leaves edge e5 without a target. It must not be drawn.
    const view = visibleGraph(without(sample, "out"), new Set());
    const ends = view.edges.flatMap(({ source, target }) => [source, target]);
    expect(ends.every((id) => view.nodes.includes(id))).toBe(true);
  });

  it("refuses a parent cycle before any change", () => {
    const cycle: GraphModel<Layer, null> = { nodes: [node("a", "b"), node("b", "a")], edges: [] };
    const self: GraphModel<Layer, null> = { nodes: [node("a", "a")], edges: [] };
    expect(() => build(cycle)).toThrow("parent cycle");
    expect(() => visibleGraph(self, new Set())).toThrow("parent cycle");
    const vm = build();
    const changes = record(vm);
    const before = vm.model;
    expect(() => vm.replaceGraph(cycle)).toThrow("parent cycle");
    expect(vm.model).toBe(before);
    expect(changes).toEqual([]);
    vm.dispose();
  });

  it("publishes one change per operation and keeps the projection on a selection", () => {
    const vm = build();
    vm.construct();
    const changes = record(vm);
    vm.toggleGroup("g");
    expect(vm.model.visible.nodes).toHaveLength(6);
    expect(changes.splice(0)).toEqual(["graph model"]);

    const { visible } = vm.model;
    vm.selectNode("a");
    expect(vm.model.visible).toBe(visible); // a selection does not project again
    expect(vm.inspector.model?.id).toBe("a");
    expect(changes.splice(0)).toEqual(["graph model", "inspector model"]);
    vm.selectNode("a");
    expect(changes).toEqual([]);

    vm.selectNode("unknown");
    expect([vm.model.selected, vm.inspector.model]).toEqual([null, null]);
    expect(changes.splice(0)).toEqual(["graph model", "inspector model"]);
    vm.toggleGroup("g");
    expect(vm.model.visible.nodes).toHaveLength(4);
    vm.dispose();
  });

  it("follows the selected node through edits and an undo", () => {
    const vm = build();
    vm.construct();
    vm.toggleGroup("g");
    vm.selectNode("out");
    const changes = record(vm);
    const renamed: GraphModel<Layer, null> = {
      ...sample,
      nodes: sample.nodes.map((old) => (old.id === "out" ? { ...old, data: { kind: "sink" } } : old)),
    };
    vm.replaceGraph(renamed);
    expect(vm.inspector.model?.data.kind).toBe("sink");
    expect(changes.splice(0)).toEqual(["graph model", "inspector model"]);

    vm.replaceGraph(without(renamed, "out"));
    expect([vm.model.selected, vm.inspector.model]).toEqual([null, null]);
    expect(changes.splice(0)).toEqual(["graph model", "inspector model"]);

    vm.replaceGraph(renamed); // undo: the earlier graph comes back, the group stays open
    expect(vm.model.visible.nodes).toEqual(["in", "g", "a", "b", "outer", "out"]);
    expect(changes).toEqual(["graph model"]);
    vm.dispose();
  });

  it("ends on the last selection when a subscriber selects during a change", () => {
    const vm = build();
    vm.construct();
    let nested = false;
    vm.propertyChanged.subscribe(() => {
      if (nested) return;
      nested = true;
      vm.selectNode("out");
    });
    vm.selectNode("in");
    expect([vm.model.selected, vm.inspector.model?.id]).toEqual(["out", "out"]);
    vm.dispose();
  });

  it("drives one inspector through the lifecycle and disposes it once", () => {
    const vm = build();
    const { inspector } = vm;
    const statuses: ConstructionStatus[] = [];
    inspector.propertyChanged.subscribe((name) => {
      if (name === "status") statuses.push(inspector.status);
    });
    vm.construct();
    vm.destruct();
    vm.construct();
    vm.selectNode("in");
    expect(vm.inspector).toBe(inspector);
    vm.dispose();
    vm.dispose();
    expect(statuses.filter((status) => status === ConstructionStatus.Constructed)).toHaveLength(2);
    expect(statuses.filter((status) => status === ConstructionStatus.Disposed)).toHaveLength(1);
    vm.toggleGroup("g");
    vm.selectNode("out");
    vm.replaceGraph(without(sample, "in"));
    expect([vm.model.selected, vm.model.expanded.size]).toEqual(["in", 0]); // no effect
    const unused = build();
    unused.dispose();
    expect(unused.inspector.status).toBe(ConstructionStatus.Disposed);
  });

  it("projects 10,000 nodes with two view-models", () => {
    const nodes: GraphNode<Layer>[] = [];
    const edges: GraphEdge<null>[] = [];
    for (let g = 0; g < 100; g += 1) {
      nodes.push(node(`g${g}`));
      for (let i = 0; i < 99; i += 1) nodes.push(node(`g${g}.n${i}`, `g${g}`));
      for (let i = 1; i < 99; i += 1) edges.push(edge(`g${g}.e${i}`, `g${g}.n${i - 1}`, `g${g}.n${i}`));
      if (g > 0) edges.push(edge(`link${g}`, `g${g - 1}.n98`, `g${g}.n0`));
    }
    const hub = new MessageHub();
    const senders = new Set<string>();
    hub.messages.subscribe((message) => senders.add(message.senderName));
    const vm = build({ nodes, edges }, hub);
    vm.construct();
    const size = (): number[] => [vm.model.visible.nodes.length, vm.model.visible.edges.length];
    expect([nodes.length, ...size()]).toEqual([10_000, 100, 99]);
    vm.toggleGroup("g5");
    expect(size()).toEqual([199, 99 + 98]);
    vm.selectNode("g5.n7");
    expect([...senders].sort()).toEqual(["network", "network.inspector"]);
    vm.dispose();
  });
});
