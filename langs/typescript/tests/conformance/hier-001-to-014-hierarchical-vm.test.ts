// HIER-001..HIER-014 conformance tests — VMx absorption audit Stage 2 (HierarchicalVM).
// See spec/18-hierarchical-vm.md and ADR-0028.

import { describe, expect, it } from "vitest";

import {
  ConstructionStatusChangedMessage,
  declareCapabilities,
  ExpandableState,
  HierarchicalVM,
  ModeledCrudCommands,
  PropertyChangedMessage,
  SearchableState,
  TreeStructureChangedMessage,
  ViewModelType,
  walk,
  walkExpanded,
} from "../../src/index.js";
import type { HierarchicalVMOptions } from "../../src/index.js";
import type { IMessageHub } from "../../src/services/messageHub.js";
import type { IDispatcher } from "../../src/services/dispatcher.js";
import { ConstructionStatus } from "../../src/lifecycle/status.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

// ---------------------------------------------------------------------------
// Shared test helpers
// ---------------------------------------------------------------------------

interface MyModel {
  value: string;
}

function makeModel(value = "m"): MyModel {
  return { value };
}

class MyNode extends HierarchicalVM<MyModel, MyNode> {
  constructor(
    opts: Partial<HierarchicalVMOptions<MyModel, MyNode>> & {
      model?: MyModel;
    } = {},
  ) {
    super({
      model: opts.model ?? makeModel(),
      childrenFactory: opts.childrenFactory ?? (() => []),
      ...(opts.hub !== undefined ? { hub: opts.hub } : {}),
      ...(opts.dispatcher !== undefined ? { dispatcher: opts.dispatcher } : {}),
      ...(opts.name !== undefined ? { name: opts.name } : {}),
      ...(opts.hint !== undefined ? { hint: opts.hint } : {}),
      ...(opts.eagerChildren !== undefined ? { eagerChildren: opts.eagerChildren } : {}),
    });
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

function leafNode(
  hub?: IMessageHub,
  dispatcher?: IDispatcher,
  name?: string,
): MyNode {
  return new MyNode({
    ...(hub !== undefined ? { hub } : {}),
    ...(dispatcher !== undefined ? { dispatcher } : {}),
    ...(name !== undefined ? { name } : {}),
  });
}

function parentNode(
  children: MyNode[],
  hub?: IMessageHub,
  eagerChildren = false,
): MyNode {
  return new MyNode({
    childrenFactory: () => children,
    ...(hub !== undefined ? { hub } : {}),
    eagerChildren,
  });
}

// ---------------------------------------------------------------------------
// HIER-001 — Recursive generic constraint compiles
// ---------------------------------------------------------------------------

describe("HIER-001", () => {
  it("Recursive generic constraint compiles per flavor", () => {
    const node = new MyNode();
    expect(node).not.toBeNull();
    expect(node.isRoot).toBe(true);
    expect(node.depth).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// HIER-002 — Parent is null for root, non-null for non-root
// ---------------------------------------------------------------------------

describe("HIER-002", () => {
  it("Parent is null for root, non-null for non-root", () => {
    const child = leafNode();
    const root = parentNode([child]);

    // Force materialization.
    void root.children;

    expect(root.parent).toBeNull();
    expect(child.parent).toBe(root);
  });
});

// ---------------------------------------------------------------------------
// HIER-003 — Depth derivation
// ---------------------------------------------------------------------------

describe("HIER-003", () => {
  it("Depth derivation — root is 0, child is parent + 1", () => {
    const grandchild = leafNode();
    const child = parentNode([grandchild]);
    const root = parentNode([child]);

    void root.children;
    void child.children;

    expect(root.depth).toBe(0);
    expect(child.depth).toBe(1);
    expect(grandchild.depth).toBe(2);
  });
});

// ---------------------------------------------------------------------------
// HIER-004 — Path materialization and cache identity
// ---------------------------------------------------------------------------

describe("HIER-004", () => {
  it("Path materialization — returns root-first snapshot; cached until reparent", () => {
    const hub = makeHub();
    const grandchild = leafNode(hub);
    const child = parentNode([grandchild], hub);
    const root = parentNode([child], hub);

    void root.children;
    void child.children;

    // 1. Correct path contents.
    const path = grandchild.path;
    expect(path).toEqual([root, child, grandchild]);

    // 2. Same array returned on second call (cached).
    expect(grandchild.path).toBe(path);

    // 3. After reparent, path is recomputed.
    const newRoot = leafNode(hub);
    newRoot.addChild(grandchild);
    expect(grandchild.path).not.toBe(path);
    expect(grandchild.path).toEqual([newRoot, grandchild]);
  });
});

// ---------------------------------------------------------------------------
// HIER-005 — IsLeaf and IsRoot derivation
// ---------------------------------------------------------------------------

describe("HIER-005", () => {
  it("IsLeaf and IsRoot derivation match Parent/Children state", () => {
    const leaf = leafNode();
    const root = parentNode([leaf]);

    void root.children;

    expect(root.isRoot).toBe(true);
    expect(root.isLeaf).toBe(false);
    expect(leaf.isRoot).toBe(false);
    expect(leaf.isLeaf).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// HIER-006 — IsFirst and IsLast position predicates
// ---------------------------------------------------------------------------

describe("HIER-006", () => {
  it("IsFirst and IsLast position predicates", () => {
    const c1 = leafNode();
    const c2 = leafNode();
    const c3 = leafNode();
    const root = parentNode([c1, c2, c3]);

    void root.children;

    expect(c1.isFirst).toBe(true);
    expect(c1.isLast).toBe(false);
    expect(c2.isFirst).toBe(false);
    expect(c2.isLast).toBe(false);
    expect(c3.isFirst).toBe(false);
    expect(c3.isLast).toBe(true);

    // Root has no parent so both false.
    expect(root.isFirst).toBe(false);
    expect(root.isLast).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// HIER-007 — Default lazy child loading
// ---------------------------------------------------------------------------

describe("HIER-007", () => {
  it("Default lazy child loading — children factory not called until first access", () => {
    let factoryInvoked = false;

    const node = new MyNode({
      childrenFactory: () => {
        factoryInvoked = true;
        return [leafNode()];
      },
    });

    expect(factoryInvoked).toBe(false);

    void node.children;
    expect(factoryInvoked).toBe(true);

    factoryInvoked = false;
    void node.children;
    expect(factoryInvoked).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// HIER-008 — Eager child loading via eagerChildren option
// ---------------------------------------------------------------------------

describe("HIER-008", () => {
  it("Eager child loading via eagerChildren constructor option", () => {
    // Factory records invocations per node. Tree is three levels deep:
    // root -> [mid] -> [leafA, leafB].
    const invocations: string[] = [];
    const node = (name: string, kids: () => MyNode[]): MyNode =>
      new MyNode({
        name,
        eagerChildren: true,
        childrenFactory: () => {
          invocations.push(name);
          return kids();
        },
      });

    const leafA = node("leafA", () => []);
    const leafB = node("leafB", () => []);
    const mid = node("mid", () => [leafA, leafB]);
    const root = node("root", () => [mid]);

    expect(invocations).toEqual([]);

    root.construct();

    // Factory invoked for every node in the tree without any explicit
    // `children` access by the test.
    expect([...invocations].sort()).toEqual(["leafA", "leafB", "mid", "root"]);
    for (const n of [root, mid, leafA, leafB]) {
      expect(n.status).toBe(ConstructionStatus.Constructed);
    }

    // Reading children now returns the materialized nodes without
    // re-invoking any factory.
    expect(root.children).toEqual([mid]);
    expect(mid.children).toEqual([leafA, leafB]);
    expect(invocations).toHaveLength(4);
  });
});

// ---------------------------------------------------------------------------
// HIER-009 — Depth-first construction order
// ---------------------------------------------------------------------------

describe("HIER-009", () => {
  it("Depth-first construction order — deepest node reaches Constructed first", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const order: string[] = [];

    hub.messages.subscribe({
      next: (m: unknown) => {
        if (
          m instanceof ConstructionStatusChangedMessage &&
          m.status === ConstructionStatus.Constructed
        ) {
          order.push(m.senderName);
        }
      },
    });

    const grandchild = new MyNode({
      hub,
      dispatcher,
      name: "grandchild",
      eagerChildren: true,
    });
    const child = new MyNode({
      childrenFactory: () => [grandchild],
      hub,
      dispatcher,
      name: "child",
      eagerChildren: true,
    });
    const root = new MyNode({
      childrenFactory: () => [child],
      hub,
      dispatcher,
      name: "root",
      eagerChildren: true,
    });

    root.construct();

    expect(order).toEqual(["grandchild", "child", "root"]);
  });
});

// ---------------------------------------------------------------------------
// HIER-010 — PropertyChangedMessage on Parent change
// ---------------------------------------------------------------------------

describe("HIER-010", () => {
  it("PropertyChangedMessage on parent change", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();

    const propMsgs: PropertyChangedMessage<unknown>[] = [];
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (m instanceof PropertyChangedMessage) propMsgs.push(m);
      },
    });

    const child = new MyNode({ hub, dispatcher });
    const parentVm = new MyNode({ hub, dispatcher });

    parentVm.addChild(child);

    const parentMsg = propMsgs.find(
      (m) => m.propertyName === "parent" && m.sender === child,
    );
    expect(parentMsg).toBeDefined();
  });
});

// ---------------------------------------------------------------------------
// HIER-011 — TreeStructureChangedMessage on structural mutations
// ---------------------------------------------------------------------------

describe("HIER-011", () => {
  it("TreeStructureChangedMessage on add / remove / reparent", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();

    const treeMsgs: TreeStructureChangedMessage<unknown, unknown>[] = [];
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (m instanceof TreeStructureChangedMessage) treeMsgs.push(m);
      },
    });

    const parentVm = new MyNode({ hub, dispatcher });
    const child = new MyNode({ hub, dispatcher });

    // Add
    parentVm.addChild(child);
    expect(treeMsgs).toHaveLength(1);
    const addMsg = treeMsgs[0]!;
    expect(addMsg.change).toBe("added");
    expect(addMsg.sender).toBe(parentVm);
    expect(addMsg.affected).toBe(child);
    expect(addMsg.index).toBe(0);

    treeMsgs.length = 0;

    // Remove
    parentVm.removeChild(child);
    expect(treeMsgs).toHaveLength(1);
    const remMsg = treeMsgs[0]!;
    expect(remMsg.change).toBe("removed");
    expect(remMsg.index).toBe(0);

    // Remove a node that is not a child: no message and no change.
    parentVm.addChild(child);
    treeMsgs.length = 0;
    parentVm.removeChild(new MyNode({ hub, dispatcher }));
    expect(treeMsgs).toHaveLength(0);
    expect(parentVm.children).toEqual([child]);

    // Reparent
    const newParent = new MyNode({ hub, dispatcher });
    newParent.reparentChild(child);
    expect(treeMsgs).toHaveLength(1);
    const repMsg = treeMsgs[0]!;
    expect(repMsg.change).toBe("reparented");
    expect(repMsg.sender).toBe(newParent);
    expect(repMsg.affected).toBe(child);
    expect(repMsg.index).toBe(-1);
  });
});

// ---------------------------------------------------------------------------
// HIER-049 — structure messages follow the order of the tree changes
// ---------------------------------------------------------------------------

/** The structure messages a receiver publishes on its own hub, in publish order. */
function recordStructure(
  hub: IMessageHub,
  receiver: MyNode,
): TreeStructureChangedMessage<unknown, unknown>[] {
  const msgs: TreeStructureChangedMessage<unknown, unknown>[] = [];
  hub.messages.subscribe({
    next: (m: unknown) => {
      if (m instanceof TreeStructureChangedMessage && m.sender === receiver) {
        msgs.push(m);
      }
    },
  });
  return msgs;
}

/** The Parent PropertyChangedMessages a hub carries, in publish order. */
function recordParentMessages(hub: IMessageHub): PropertyChangedMessage<unknown>[] {
  const msgs: PropertyChangedMessage<unknown>[] = [];
  hub.messages.subscribe({
    next: (m: unknown) => {
      if (m instanceof PropertyChangedMessage && m.propertyName === "parent") {
        msgs.push(m);
      }
    },
  });
  return msgs;
}

/** True when m is the Parent PropertyChangedMessage of child. */
function isParentMessageOf(m: unknown, child: MyNode): boolean {
  return (
    m instanceof PropertyChangedMessage &&
    m.propertyName === "parent" &&
    m.sender === child
  );
}

/**
 * Replays the structure messages on a copy of the receiver's children, as a
 * mirror does (Added inserts at Index, Removed deletes at Index, Reparented
 * appends), and asserts the mirror equals Children. An index outside the list
 * fails the test and names every message.
 */
function expectMirrorMatchesChildren(
  receiver: MyNode,
  before: readonly MyNode[],
  msgs: TreeStructureChangedMessage<unknown, unknown>[],
): void {
  const trace = msgs
    .map((m) => `${m.change}(${(m.affected as MyNode).name}, ${m.index})`)
    .join(", ");
  const mirror = [...before];
  for (const m of msgs) {
    const node = m.affected as MyNode;
    if (m.change === "reparented") {
      mirror.push(node);
    } else if (m.change === "added" && m.index >= 0 && m.index <= mirror.length) {
      mirror.splice(m.index, 0, node);
    } else if (m.change === "removed" && m.index >= 0 && m.index < mirror.length) {
      mirror.splice(m.index, 1);
    } else {
      throw new Error(
        `index ${m.index} is out of range for ${m.change}; messages: [${trace}]`,
      );
    }
  }
  expect(mirror.map((n) => n.name), `messages: [${trace}]`).toEqual(
    receiver.children.map((n) => n.name),
  );
}

describe("HIER-049", () => {
  it("add: a Parent subscriber that removes the child during AddChild", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const root = new MyNode({ hub, dispatcher, name: "root" });
    const child = new MyNode({ hub, dispatcher, name: "child" });
    const structure = recordStructure(hub, root);
    const parents = recordParentMessages(hub);
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (isParentMessageOf(m, child) && child.parent === root) {
          root.removeChild(child);
        }
      },
    });

    const before = [...root.children];
    root.addChild(child);

    expectMirrorMatchesChildren(root, before, structure);
    expect(structure).toHaveLength(2); // Added, then the nested Removed
    expect(parents).toHaveLength(2); // the add's Parent, then the nested one
  });

  it("remove: a Parent subscriber that adds another node during RemoveChild", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const root = new MyNode({ hub, dispatcher, name: "root" });
    const a = new MyNode({ hub, dispatcher, name: "a" });
    const b = new MyNode({ hub, dispatcher, name: "b" });
    const c = new MyNode({ hub, dispatcher, name: "c" });
    const d = new MyNode({ hub, dispatcher, name: "d" });
    root.addChild(a);
    root.addChild(b);
    root.addChild(c);
    const structure = recordStructure(hub, root);
    const parents = recordParentMessages(hub);
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (isParentMessageOf(m, a) && a.parent === null) {
          root.addChild(d);
        }
      },
    });

    const before = [...root.children];
    root.removeChild(a);

    expectMirrorMatchesChildren(root, before, structure);
    expect(structure).toHaveLength(2); // Removed a, then the nested Added d
    expect(parents).toHaveLength(2); // a's Parent, then d's Parent
  });

  it("reparent: a Parent subscriber that adds another node to the receiver during ReparentChild", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = new MyNode({ hub, dispatcher, name: "old" });
    const receiver = new MyNode({ hub, dispatcher, name: "new" });
    const x = new MyNode({ hub, dispatcher, name: "x" });
    const e = new MyNode({ hub, dispatcher, name: "e" });
    oldParent.addChild(x);
    const structure = recordStructure(hub, receiver);
    const parents = recordParentMessages(hub);
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (isParentMessageOf(m, x) && x.parent === receiver && e.parent === null) {
          receiver.addChild(e);
        }
      },
    });

