/**
 * Executable form of the keyed-composite recipes in
 * docs/content/primitives/viewmodel-families/composite-family.md. The
 * docs-snippet regions are shown there verbatim, dedented, and `make docs-check`
 * keeps them equal. No conformance ID (recipes; KEYED-001..KEYED-005 cover the
 * type).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  ConstructionStatus,
  KeyedCompositeVM,
  KeyedRetention,
  MessageHub,
  RxDispatcher,
} from "../../src/index.js";

describe("keyed composite recipes", () => {
  it("keeps one inspector per selected kind", () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const createInspector = (kind: string): ComponentVM =>
      new ComponentVM({ name: `${kind}-inspector`, hub, dispatcher });

    // docs-snippet:start keyed-inspector
    const inspector = new KeyedCompositeVM<string, ComponentVM>({ name: "inspector", hub, dispatcher });
    inspector.construct();

    const tank = inspector.open("tank", createInspector);
    inspector.open("tank", createInspector); // the same child: `create` does not run
    inspector.open("harvester", createInspector); // `tank` is destructed and disposed
    // docs-snippet:end keyed-inspector

    expect(tank.status).toBe(ConstructionStatus.Disposed);
    expect(inspector.activeKey).toBe("harvester");
    expect(inspector.count).toBe(1);
    inspector.dispose();
  });

  it("keeps every opened tab until it is closed", () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const createPage = (route: string): ComponentVM => new ComponentVM({ name: route, hub, dispatcher });

    // docs-snippet:start keyed-tabs
    const tabs = new KeyedCompositeVM<string, ComponentVM>({
      name: "tabs",
      hub,
      dispatcher,
      retention: KeyedRetention.RetainAll,
    });
    tabs.construct();

    const map = tabs.open("map", createPage);
    tabs.open("log", createPage); // `map` stays a constructed member
    tabs.open("map", createPage); // `map` is current again, with its state
    tabs.close("log"); // destructs and disposes the page
    // docs-snippet:end keyed-tabs

    expect(tabs.current).toBe(map);
    expect([...tabs]).toEqual([map]);
    expect(tabs.get("log")).toBeNull();
    tabs.dispose();
  });
});
