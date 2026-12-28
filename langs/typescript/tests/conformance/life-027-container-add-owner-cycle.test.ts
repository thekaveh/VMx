// LIFE-027: a container add refuses an owner that sits under its member
// (spec/02-lifecycle.md §7.1 rule 1, ADR-0510). The owner registers the container
// `member`, the container `inner` is added to `member`, and adding the owner to `inner`
// would close an owner cycle. The add throws before any change.

import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  CompositeVM,
  MessageHub,
  RxDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

/** A leaf VM whose `register` calls the member-disposal helper. */
class OwnerVM extends ComponentVMBase {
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

describe("LIFE-027", () => {
  it("refuses an owner under its member and leaves it in no container", () => {
    const hub = new MessageHub();
    const dispatcher = RxDispatcher.immediate();
    const owner = new OwnerVM("owner", hub, dispatcher);
    const member = new CompositeVM<ComponentVMBase>({ name: "member", hub, dispatcher });
    expect(owner.register(member)).toBe(member);
    const inner = new CompositeVM<ComponentVMBase>({ name: "inner", hub, dispatcher });
    member.add(inner);

    expect(() => inner.add(owner)).toThrow(/parent cycle/);

    expect(inner.containsChild(owner)).toBe(false);
    expect(member.containsChild(inner)).toBe(true);
  });
});
