/**
 * Executable form of the keyed-reconcile recipe in
 * docs/content/primitives/patterns-and-anti-patterns.md. The docs-snippet
 * region is shown there verbatim, dedented, and `make docs-check` keeps them
 * equal. No conformance ID (a recipe; COMP-067..COMP-069 cover the helper).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  CompositeVM,
  MessageHub,
  RxDispatcher,
  reconcile,
} from "../../src/index.js";

interface TabModel {
  readonly id: string;
  readonly title: string;
}

describe("keyed reconcile recipe", () => {
  it("keeps the tabs whose ids stay, with their selection", () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const createTab = (model: TabModel): ComponentVMOf<TabModel> =>
      ComponentVMOf.builder<TabModel>()
        .name(`tab-${model.id}`)
        .services(hub, dispatcher)
        .model(model)
        .build();
    const tabs = CompositeVM.builder<ComponentVMOf<TabModel>>()
      .name("tabs")
      .services(hub, dispatcher)
      .children(() => [{ id: "home", title: "Home" }, { id: "log", title: "Log" }].map(createTab))
      .autoConstructOnAdd(true)
      .build();
    tabs.construct();
    const home = tabs.at(0);
    tabs.current = home;
    const events: string[] = [];
    tabs.collectionChanged.subscribe((event) => events.push(event.action));
    const models: TabModel[] = [
      { id: "settings", title: "Settings" },
      { id: "home", title: "Start" },
    ];

    // docs-snippet:start keyed-reconcile
    // One batch: `home` keeps its view-model and its selection, `log` is disposed.
    reconcile(tabs, models, {
      itemKey: (model) => model.id,
      childKey: (tab) => tab.model.id,
      create: (model) => createTab(model),
      update: (tab, model) => {
        tab.model = model;
      },
    });
    // docs-snippet:end keyed-reconcile

    expect([...tabs].map((tab) => tab.model.title)).toEqual(["Settings", "Start"]);
    expect(tabs.at(1)).toBe(home);
    expect(tabs.current).toBe(home);
    expect(events).toEqual(["reset"]);
    tabs.dispose();
  });
});
