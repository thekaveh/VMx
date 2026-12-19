/**
 * HIER-050 and HIER-051 — materialized-state reads (spec ch. 18 §4.1, ADR-0337).
 * Neither read calls a children factory, constructs a node or publishes a
 * message; a disposed node answers both.
 */
import { describe, expect, it } from "vitest";
import {
  HierarchicalVM,
  MessageHub,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

interface Model {
  key: string;
}

/** Counts every node constructed, so a read that constructs one is visible. */
let constructed = 0;

class Node extends HierarchicalVM<Model, Node> {
  constructor(
    hub: MessageHub,
    key: string,
    factory: (parent: Node) => Iterable<Node> = () => [],
    eager = false,
  ) {
    super({
      model: { key },
      name: key,
      childrenFactory: factory,
      hub,
      dispatcher: RxDispatcher.immediate(),
      eagerChildren: eager,
    });
    constructed += 1;
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

const keys = (nodes: readonly Node[]): string[] => nodes.map((node) => node.model.key);

describe("HIER-050", () => {
  it("is false for a lazy node until the first Children read, which calls the factory once", () => {
    const hub = new MessageHub();
    let calls = 0;
    const lazy = new Node(hub, "lazy", () => {
      calls += 1;
      return [];
    });
    lazy.construct();

    expect(lazy.isChildrenMaterialized).toBe(false);
    expect(calls).toBe(0);

    expect(lazy.children).toEqual([]);

    expect(lazy.isChildrenMaterialized).toBe(true);
    expect(calls).toBe(1);
  });

  it("is false after InvalidateChildren, and the drop calls no factory", () => {
    const hub = new MessageHub();
    let calls = 0;
    const node = new Node(hub, "node", () => {
      calls += 1;
      return [];
    });
    expect(node.children).toEqual([]);

    node.invalidateChildren();

    expect(node.isChildrenMaterialized).toBe(false);
    expect(calls).toBe(1);
  });

  it("is true for an eager node once construct() has run", () => {
    const hub = new MessageHub();
    const eager = new Node(hub, "eager", () => [], true);

    eager.construct();

    expect(eager.isChildrenMaterialized).toBe(true);
  });

  it("stays false when a hydration is rejected, and the next read calls the factory again", () => {
    const hub = new MessageHub();
    const throwing = new Node(hub, "throws", () => {
      throw new Error("factory failed");
    });
    expect(() => throwing.children).toThrow("factory failed");
    expect(throwing.isChildrenMaterialized).toBe(false);

    let calls = 0;
    const duplicate = new Node(hub, "duplicate", () => {
      calls += 1;
      const twin = new Node(hub, "twin");
      return calls === 1 ? [twin, twin] : [twin];
    });
    expect(() => duplicate.children).toThrow("duplicate child identity");
    expect(duplicate.isChildrenMaterialized).toBe(false);

    expect(duplicate.children).toHaveLength(1);
    expect(calls).toBe(2);
    expect(duplicate.isChildrenMaterialized).toBe(true);
  });
});

describe("HIER-051", () => {
  /**
   * Root R with materialized A (children AA, AB) and unmaterialized B. The
   * returned counter is B's factory call count.
   */
  function sample(hub: MessageHub): { root: Node; a: Node; b: Node; bCalls: () => number } {
    let bCalls = 0;
    const aa = new Node(hub, "AA");
    const ab = new Node(hub, "AB");
    const a = new Node(hub, "A", () => [aa, ab]);
    const b = new Node(hub, "B", () => {
      bCalls += 1;
      return [];
    });
    const root = new Node(hub, "R", () => [a, b]);
    // Identity checks: deep equality on node objects would read B's children.
    expect(root.children).toHaveLength(2);
    expect(root.children[0]).toBe(a);
    expect(root.children[1]).toBe(b);
    expect(a.children).toHaveLength(2);
    expect(a.children[0]).toBe(aa);
    expect(a.children[1]).toBe(ab);
    return { root, a, b, bCalls: () => bCalls };
  }

  it("lists the node, then its materialized descendants in pre-order, without the unmaterialized one", () => {
    const hub = new MessageHub();
    const { root, bCalls } = sample(hub);

    expect(keys(root.materializedSubtree())).toEqual(["R", "A", "AA", "AB", "B"]);
    expect(bCalls()).toBe(0);
  });

  it("calls no factory, constructs no node and publishes no message", () => {
    const hub = new MessageHub();
    const { root, bCalls } = sample(hub);
    const messages: unknown[] = [];
    hub.messages.subscribe({ next: (message: unknown) => messages.push(message) });
    const constructedBefore = constructed;

    expect(root.materializedSubtree()).toHaveLength(5);
    expect(root.isChildrenMaterialized).toBe(true);

    expect(bCalls()).toBe(0);
    expect(constructed).toBe(constructedBefore);
    expect(messages).toEqual([]);
  });

  it("drops the descendants of a node whose child cache was invalidated", () => {
    const hub = new MessageHub();
    const { root, a } = sample(hub);

    a.invalidateChildren();

    expect(keys(root.materializedSubtree())).toEqual(["R", "A", "B"]);
  });

  it("keeps the entries of a list returned before a structural change", () => {
    const hub = new MessageHub();
    const { root, a, b } = sample(hub);
    a.invalidateChildren();
    const before = root.materializedSubtree();

    root.removeChild(b);

    expect(keys(before)).toEqual(["R", "A", "B"]);
    expect(keys(root.materializedSubtree())).toEqual(["R", "A"]);
  });

  it("answers both reads on a disposed node, and lists its disposed descendants", () => {
    const hub = new MessageHub();
    const { root, a } = sample(hub);
    a.dispose();
    root.dispose();

    expect(root.isChildrenMaterialized).toBe(true);
    expect(keys(root.materializedSubtree())).toEqual(["R", "A", "AA", "AB", "B"]);
    expect(a.isChildrenMaterialized).toBe(true);
  });
});
