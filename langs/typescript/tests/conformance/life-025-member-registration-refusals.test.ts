// LIFE-025: member registration refuses a view-model that has an owner
// (spec/02-lifecycle.md §7.1, ADR-0403). Registering a view-model that has a
// container parent, or that another view-model registered, throws and
// registers nothing; registering an owner above the registering view-model
// throws the self-registration error. A repeat keeps one registration.

import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  CompositeVM,
  ConstructionStatus as S,
  MessageHub,
  RxDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

/** A leaf VM whose `register` calls the member-disposal helper. */
class LeafVM extends ComponentVMBase {
  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name, hub, dispatcher });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  register<T extends ComponentVMBase>(member: T): T {
    return this.ownMember(member);
  }
}

describe("LIFE-025", () => {
  it("refuses a view-model that has an owner and registers nothing", () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const child = new LeafVM("child", hub, dispatcher);
    const container = new CompositeVM<ComponentVMBase>({ name: "container", hub, dispatcher });
    container.add(child);
    container.construct();
    const leaf = new LeafVM("leaf", hub, dispatcher);
    const other = new LeafVM("other", hub, dispatcher);
    const shared = new LeafVM("shared", hub, dispatcher);
    shared.construct();
    expect(other.register(shared)).toBe(shared);
    expect(other.register(shared)).toBe(shared);
    expect(child.status).toBe(S.Constructed);

    expect(() => leaf.register(child)).toThrow(/already owned/);
    expect(() => leaf.register(shared)).toThrow(/already owned/);
    expect(() => child.register(container)).toThrow(/cycle/);
    expect(() => shared.register(other)).toThrow(/cycle/);

    leaf.dispose();
    expect(child.status).toBe(S.Constructed);
    expect(container.snapshot()).toContain(child);
    expect(shared.status).toBe(S.Constructed);

    child.dispose();
    expect(container.status).toBe(S.Constructed);

    other.dispose();
    expect(shared.status).toBe(S.Disposed);
  });
});
