// GroupVM.setAt rollback (spec/07 §4; #1884).
//
// A replacement that fails while it is attached restores the replaced child
// to its slot and to its parent link. The composite has a test for this
// (replaceAndSelectRaces.test.ts); the group had none.

import { describe, expect, it } from "vitest";
import { ComponentVM, GroupVM } from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

class HookFailed extends Error {}

describe("GroupVM.setAt after a failed replacement (#1884)", () => {
  it("restores the replaced child to its slot and parent link", () => {
    const hub = makeHub();
    const group = GroupVM.builder<ComponentVM>()
      .name("g")
      .services(hub, makeDispatcher())
      .children(() => [])
      .autoConstructOnAdd(true)
      .build();
    const a = ComponentVM.builder().name("a").services(hub, makeDispatcher()).build();
    const b = ComponentVM.builder().name("b").services(hub, makeDispatcher()).build();
    group.add(a);
    group.add(b);
    group.construct();

    const replacement = ComponentVM.builder()
      .name("replacement")
      .services(hub, makeDispatcher())
      .onConstruct(() => {
        throw new HookFailed();
      })
      .build();
    const parentBefore = a._parent;
    expect(parentBefore).not.toBeNull();

    expect(() => group.setAt(0, replacement)).toThrow(HookFailed);

    expect(group.snapshot()).toEqual([a, b]);
    expect(a._parent).toBe(parentBefore);
    expect(replacement._parent).toBeNull();
  });
});
