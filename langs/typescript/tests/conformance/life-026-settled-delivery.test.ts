// LIFE-026: a lifecycle call while a settled status is delivered
// (spec/02-lifecycle.md §2.4). An observer cannot start the next transition
// from inside the delivery, and a repeat of the operation is a no-op.
// TypeScript has one thread, so no other thread can call.

import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  MessageHub,
  RxDispatcher,
  StatusTransitionError,
} from "../../src/index.js";

const S = ConstructionStatus;

/** Constructs a VM that runs `during` while `Constructed` is delivered. */
function constructWith(during: (vm: ComponentVM) => void): {
  vm: ComponentVM;
  statuses: ConstructionStatus[];
  caught: unknown[];
} {
  const hub = new MessageHub();
  const vm = ComponentVM.builder().name("vm").services(hub, RxDispatcher.immediate()).build();
  const statuses: ConstructionStatus[] = [];
  const caught: unknown[] = [];
  hub.messages.subscribe((message) => {
    if (!(message instanceof ConstructionStatusChangedMessage)) return;
    statuses.push(message.status);
    if (message.status !== S.Constructed || statuses.length > 2) return;
    try {
      during(vm);
    } catch (error) {
      caught.push(error);
    }
  });
  vm.construct();
  return { vm, statuses, caught };
}

describe("LIFE-026", () => {
  it.each([
    ["destruct", (vm: ComponentVM) => vm.destruct()],
    ["reconstruct", (vm: ComponentVM) => vm.reconstruct()],
  ])("%s from inside the delivery of Constructed is refused", (_name, call) => {
    const { vm, statuses, caught } = constructWith(call);

    expect(caught).toEqual([expect.any(StatusTransitionError)]);
    expect(statuses).toEqual([S.Constructing, S.Constructed]);

    vm.destruct();
    expect(statuses).toEqual([S.Constructing, S.Constructed, S.Destructing, S.Destructed]);
  });

  it("construct from inside the delivery of Constructed is a no-op", () => {
    const { vm, statuses, caught } = constructWith((constructed) => constructed.construct());

    expect(caught).toEqual([]);
    expect(statuses).toEqual([S.Constructing, S.Constructed]);
    expect(vm.status).toBe(S.Constructed);
  });
});