    const before = [...receiver.children];
    receiver.reparentChild(x);

    expectMirrorMatchesChildren(receiver, before, structure);
    expect(structure).toHaveLength(2); // Reparented x, then the nested Added e
    expect(parents).toHaveLength(2); // x's Parent, then e's Parent
  });

  it("add with the child on a second hub: a Parent subscriber removes it during AddChild", () => {
    const parentHub = makeHub();
    const childHub = makeHub();
    const dispatcher = makeDispatcher();
    const root = new MyNode({ hub: parentHub, dispatcher, name: "root" });
    const child = new MyNode({ hub: childHub, dispatcher, name: "child" });
    const structure = recordStructure(parentHub, root);
    const parents = recordParentMessages(childHub);
    childHub.messages.subscribe({
      next: (m: unknown) => {
        if (isParentMessageOf(m, child) && child.parent === root) {
          root.removeChild(child);
        }
      },
    });

    const before = [...root.children];
    root.addChild(child);

    expectMirrorMatchesChildren(root, before, structure);
    expect(structure).toHaveLength(2); // Added, then the nested Removed
    expect(parents).toHaveLength(2); // the add's Parent, then the nested one
  });

  it("without re-entry, each plain structural call sends one structure message and one Parent message", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const first = new MyNode({ hub, dispatcher, name: "first" });
    const second = new MyNode({ hub, dispatcher, name: "second" });
    const child = new MyNode({ hub, dispatcher, name: "child" });
    const structure: TreeStructureChangedMessage<unknown, unknown>[] = [];
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (m instanceof TreeStructureChangedMessage) structure.push(m);
      },
    });
    const parents = recordParentMessages(hub);

    const runAlone = (call: () => void): void => {
      structure.length = 0;
      parents.length = 0;
      call();
      expect([structure.length, parents.length]).toEqual([1, 1]);
    };
    runAlone(() => first.addChild(child));
    runAlone(() => second.reparentChild(child));
    runAlone(() => second.removeChild(child));
  });
});

