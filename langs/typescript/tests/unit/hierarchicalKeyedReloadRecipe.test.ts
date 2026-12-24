/**
 * Executable form of the keyed-reload recipe in
 * docs/content/primitives/viewmodel-families/hierarchical-family.md (#1657).
 * No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ConstructionStatus,
  HierarchicalVM,
  MessageHub,
  RxDispatcher,
  TreeSelection,
  type IDispatcher,
  type IMessage,
  type IMessageHub,
} from "../../src/index.js";

interface FolderRecord {
  readonly id: string;
  readonly parentId: string | null;
  readonly title: string;
}

class FolderVM extends HierarchicalVM<string, FolderVM> {
  #title: string;

  constructor(id: string, title: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model: id, hub, dispatcher, childrenFactory: () => [] });
    this.#title = title;
  }

  get title(): string {
    return this.#title;
  }

  set title(value: string) {
    if (value === this.#title) return;
    this.#title = value;
    this._notifyPropertyChanged("title");
  }
}

// docs-snippet:start keyed-reload
/**
 * Keeps one node per key below `root` and applies a full snapshot of records
 * in place (ADR-0434). A known key keeps its node and is updated; a changed
 * parent key moves the node; an unknown key creates a node; a missing key
 * removes its node and disposes it. A record whose parent key is not in the
 * snapshot is detached and kept. New siblings append at the end, and siblings
 * keep their order. Each key appears once in a snapshot.
 */
class KeyedFolderTree {
  readonly #nodes = new Map<string, FolderVM>();

  constructor(
    private readonly root: FolderVM,
    private readonly create: (record: FolderRecord) => FolderVM,
  ) {}

  get(id: string): FolderVM | undefined {
    return this.#nodes.get(id);
  }

  apply(records: readonly FolderRecord[]): void {
    // 1. Order the records from the top down, before any change. A parent is
    //    placed first, so a node never moves below its own descendant, also
    //    when a parent and a child change places.
    const present = new Set(records.map((record) => record.id));
    const order: FolderRecord[] = [];
    const children = new Map<string, FolderRecord[]>();
    for (const record of records) {
      const siblings = record.parentId === null ? undefined : children.get(record.parentId);
      if (record.parentId === null || !present.has(record.parentId)) order.push(record);
      else if (siblings === undefined) children.set(record.parentId, [record]);
      else siblings.push(record);
    }
    // The loop also reaches the records that it appends.
    for (const record of order) {
      for (const child of children.get(record.id) ?? []) order.push(child);
    }
    if (order.length !== records.length) throw new Error("the snapshot has a parent cycle");
    // 2. Create, update and place each node. `addChild` does nothing when the
    //    node already has this parent, and it moves a node that has another one.
    for (const record of order) {
      let node = this.#nodes.get(record.id);
      if (node === undefined) this.#nodes.set(record.id, (node = this.create(record)));
      else node.title = record.title;
      if (record.parentId === null) this.root.addChild(node);
      else if (present.has(record.parentId)) this.#nodes.get(record.parentId)!.addChild(node);
      else node.parent?.removeChild(node);
    }
    // 3. Detach every missing node first, then dispose them, so no removal
    //    runs on a disposed parent.
    const gone = [...this.#nodes].filter(([id]) => !present.has(id));
    for (const [, node] of gone) node.parent?.removeChild(node);
    for (const [id, node] of gone) {
      node.dispose();
      this.#nodes.delete(id);
    }
  }
}
// docs-snippet:end keyed-reload

describe("hierarchical keyed-reload recipe", () => {
  function setup() {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const root = new FolderVM("root", "Root", hub, dispatcher);
    const tree = new KeyedFolderTree(
      root,
      (record) => new FolderVM(record.id, record.title, hub, dispatcher),
    );
    const selection = new TreeSelection<FolderVM>(root);
    const ids = (node: FolderVM): string[] => node.children.map((child) => child.model);
    return { hub, root, tree, selection, ids };
  }

  const first: FolderRecord[] = [
    { id: "c", parentId: "a", title: "C" },
    { id: "a", parentId: null, title: "A" },
    { id: "b", parentId: null, title: "B" },
  ];

  it("builds the tree from out-of-order records", () => {
    const { root, tree, ids } = setup();
    tree.apply(first);
    expect(ids(root)).toEqual(["a", "b"]);
    expect(tree.get("c")!.parent).toBe(tree.get("a"));
  });

  it("keeps instances and the selection, moves, adds and removes", () => {
    const { root, tree, selection, ids } = setup();
    tree.apply(first);
    const [a, b, c] = ["a", "b", "c"].map((id) => tree.get(id)!) as [FolderVM, FolderVM, FolderVM];
    selection.select(c);
    tree.apply([
      { id: "b", parentId: null, title: "B2" },
      { id: "c", parentId: "b", title: "C" },
      { id: "d", parentId: null, title: "D" },
    ]);
    expect(ids(root)).toEqual(["b", "d"]);
    expect(tree.get("b")).toBe(b);
    expect(b.title).toBe("B2");
    expect(tree.get("c")).toBe(c);
    expect(c.parent).toBe(b);
    expect(selection.current).toBe(c);
    expect(a.parent).toBeNull();
    expect(a.status).toBe(ConstructionStatus.Disposed);
    expect(tree.get("a")).toBeUndefined();
    selection.select(tree.get("d")!);
    tree.apply([{ id: "b", parentId: null, title: "B2" }]);
    expect(selection.current).toBeNull();
    expect(c.status).toBe(ConstructionStatus.Disposed);
  });

  it("publishes nothing for an unchanged snapshot", () => {
    const { hub, tree } = setup();
    tree.apply(first);
    const seen: IMessage[] = [];
    const subscription = hub.messages.subscribe((message) => seen.push(message));
    tree.apply(first);
    subscription.unsubscribe();
    expect(seen).toEqual([]);
  });

  it("lets a parent and a child change places and keeps the selection", () => {
    const { root, tree, selection, ids } = setup();
    tree.apply(first);
    const [a, c] = [tree.get("a")!, tree.get("c")!];
    selection.select(a);
    tree.apply([
      { id: "a", parentId: "c", title: "A" },
      { id: "b", parentId: null, title: "B" },
      { id: "c", parentId: null, title: "C" },
    ]);
    expect(ids(root)).toEqual(["b", "c"]);
    expect(ids(c)).toEqual(["a"]);
    expect(tree.get("a")).toBe(a);
    expect(selection.current).toBe(a);
  });

  it("refuses a snapshot with a parent cycle before it changes anything", () => {
    const { root, tree, ids } = setup();
    tree.apply(first);
    const cycle: FolderRecord[] = [
      { id: "a", parentId: "b", title: "A2" },
      { id: "b", parentId: "a", title: "B2" },
      { id: "d", parentId: null, title: "D" },
    ];
    expect(() => tree.apply(cycle)).toThrow("parent cycle");
    expect(ids(root)).toEqual(["a", "b"]);
    expect(tree.get("a")!.title).toBe("A");
    expect(tree.get("d")).toBeUndefined();
  });

  it("detaches and keeps a node whose parent key is not in the snapshot", () => {
    const { tree } = setup();
    tree.apply(first);
    const c = tree.get("c")!;
    tree.apply([
      { id: "b", parentId: null, title: "B" },
      { id: "c", parentId: "a", title: "C" },
    ]);
    expect(tree.get("c")).toBe(c);
    expect(c.parent).toBeNull();
    expect(c.status).not.toBe(ConstructionStatus.Disposed);
  });
});
