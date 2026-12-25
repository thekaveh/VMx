/**
 * Executable form of the tree-inherited value recipe in
 * docs/content/primitives/viewmodel-families/hierarchical-family.md (#1659).
 * No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  HierarchicalVM,
  type IDispatcher,
  type IMessageHub,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
} from "../../src/index.js";

class LayerVM extends HierarchicalVM<string, LayerVM> {
  #visible: boolean;

  constructor(name: string, visible: boolean, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ model: name, hub, dispatcher, childrenFactory: () => [] });
    this.#visible = visible;
  }

  get visible(): boolean {
    return this.#visible;
  }

  set visible(value: boolean) {
    if (value === this.#visible) return;
    this.#visible = value;
    this._notifyPropertyChanged("visible");
  }
}

// docs-snippet:start inherited-value
/** A layer is shown only when it and every ancestor are visible. */
function isShown(layer: LayerVM): boolean {
  // `path` runs from the root to `layer`, inclusive: one step per ancestor.
  return layer.path.every((node) => node.visible);
}
// docs-snippet:end inherited-value

describe("tree-inherited value recipe", () => {
  function setup() {
    const hub = new MessageHub();
    const layer = (name: string, visible = true): LayerVM =>
      new LayerVM(name, visible, hub, RxDispatcher.immediate());
    const [root, hidden, group, leaf] = [
      layer("root"),
      layer("hidden", false),
      layer("group"),
      layer("leaf"),
    ];
    root.addChild(hidden);
    root.addChild(group);
    group.addChild(leaf);
    return { hub, root, hidden, group, leaf };
  }

  it("combines the value of every ancestor", () => {
    const { root, hidden, leaf } = setup();
    expect([root, hidden, leaf].map(isShown)).toEqual([true, false, true]);
    hidden.addChild(leaf);
    expect(isShown(leaf)).toBe(false);
  });

  it("follows a changed ancestor", () => {
    const { root, leaf } = setup();
    root.visible = false;
    expect(isShown(leaf)).toBe(false);
  });

  it("changes with a moved ancestor, which only that ancestor announces", () => {
    const { hub, hidden, group, leaf } = setup();
    const changed: unknown[] = [];
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) changed.push(message.sender);
    });
    hidden.addChild(group);
    expect(isShown(leaf)).toBe(false);
    expect(changed).toEqual([group]);
  });
});