// ---------------------------------------------------------------------------
// HIER-012 — walkExpanded honors ExpandableState lazy boundary
// ---------------------------------------------------------------------------

// ── HIER-012 helper — defined at module scope so it can use class fields ───

class ExpandableHierNode extends HierarchicalVM<MyModel, ExpandableHierNode> {
  readonly #expansion: ExpandableState;

  constructor(
    children: ExpandableHierNode[],
    initiallyExpanded: boolean,
    hub: IMessageHub,
  ) {
    super({
      model: makeModel(),
      childrenFactory: () => children,
      hub,
    });
    this.#expansion = new ExpandableState(initiallyExpanded);
    // Declare IExpandable capability so walkExpanded's hasCapability check passes.
    declareCapabilities(this, "IExpandable");
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get isExpanded(): boolean {
    return this.#expansion.isExpanded;
  }

  expand(): void {
    this.#expansion.expand();
  }

  canExpand(): boolean {
    return this.#expansion.canExpand();
  }
}

describe("HIER-012", () => {
  it("walkExpanded honors lazy boundaries when ExpandableState gate is composed", () => {
    const hub = makeHub();
    const childLeaf = new ExpandableHierNode([], true, hub);
    const root = new ExpandableHierNode([childLeaf], false, hub);

    void root.children; // force materialization

    const walkedCollapsed = [...walkExpanded(root)];
    // Collapsed root itself is yielded; its children are NOT.
    expect(walkedCollapsed).toHaveLength(1);
    expect(walkedCollapsed[0]).toBe(root);

    root.expand();
    const walkedExpanded2 = [...walkExpanded(root)];
    expect(walkedExpanded2).toHaveLength(2); // root + childLeaf
  });
});

// ---------------------------------------------------------------------------
// HIER-013 — Composition with SearchableState filters materialized portion
// ---------------------------------------------------------------------------

/** A HIER-013 node that starts collapsed, so walkExpanded stops at it. */
class CollapsedNode extends MyNode {
  readonly #expansion = new ExpandableState(false);

