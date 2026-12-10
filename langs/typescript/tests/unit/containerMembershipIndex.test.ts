// Container membership index (#2503). CompositeVM and GroupVM keep an identity
// index beside the ordered list. These tests run every structural change and
// assert the membership answers through the public API: re-adding a member is a
// duplicate, a removed or transferred child can be added again, and Current
// takes a member only.

import { describe, expect, it } from "vitest";
import { ComponentVM, CompositeVM, GroupVM, MessageHub } from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

type Container = CompositeVM<ComponentVM> | GroupVM<ComponentVM>;

class HookFailed extends Error {}

function makeChild(hub: MessageHub, name: string): ComponentVM {
  return ComponentVM.builder().name(name).services(hub, makeDispatcher()).build();
}

function namesOf(container: Container): string[] {
  return container.snapshot().map((vm) => vm.name);
}

/**
 * Asserts that `container` holds `members` in order. Re-adding any of them is
 * refused as a duplicate, and each refusal changes nothing.
 */
function expectMembers(container: Container, members: readonly ComponentVM[]): void {
  const expected = members.map((vm) => vm.name);
  expect(namesOf(container)).toEqual(expected);
  for (const vm of members) {
    expect(() => container.add(vm)).toThrow(/already contains that identity/);
  }
  expect(namesOf(container)).toEqual(expected);
}

/**
 * Runs every structural change on `container` and checks the membership after
 * each one. `container` constructs the children it adds, so a failed construct
 * rolls an add back. `other` receives a child that transfers out.
 */
function exerciseMembership(
  container: Container,
  other: CompositeVM<ComponentVM>,
  hub: MessageHub,
): void {
  const a = makeChild(hub, "a");
  const b = makeChild(hub, "b");
  const c = makeChild(hub, "c");
  const d = makeChild(hub, "d");

  container.add(a);
  container.add(b);
  expectMembers(container, [a, b]);

  container.insert(0, c);
  expectMembers(container, [c, a, b]);

  container.setAt(1, d); // replaces a
  expectMembers(container, [c, d, b]);
  container.add(a); // the child that a replacement removed can be added again
  expectMembers(container, [c, d, b, a]);

  container.move(0, 3); // a move changes the order, not the membership
  expectMembers(container, [d, b, a, c]);

  container.remove(b);
  expectMembers(container, [d, a, c]);
  container.add(b);
  expectMembers(container, [d, a, c, b]);

  container.removeAt(0);
  expectMembers(container, [a, c, b]);
  container.add(d);
  expectMembers(container, [a, c, b, d]);

  other.add(a); // transfer out: a leaves the container
  expectMembers(container, [c, b, d]);
  expectMembers(other, [a]);
  container.add(a); // transfer back
  expectMembers(container, [c, b, d, a]);
  expectMembers(other, []);

  container.clear();
  expectMembers(container, []);
  for (const vm of [a, b, c, d]) container.add(vm);
  expectMembers(container, [a, b, c, d]);

  // A failed add rolls back: the child is not a member, so its next add succeeds.
  let failing = true;
  const flaky = ComponentVM.builder()
    .name("flaky")
    .services(hub, makeDispatcher())
    .onConstruct(() => {
      if (failing) throw new HookFailed();
    })
    .build();
  expect(() => container.add(flaky)).toThrow(HookFailed);
  expectMembers(container, [a, b, c, d]);
  failing = false;
  container.add(flaky);
  expectMembers(container, [a, b, c, d, flaky]);
}

describe("container membership index (#2503)", () => {
  it("CompositeVM answers membership through every structural change", () => {
    const hub = makeHub();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [])
      .autoConstructOnAdd(true)
      .build();
    composite.construct();
    const other = CompositeVM.builder<ComponentVM>()
      .name("other")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    other.construct();

    exerciseMembership(composite, other, hub);
  });

  it("GroupVM answers membership through every structural change", () => {
    const hub = makeHub();
    const group = GroupVM.builder<ComponentVM>()
      .name("g")
      .services(hub, makeDispatcher())
      .children(() => [])
      .autoConstructOnAdd(true)
      .build();
    group.construct();
    const other = CompositeVM.builder<ComponentVM>()
      .name("other")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    other.construct();

    exerciseMembership(group, other, hub);
  });

  it("CompositeVM takes Current from its members only", () => {
    const hub = makeHub();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    composite.construct();
    const other = CompositeVM.builder<ComponentVM>()
      .name("other")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    other.construct();
    const a = makeChild(hub, "a");
    const outsider = makeChild(hub, "outsider");
    composite.add(a);
    a.construct();

    composite.current = a;
    expect(composite.current).toBe(a);
    expect(() => {
      composite.current = outsider;
    }).toThrow(/not a member/);

    composite.current = null;
    a.select(); // the child path selects the same member
    expect(composite.current).toBe(a);
    composite.current = null;
    composite.selectChild(outsider); // a non-member is refused silently
    expect(composite.current).toBeNull();

    composite.remove(a);
    expect(composite.current).toBeNull();
    expect(() => {
      composite.current = a;
    }).toThrow(/not a member/);
    composite.selectChild(a);
    expect(composite.current).toBeNull();

    composite.add(a); // added again
    composite.current = a;
    expect(composite.current).toBe(a);

    other.add(a); // transfers out: Current is cleared and refused
    expect(composite.current).toBeNull();
    expect(() => {
      composite.current = a;
    }).toThrow(/not a member/);
  });

  it("CompositeVM indexes its factory population", () => {
    const hub = makeHub();
    const a = makeChild(hub, "a");
    const b = makeChild(hub, "b");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [a, b])
      .build();
    composite.construct();

    expectMembers(composite, [a, b]);
    composite.remove(a);
    composite.add(a);
    expectMembers(composite, [b, a]);
    composite.current = b;
    expect(composite.current).toBe(b);
    expect(() => {
      composite.current = makeChild(hub, "outsider");
    }).toThrow(/not a member/);
  });

  it("GroupVM indexes its factory population", () => {
    const hub = makeHub();
    const a = makeChild(hub, "a");
    const b = makeChild(hub, "b");
    const group = GroupVM.builder<ComponentVM>()
      .name("g")
      .services(hub, makeDispatcher())
      .children(() => [a, b])
      .build();
    group.construct();

    expectMembers(group, [a, b]);
    group.remove(a);
    group.add(a);
    expectMembers(group, [b, a]);
  });
});
