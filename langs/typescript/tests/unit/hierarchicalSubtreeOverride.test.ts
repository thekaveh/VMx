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

// A subclass whose public subtree read leaves out the descendants.
class SelfOnlyNode extends HierarchicalVM<Model, SelfOnlyNode> {
  constructor(key: string, parentKey: string | null = null) {
    super({ model: { key, parentKey }, childrenFactory: () => [], name: key });
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }

  override materializedSubtree(): SelfOnlyNode[] {
    return [this];
  }
}

const attach = (root: SelfOnlyNode, item: SelfOnlyNode) =>
  root.attachMany([item], {
    keyOf: (node) => node.model.key,
    parentKeyOf: (node) => node.model.parentKey,
    onMissingParent: MissingParentPolicy.Park,
  });

describe("HierarchicalVM attachMany with an overridden materializedSubtree", () => {
  it("rejects a duplicate of a key below the root", () => {
    const root = new SelfOnlyNode("root");
    const existing = new SelfOnlyNode("A");
    root.addChild(existing);

    const result = attach(root, new SelfOnlyNode("A"));

    expect(result.added).toEqual([]);
    expect(result.rejections.map((rejection) => rejection.reason)).toEqual([
      BatchAttachRejectionReason.DuplicateExistingKey,
    ]);
    expect(root.children).toEqual([existing]);
  });

  it("rejects an item whose materialized child has an existing key", () => {
    const root = new SelfOnlyNode("root");
    const existing = new SelfOnlyNode("A");
    root.addChild(existing);
    const item = new SelfOnlyNode("B");
    item.addChild(new SelfOnlyNode("A"));

    const result = attach(root, item);

    expect(result.added).toEqual([]);
    expect(result.rejections.map((rejection) => rejection.reason)).toEqual([
      BatchAttachRejectionReason.DuplicateExistingKey,
    ]);
    expect(root.children).toEqual([existing]);
  });
});
