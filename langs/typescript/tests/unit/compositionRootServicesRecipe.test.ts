/**
 * Executable form of the composition-root services recipe in
 * docs/content/primitives/services-messages-dispatching.md, section 6.6.2.1.
 * The docs-snippet region is shown there verbatim, dedented, and
 * `make docs-check` keeps them equal. No conformance ID (recipe; ADR-0412, #144).
 */
import { describe, expect, it, vi } from "vitest";
import {
  ComponentVM,
  GroupVM,
  MessageHub,
  RxDispatcher,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start composition-root-services
interface AcceptsServices<B> {
  services(hub: IMessageHub, dispatcher: IDispatcher): B;
}

// Created once at the composition root.
function createAppServices(dispatcher: IDispatcher = RxDispatcher.immediate()) {
  const hub = new MessageHub();
  return {
    hub,
    dispatcher,
    apply<B extends AcceptsServices<B>>(builder: B): B {
      return builder.services(hub, dispatcher);
    },
  };
}
// docs-snippet:end composition-root-services

describe("composition-root services recipe", () => {
  it("applies one hub to every root builder", () => {
    const app = createAppServices();

    const a = app.apply(ComponentVM.builder().name("a")).build();
    const g = app
      .apply(GroupVM.builder<ComponentVM>().name("g"))
      .children(() => [])
      .build();

    expect(a.hub).toBe(app.hub);
    expect(g.hub).toBe(app.hub);
  });

  it("passes the host's dispatcher", () => {
    const custom = RxDispatcher.immediate();
    const app = createAppServices(custom);
    interface FakeBuilder {
      services(hub: IMessageHub, dispatcher: IDispatcher): FakeBuilder;
    }
    const fake: FakeBuilder = { services: vi.fn(() => fake) };

    app.apply(fake);

    // The dispatcher of a built VM is protected, so the test checks the call.
    expect(fake.services).toHaveBeenCalledWith(app.hub, custom);
  });
});
