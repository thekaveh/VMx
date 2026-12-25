/**
 * A `CompositeVMOf` projection that the attach step refuses before any child
 * hook runs disposes the candidates nobody owns; a failure after a hook starts
 * rolls back and stays retryable (spec/06 §6, ADR-0224, ADR-0286, COMP-040).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  CompositeVMOf,
  ConstructionStatus,
  type ComponentVMBase,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

describe("COMP-058", () => {
  it("a duplicate identity refuses the projection and disposes the unowned candidate", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const fresh = ComponentVM.builder().name("fresh").services(hub, dispatcher).build();
    const borrowed = ComponentVM.builder().name("borrowed").services(hub, dispatcher).build();
    const owner = CompositeVM.builder<ComponentVM>()
      .name("owner").services(hub, dispatcher).children(() => [borrowed]).build();
    owner.construct();
    const composite = new CompositeVMOf<string, ComponentVM>({
      name: "projection",
      childrenModels: () => ["fresh", "borrowed", "fresh"],
      childModelToChildViewModel: (model) => (model === "borrowed" ? borrowed : fresh),
      hub,
      dispatcher,
    });

    expect(() => composite.construct()).toThrow(/duplicate child identity/);

    expect(fresh.status).toBe(ConstructionStatus.Disposed);
    expect(borrowed.status).toBe(ConstructionStatus.Constructed);
    expect(borrowed._parent?.owner).toBe(owner);
    expect(owner.snapshot()).toEqual([borrowed]);
    expect(composite.snapshot()).toEqual([]);
  });

  it("a parent cycle found inside the transaction disposes the fresh candidate", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const fresh = ComponentVM.builder().name("fresh").services(hub, dispatcher).build();
    const composite: CompositeVMOf<string, ComponentVMBase> = new CompositeVMOf({
      name: "projection",
      childrenModels: () => ["fresh", "self"],
      childModelToChildViewModel: (model) => (model === "self" ? composite : fresh),
      hub,
      dispatcher,
    });

    expect(() => composite.construct()).toThrow(/parent cycle/);

    expect(fresh.status).toBe(ConstructionStatus.Disposed);
    expect(composite.snapshot()).toEqual([]);
  });

  it("a failing second child hook disposes nothing and a retry attaches both children", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    let failSecond = true;
    const first = ComponentVM.builder().name("first").services(hub, dispatcher).build();
    const second = ComponentVM.builder().name("second").services(hub, dispatcher)
      .onConstruct(() => {
        if (failSecond) throw new Error("second hook failed");
      })
      .build();
    const composite = new CompositeVMOf<string, ComponentVM>({
      name: "projection",
      childrenModels: () => ["first", "second"],
      childModelToChildViewModel: (model) => (model === "first" ? first : second),
      hub,
      dispatcher,
    });

    expect(() => composite.construct()).toThrow("second hook failed");

    expect(first.status).toBe(ConstructionStatus.Destructed);
    expect(second.status).toBe(ConstructionStatus.Destructed);
    expect(first._parent).toBeNull();
    expect(second._parent).toBeNull();
    expect(composite.snapshot()).toEqual([]);

    failSecond = false;
    composite.construct();

    expect(composite.snapshot()).toEqual([first, second]);
    expect(first.status).toBe(ConstructionStatus.Constructed);
    expect(second.status).toBe(ConstructionStatus.Constructed);
  });
});
