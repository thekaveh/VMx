import { describe, expect, it } from "vitest";

import {
  BatchAttachRejectionReason,
  HierarchicalVM,
  MissingParentPolicy,
  ViewModelType,
} from "../../src/index.js";

interface Model {
  key: string;
  parentKey: string | null;
}

class Node extends HierarchicalVM<Model, Node> {
  constructor(key: string, parentKey: string | null = null) {
    super({ model: { key, parentKey }, childrenFactory: () => [], name: key });
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

function attach(
  root: Node,
  items: Node[],
  onMissingParent: MissingParentPolicy = MissingParentPolicy.Park,
) {
  return root.attachMany(items, {
    keyOf: (node) => node.model.key,
    parentKeyOf: (node) => node.model.parentKey,
    onMissingParent,
  });
}

describe("HIER-047", () => {
  it("moves a root's parked items to the receiver's structural root on addChild", () => {
    const root = new Node("root");
    const detached = new Node("detached");
    const orphan = new Node("orphan", "parent");
    expect(attach(detached, [orphan]).orphans).toEqual([orphan]);
    expect(detached.parkedAttachCount).toBe(1);

    root.addChild(detached);

    // The detached node's structural root is now root, so both read its list.
    expect(root.parkedAttachCount).toBe(1);
    expect(detached.parkedAttachCount).toBe(1);

    // The move cleared the child's own list, so detaching it again leaves nothing.
    root.removeChild(detached);
    expect(detached.parkedAttachCount).toBe(0);
    expect(root.parkedAttachCount).toBe(1);

    const parent = new Node("parent");
    const result = attach(root, [parent]);
    expect(result.added).toEqual([parent, orphan]);
    expect(orphan.parent).toBe(parent);
    expect(root.parkedAttachCount).toBe(0);
  });

  it("moves a root's parked items to the receiver's structural root on reparentChild", () => {
    const root = new Node("root");
    const detached = new Node("detached");
    const orphan = new Node("orphan", "parent");
    attach(detached, [orphan]);

    root.reparentChild(detached);

    expect(root.parkedAttachCount).toBe(1);
    expect(detached.parkedAttachCount).toBe(1);

    const parent = new Node("parent");
    const result = attach(root, [parent]);
    expect(result.added).toEqual([parent, orphan]);
    expect(orphan.parent).toBe(parent);
    expect(root.parkedAttachCount).toBe(0);
  });

  it("leaves both parked counts unchanged when the attach fails as a cycle", () => {
    const ancestor = new Node("ancestor");
    const receiver = new Node("receiver");
    attach(ancestor, [new Node("x", "missing-x")]);
    attach(receiver, [new Node("y", "missing-y")]);
    ancestor.addChild(receiver);
    expect(ancestor.parkedAttachCount).toBe(2);
    expect(receiver.parkedAttachCount).toBe(2);

    expect(() => receiver.addChild(ancestor)).toThrow(/HIER-018/);

    expect(ancestor.parkedAttachCount).toBe(2);
    expect(receiver.parkedAttachCount).toBe(2);
  });
});

describe("HIER-048", () => {
  it("does not report a parked item that the batch sends again", () => {
    const root = new Node("root");
    const orphan = new Node("orphan", "parent");
    attach(root, [orphan]);
    const parent = new Node("parent");

    const result = attach(root, [parent, orphan]);

    expect(result.added).toEqual([parent, orphan]);
    expect(result.duplicates).toEqual([]);
    expect(result.rejections).toEqual([]);
    expect(orphan.parent).toBe(parent);
    expect(root.parkedAttachCount).toBe(0);
  });

  it("reports a different instance with a parked item's key as a batch duplicate", () => {
    const root = new Node("root");
    const orphan = new Node("orphan", "parent");
    attach(root, [orphan]);
    const parent = new Node("parent");
    const impostor = new Node("orphan", "parent");

    const result = attach(root, [parent, impostor]);

    expect(result.added).toEqual([parent, orphan]);
    expect(result.duplicates).toEqual([impostor]);
    expect(result.rejections).toEqual([
      { item: impostor, reason: BatchAttachRejectionReason.DuplicateBatchKey },
    ]);
  });

  it("skips a second copy of one new instance in the same batch without a report", () => {
    const root = new Node("root");
    const child = new Node("child");

    const result = attach(root, [child, child]);

    expect(result.added).toEqual([child]);
    expect(result.duplicates).toEqual([]);
    expect(result.rejections).toEqual([]);
  });

  it("drops a moved parked copy of an item the same batch attaches", () => {
    const root = new Node("root");
    const detached = new Node("detached");
    const orphan = new Node("orphan", "parent");
    attach(detached, [orphan]);
    const parent = new Node("parent");

    // The batch moves the orphan onto root when it attaches detached, then
    // attaches the orphan itself under parent. The moved copy must not survive.
    const result = attach(root, [detached, parent, orphan]);

    expect(result.added).toContain(orphan);
    expect(root.parkedAttachCount).toBe(0);

    const next = attach(root, []);
    expect(next.duplicates).toEqual([]);
    expect(next.rejections).toEqual([]);
  });
});
