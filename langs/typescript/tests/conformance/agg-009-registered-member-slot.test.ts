/**
 * AGG-009 — an aggregate refuses a registered member, and no failed
 * population disposes it (spec/08 §2, ADR-0407).
 */
import { describe, expect, it } from "vitest";
import {
  AggregateVM2,
  ComponentVMBase,
  ConstructionStatus as S,
  MessageHub,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

const hub = new MessageHub();
const dispatcher = RxDispatcher.immediate();

/** A leaf VM that exposes the protected registration helper. */
class LeafVM extends ComponentVMBase {
  constructor(name: string) {
    super({ name, hub, dispatcher });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  register<T extends ComponentVMBase>(member: T): T {
    return this.ownMember(member);
  }
}

describe("AGG-009", () => {
  it("refuses a registered member and leaves it at its prior status", () => {
    const holder = new LeafVM("holder");
    const member = holder.register(new LeafVM("member"));
    const fresh = new LeafVM("fresh");
    const refused = new AggregateVM2({
      name: "refused",
      component1: () => member,
      component2: () => fresh,
      hub,
      dispatcher,
    });
    expect(() => refused.construct()).toThrow(/already owned/);
    expect(member.status).toBe(S.Destructed);
    expect(fresh.status).toBe(S.Disposed); // AGG-008 still holds

    const failed = new AggregateVM2<LeafVM, LeafVM>({
      name: "failed",
      component1: () => member,
      component2: () => {
        throw new Error("slot 2 fails");
      },
      hub,
      dispatcher,
    });
    expect(() => failed.construct()).toThrow(/slot 2 fails/);
    expect(member.status).toBe(S.Destructed);

    holder.dispose();
    expect(member.status).toBe(S.Disposed);
  });
});
