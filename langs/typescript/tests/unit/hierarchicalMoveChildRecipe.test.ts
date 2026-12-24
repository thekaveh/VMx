/**
 * Executable form of the sibling-reorder recipe in
 * docs/content/primitives/viewmodel-families/hierarchical-family.md (#1655).
 * No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  HierarchicalVM,
  MessageHub,
  RxDispatcher,
  TreeSelection,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

class FolderVM extends HierarchicalVM<string, FolderVM> {
  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model: name, hub, dispatcher, childrenFactory: () => [] });
  }
}

// docs-snippet:start move-child
/**
 * Moves `child` to `toIndex` among its siblings. A node only appends a child
 * (ADR-0432), so the siblings from the first changed position on are removed
 * and added back in the new order. A removal clears a selection at or below
 * a removed node, so the node that was current is selected again.
 */
function moveChild<T extends HierarchicalVM<unknown, T>>(
  parent: T,
  child: T,
  toIndex: number,
  selection?: TreeSelection<T>,
): void {
  const before = [...parent.children];
  const order = before.filter((node) => node !== child);
  if (order.length === before.length) throw new Error("child is not a child of parent");
  if (!Number.isInteger(toIndex) || toIndex < 0 || toIndex > order.length) {
    throw new RangeError(`toIndex ${toIndex} is outside 0..${order.length}`);
  }
  order.splice(toIndex, 0, child);
  const first = order.findIndex((node, index) => node !== before[index]);
  if (first < 0) return;
  const current = selection?.current ?? null;
  const tail = order.slice(first);
  for (const node of tail) parent.removeChild(node);
  for (const node of tail) parent.addChild(node);
  if (selection !== undefined && current !== null && selection.current === null &&
    selection.canSelect(current)) {
    selection.select(current);
  }
}
// docs-snippet:end move-child

describe("hierarchical move-child recipe", () => {
  function setup() {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const root = new FolderVM("root", hub, dispatcher);
    const [a, b, c] = ["a", "b", "c"].map((name) => new FolderVM(name, hub, dispatcher)) as [
      FolderVM, FolderVM, FolderVM,
    ];
    for (const node of [a, b, c]) root.addChild(node);
    const selection = new TreeSelection<FolderVM>(root);
    const names = (): string[] => root.children.map((node) => node.model);
    return { hub, root, a, b, c, selection, names };
  }

  it("moves a node to the front and keeps the selection", () => {
    const { root, c, selection, names } = setup();
    selection.select(c);
    const seen: (string | null)[] = [];
    selection.currentChanged.subscribe((node) => seen.push(node?.model ?? null));
    moveChild(root, c, 0, selection);
    expect(names()).toEqual(["c", "a", "b"]);
    expect(selection.current).toBe(c);
    expect(seen).toEqual([null, "c"]);
  });

  it("re-selects a moved current node and a current node below it", () => {
    const { hub, root, a, b, selection, names } = setup();
    const leaf = new FolderVM("leaf", hub, RxDispatcher.immediate());
    a.addChild(leaf);
    selection.select(leaf);
    moveChild(root, a, 2, selection);
    expect(names()).toEqual(["b", "c", "a"]);
    expect(selection.current).toBe(leaf);
    selection.select(b);
    moveChild(root, b, 1, selection);
    expect(names()).toEqual(["c", "b", "a"]);
    expect(selection.current).toBe(b);
  });

  it("checks the index before it changes anything", () => {
    const { root, a, b, names } = setup();
    expect(() => moveChild(root, a, 3)).toThrow(RangeError);
    expect(() => moveChild(a, b, 0)).toThrow("child is not a child of parent");
    moveChild(root, a, 0);
    expect(names()).toEqual(["a", "b", "c"]);
  });

  it("leaves the status and the parent of each moved node alone", () => {
    const { root, a, b, c, names } = setup();
    for (const node of [root, a, b, c]) node.construct();
    moveChild(root, c, 0);
    expect(names()).toEqual(["c", "a", "b"]);
    for (const node of [a, b, c]) {
      expect(node.isConstructed).toBe(true);
      expect(node.parent).toBe(root);
    }
  });
});
