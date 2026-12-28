/**
 * `walkExpanded` gates on the TypeScript capability test (spec/13-tree-utilities.md
 * §5, spec/14-capabilities.md §4): a node implements `IExpandable` only after it
 * calls `declareCapabilities(this, "IExpandable")`.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  CompositeVM,
  ExpandableState,
  MessageHub,
  NullDispatcher,
  declareCapabilities,
  walkExpanded,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

class TreeNodeVM extends CompositeVM<ComponentVMBase> {
  readonly #expansion = new ExpandableState(); // starts collapsed

  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher, declare: boolean) {
    super({ name, hub, dispatcher });
    if (declare) declareCapabilities(this, "IExpandable");
  }

  get isExpanded(): boolean {
    return this.#expansion.isExpanded;
  }
}

function collapsedTree(declare: boolean): string[] {
  const hub = new MessageHub();
  const dispatcher = NullDispatcher.INSTANCE;
  const root = new TreeNodeVM("root", hub, dispatcher, declare);
  root.add(new TreeNodeVM("a", hub, dispatcher, declare));
  return [...walkExpanded(root)].map((vm) => vm.name);
}

describe("walkExpanded and the IExpandable declaration", () => {
  it("walks an undeclared collapsed node as expanded", () => {
    expect(collapsedTree(false)).toEqual(["root", "a"]);
  });

  it("stops at a declared collapsed node", () => {
    expect(collapsedTree(true)).toEqual(["root"]);
  });
});
