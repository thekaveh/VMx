import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  type ComponentVMBuilder,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

describe("a reusable builder recipe is a plain function (ADR-0359)", () => {
  it("gives independent builds, and a local override wins", () => {
    const hub = new MessageHub();
    const dispatcher = NullDispatcher.INSTANCE;
    // docs-snippet:start builder-recipe
    const panel = (builder: ComponentVMBuilder): ComponentVMBuilder =>
      builder.services(hub, dispatcher).hint("panel");

    const first = panel(ComponentVM.builder().name("first")).build();
    const second = panel(ComponentVM.builder().name("second")).hint("local").build();
    // docs-snippet:end builder-recipe
    expect(first).not.toBe(second);
    expect(first.hint).toBe("panel");
    expect(second.hint).toBe("local");
    // @ts-expect-error a recipe takes a builder, not a view-model
    const misuse = () => panel(first);
    expect(typeof misuse).toBe("function");
    first.dispose();
    second.dispose();
  });
});
