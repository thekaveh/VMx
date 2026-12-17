/**
 * Executable form of the unowned-view-model check in
 * docs/content/flavors/typescript.md (#407). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  isConstructionStatusChanged,
  walk,
  type IMessageHub,
} from "../../src/index.js";
import { createTestServices } from "../../src/testing/index.js";

// docs-snippet:start unowned-view-models
/** Tracks the view-models on `hub` that were constructed and are not disposed. */
function trackLiveViewModels(hub: IMessageHub): { readonly live: ReadonlySet<object>; dispose(): void } {
  const live = new Set<object>();
  const subscription = hub.messages.subscribe((message) => {
    if (!isConstructionStatusChanged(message)) return;
    if (message.status === ConstructionStatus.Constructed) live.add(message.sender);
    if (message.status === ConstructionStatus.Disposed) live.delete(message.sender);
  });
  return { live, dispose: () => subscription.unsubscribe() };
}

/** The live view-models that a walk from `root` does not reach. */
function unowned(live: ReadonlySet<object>, root: ComponentVMBase): object[] {
  const owned = new Set<object>(walk(root));
  return [...live].filter((vm) => !owned.has(vm));
}
// docs-snippet:end unowned-view-models

describe("unowned view-model check", () => {
  it("finds a constructed view-model that no owner holds", () => {
    const services = createTestServices();
    const { hub, dispatcher } = services;
    // docs-snippet:start unowned-view-models-use
    const tracker = trackLiveViewModels(hub);
    const root = new CompositeVM<ComponentVMOf<string>>({ name: "workspace", hub, dispatcher });
    root.add(new ComponentVMOf({ name: "note", model: "a", hub, dispatcher }));
    const stray = new ComponentVMOf({ name: "stray", model: "b", hub, dispatcher });
    root.construct();
    stray.construct(); // nobody owns it, and nobody will dispose it

    expect(unowned(tracker.live, root)).toEqual([stray]);
    tracker.dispose();
    // docs-snippet:end unowned-view-models-use
    stray.dispose();
    root.dispose();
    services.dispose();
  });

  it("forgets a disposed view-model", () => {
    const services = createTestServices();
    const tracker = trackLiveViewModels(services.hub);
    const vm = new ComponentVMOf({ name: "x", model: 1, hub: services.hub, dispatcher: services.dispatcher });
    vm.construct();
    expect(tracker.live.has(vm)).toBe(true);
    vm.dispose();
    expect(tracker.live.has(vm)).toBe(false);
    tracker.dispose();
    services.dispose();
  });
});
