// Getting-started §3.4.2.2 foreground scheduler. A browser pauses
// requestAnimationFrame in hidden tabs. A foreground scheduler that waits for a
// frame would hold a background construct in Constructing, so this test stubs
// requestAnimationFrame so that it never fires, and checks that the documented
// foreground scheduler (asapScheduler) still completes the construct.

import { afterEach, describe, expect, it, vi } from "vitest";
import { asapScheduler, asyncScheduler } from "rxjs";
import {
  ComponentVMOf,
  ConstructionStatus,
  MessageHub,
  RxDispatcher,
} from "../../src/index.js";

describe("getting-started foreground scheduler (§3.4.2.2)", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("completes a background construct while requestAnimationFrame never fires", async () => {
    vi.stubGlobal("requestAnimationFrame", () => 1);
    vi.stubGlobal("cancelAnimationFrame", () => {});

    const vm = ComponentVMOf.builder<string>()
      .name("v")
      .model("m")
      .services(new MessageHub(), new RxDispatcher(asapScheduler, asyncScheduler))
      .background(true)
      .build();

    vm.construct();

    await vi.waitFor(() => expect(vm.status).toBe(ConstructionStatus.Constructed));
  });
});