  constructor(opts: ConstructorParameters<typeof MyNode>[0] = {}) {
    super(opts);
    declareCapabilities(this, "IExpandable");
  }

  get isExpanded(): boolean {
    return this.#expansion.isExpanded;
  }

  expand(): void {
    this.#expansion.expand();
  }

  canExpand(): boolean {
    return this.#expansion.canExpand();
  }
}

describe("HIER-013", () => {
  it("Composition with SearchableState filters materialized portion", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();

    // "cherry" is collapsed and owns a lazy child "bandana", which would
    // match "an" if it were materialized.
    let lazyFactoryRuns = 0;
    const bandana = new MyNode({ model: makeModel("bandana"), hub, dispatcher });
    // "pecan" matches below the expanded "apple", so the search must cover
    // deeper materialized nodes, not only the root's children (#1399).
    const pecan = new MyNode({ model: makeModel("pecan"), hub, dispatcher });
    const apple = new CollapsedNode({
      model: makeModel("apple"),
      hub,
      dispatcher,
      childrenFactory: () => [pecan],
    });
    apple.expand();
    const banana = new MyNode({ model: makeModel("banana"), hub, dispatcher });
    const mango = new MyNode({ model: makeModel("mango"), hub, dispatcher });
    const cherry = new CollapsedNode({
      model: makeModel("cherry"),
      hub,
      dispatcher,
      childrenFactory: () => {
        lazyFactoryRuns++;
        return [bandana];
      },
    });
    const root = parentNode([apple, banana, mango, cherry], hub);

    // The materialized portion comes from the library's expand-aware walk,
    // which descends into the expanded "apple" and stops at the collapsed
    // "cherry" without touching its children.
    const materialized = (): MyNode[] =>
      [...walkExpanded(root)].filter((node) => node !== root) as MyNode[];
    const search = new SearchableState<MyNode>({
      items: materialized,
      predicate: (node, term) =>
        node.model.value.toLowerCase().includes(term.toLowerCase()),
      debounceMs: 0,
    });

    let result: MyNode[] = [];
    search.filtered.subscribe({
      next: (items) => {
        result = [...items] as MyNode[];
      },
    });

    search.searchTerm = "an";
    search.search();

    expect(result).toEqual([pecan, banana, mango]);
    expect(result).not.toContain(bandana);
    expect(lazyFactoryRuns, "search must not materialize lazy children").toBe(0);

    // Non-vacuity: the walk reaches the collapsed node, and its lazy child
    // matches once materialized. The collapsed boundary still hides it.
    expect(materialized()).toContain(cherry);
    expect(lazyFactoryRuns).toBe(0);
    expect([...walk(root)]).toContain(bandana);
    expect(lazyFactoryRuns).toBe(1);
    search.search();
    expect(result).toEqual([pecan, banana, mango]);

    search.dispose();
  });
});

// ---------------------------------------------------------------------------
// HIER-014 — Composition with ModeledCrudCommands mutates the tree
// ---------------------------------------------------------------------------

describe("HIER-014", () => {
  it("Composition with ModeledCrudCommands mutates the tree", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();

    const root = new MyNode({ hub, dispatcher });
    let current: MyNode | null = null;
    const treeMsgs: TreeStructureChangedMessage<unknown, unknown>[] = [];
    hub.messages.subscribe({
      next: (m: unknown) => {
        if (m instanceof TreeStructureChangedMessage) treeMsgs.push(m);
      },
    });

    const crud = new ModeledCrudCommands<MyModel, MyNode>({
      current: () => current,
      createNew: () => {
        const child = new MyNode({
          model: makeModel("created"),
          hub,
          dispatcher,
        });
        root.addChild(child);
        current = child;
      },
      updateCurrent: (_vm) => {
        // no-op for this test
      },
      deleteCurrent: (vm) => {
        root.removeChild(vm);
        current = null;
      },
    });

    // Create
    crud.createNewCommand.execute();
    expect(root.children).toHaveLength(1);
    expect(current).not.toBeNull();
    const created = current as MyNode | null;
    expect(root.children[0]).toBe(created);
    expect(treeMsgs).toHaveLength(1);
    expect(treeMsgs[0]!.change).toBe("added");
    expect(treeMsgs[0]!.sender).toBe(root);
    expect(treeMsgs[0]!.affected).toBe(created);

    treeMsgs.length = 0;

    // Delete
    crud.deleteCurrentCommand.execute();
    expect(root.children).toHaveLength(0);
    expect(current).toBeNull();
    expect(treeMsgs).toHaveLength(1);
    expect(treeMsgs[0]!.change).toBe("removed");
    expect(treeMsgs[0]!.sender).toBe(root);
    expect(treeMsgs[0]!.affected).toBe(created);

    crud.dispose();
  });
});

// ---------------------------------------------------------------------------
// HIER-053 — A node reports the Component view-model type
// ---------------------------------------------------------------------------

/** Declares no `type`, so it reports the value of `HierarchicalVM` (ADR-0465). */
class PlainNode extends HierarchicalVM<string, PlainNode> {}

describe("HIER-053", () => {
  it("a node whose class declares no type reports Component", () => {
    const node = new PlainNode({
      model: "m",
      childrenFactory: () => [],
      hub: makeHub(),
      dispatcher: makeDispatcher(),
    });

    expect(node.type).toBe(ViewModelType.Component);
  });
});
