// Unit tests for CompositeVM — edge cases and implementation details.
// Conformance-level tests live in tests/conformance/compositeVM.test.ts.

import { describe, expect, it } from "vitest";
import { ComponentVM, CompositeVM, ConstructionStatus, MessageHub } from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

function makeChild(hub: MessageHub, name: string): ComponentVM {
  return ComponentVM.builder().name(name).services(hub, makeDispatcher()).build();
}

describe("CompositeVM – clear()", () => {
  it("routes through _setCurrent so the old current child is deselected", () => {
    const hub = makeHub();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    composite.construct();

    const child = makeChild(hub, "child");
    composite.add(child);
    child.construct();
    composite.current = child;
    expect(child.isCurrent).toBe(true);

    composite.clear();

    expect(composite.current).toBeNull();
    expect(child.isCurrent).toBe(false);
  });
});

describe("CompositeVM – insert bounds", () => {
  it("throws RangeError out of bounds (length appends)", () => {
    // splice would silently normalize/clamp while the emitted newIndex
    // carried the raw argument (spec/21 §3.2).
    const hub = makeHub();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    composite.construct();

    composite.insert(0, makeChild(hub, "a"));
    expect(composite.count).toBe(1);
    expect(() => composite.insert(-1, makeChild(hub, "b"))).toThrow(RangeError);
    expect(() => composite.insert(3, makeChild(hub, "c2"))).toThrow(RangeError);
  });
});

// ---------------------------------------------------------------------------
// CompositeVMBuilder.current(selector) — ADR-0042, spec/06 §3.2
// ---------------------------------------------------------------------------

describe("CompositeVMBuilder.current(selector)", () => {
  it("drives initial selection after construct", () => {
    const hub = makeHub();
    const children = ["a", "b", "c"].map((n) => makeChild(hub, n));

    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => children)
      .current((xs) => [...xs][1] ?? null)
      .build();
    composite.construct();

    expect(composite.current).toBe(children[1]);
  });

  it("returning null leaves current null", () => {
    const hub = makeHub();
    const children = [makeChild(hub, "a")];

    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => children)
      .current(() => null)
      .build();
    composite.construct();

    expect(composite.current).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// CompositeVMBuilder.onCurrentChanged(callback) — ADR-0042, spec/06 §3.2
// ---------------------------------------------------------------------------

describe("CompositeVMBuilder.onCurrentChanged(callback)", () => {
  it("fires after each current change", () => {
    const hub = makeHub();
    const children = ["a", "b"].map((n) => makeChild(hub, n));
    const observed: (ComponentVM | null)[] = [];

    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => children)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    composite.construct();
    composite.selectComponent(children[1]!);
    composite.deselectComponent(children[1]!);

    expect(observed).toEqual([children[1], null]);
  });

  it("fires once for initial selector", () => {
    const hub = makeHub();
    const children = [makeChild(hub, "a")];
    const observed: (ComponentVM | null)[] = [];

    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => children)
      .current((xs) => [...xs][0] ?? null)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    composite.construct();

    expect(observed).toEqual([children[0]]);
  });

  it("does not fire when selector returns null or out-of-set (ADR-0042 §5.4)", () => {
    const hub = makeHub();
    const children = [makeChild(hub, "a")];
    const observed: (ComponentVM | null)[] = [];

    // Case 1: selector returns null
    const c1 = CompositeVM.builder<ComponentVM>()
      .name("c-null")
      .services(hub, makeDispatcher())
      .children(() => children)
      .current(() => null)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    c1.construct();
    expect(observed).toEqual([]);

    // Case 2: selector returns out-of-set
    const foreign = makeChild(hub, "foreign");
    const otherChildren = [makeChild(hub, "a2")];
    const c2 = CompositeVM.builder<ComponentVM>()
      .name("c-foreign")
      .services(hub, makeDispatcher())
      .children(() => otherChildren)
      .current(() => foreign)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    c2.construct();
    expect(observed).toEqual([]);
  });
});

describe("CompositeVM – a throwing onCurrentChanged does not lose the collection event", () => {
  function setUp() {
    const hub = makeHub();
    const children = ["a", "b"].map((n) => makeChild(hub, n));
    let armed = false;
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => children)
      .onCurrentChanged(() => {
        if (armed) throw new Error("callback");
      })
      .build();
    composite.construct();
    composite.selectComponent(children[0]!);
    armed = true;
    const actions: string[] = [];
    composite.collectionChanged.subscribe((event) => actions.push(event.action));
    return { composite, children, actions };
  }

  it.each([
    ["removeAt", (c: CompositeVM<ComponentVM>) => c.removeAt(0), ["remove"]],
    ["clear", (c: CompositeVM<ComponentVM>) => c.clear(), ["reset"]],
    [
      "setAt",
      (c: CompositeVM<ComponentVM>) => c.setAt(0, makeChild(makeHub(), "z")),
      ["remove", "add"],
    ],
  ])("%s still emits its collection event", (_name, mutate, expected) => {
    const { composite, actions } = setUp();

    expect(() => mutate(composite)).toThrow("callback");

    expect(actions).toEqual(expected);
    expect(composite.current).toBeNull();
  });
});

describe("CompositeVM – non-integer indices", () => {
  it("rejects NaN and fractional indices before any change and stays usable", () => {
    const hub = makeHub();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();
    composite.construct();
    const a = makeChild(hub, "a");
    const b = makeChild(hub, "b");
    composite.add(a);
    composite.add(b);
    const x = makeChild(hub, "x");

    for (const index of [Number.NaN, 0.5]) {
      expect(() => composite.removeAt(index)).toThrow(RangeError);
      expect(() => composite.setAt(index, x)).toThrow(RangeError);
      expect(() => composite.insert(index, x)).toThrow(RangeError);
    }

    expect([...composite].map((vm) => vm.name)).toEqual(["a", "b"]);
    composite.add(x);
    expect(composite.count).toBe(3);
  });
});

describe("CompositeVM – a null child in the selection calls (#1467)", () => {
  function setupPair() {
    const hub = makeHub();
    const a = makeChild(hub, "a");
    const b = makeChild(hub, "b");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => [a, b])
      .build();
    composite.construct();
    return { composite, a };
  }
  const absent = null as unknown as ComponentVM;

  it("canSelectComponent(null) returns false", () => {
    const { composite } = setupPair();
    expect(composite.canSelectComponent(absent)).toBe(false);
  });

  it("selectComponent(null) raises the predicate error and keeps Current", () => {
    const { composite, a } = setupPair();
    composite.current = a;
    expect(() => composite.selectComponent(absent)).toThrow(/canSelectComponent returned false/);
    expect(composite.current).toBe(a);
  });

  it("deselectComponent(null) with a current child raises the not-current error", () => {
    const { composite, a } = setupPair();
    composite.current = a;
    expect(() => composite.deselectComponent(absent)).toThrow(/not the current selection/);
    expect(composite.current).toBe(a);
  });

  it("deselectComponent(null) with no current child does nothing", () => {
    const { composite } = setupPair();
    expect(composite.current).toBeNull();
    expect(() => composite.deselectComponent(absent)).not.toThrow();
    expect(composite.current).toBeNull();
  });

  it("deselectComponent(undefined) matches deselectComponent(null)", () => {
    const { composite, a } = setupPair();
    const undef = undefined as unknown as ComponentVM;
    expect(() => composite.deselectComponent(undef)).not.toThrow();
    expect(composite.current).toBeNull();
    composite.current = a;
    expect(() => composite.deselectComponent(undef)).toThrow(/not the current selection/);
    expect(composite.current).toBe(a);
  });
});

describe("CompositeVM – failed destruct hook", () => {
  it("rolls Status back to Constructed and keeps Current null (spec/06 §5, #2340)", () => {
    const hub = makeHub();
    const children = [makeChild(hub, "a"), makeChild(hub, "b")];
    const observed: (ComponentVM | null)[] = [];
    let fail = true;
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, makeDispatcher())
      .children(() => children)
      .onDestruct(() => {
        if (fail) throw new Error("destruct hook failed");
      })
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    composite.construct();
    composite.current = children[0]!;

    expect(() => composite.destruct()).toThrow("destruct hook failed");
    expect(composite.status).toBe(ConstructionStatus.Constructed);
    expect(composite.current).toBeNull();
    expect(children[0]!.isCurrent).toBe(false);
    expect(observed).toEqual([children[0], null]);

    fail = false;
    composite.destruct();
    expect(composite.status).toBe(ConstructionStatus.Destructed);
    expect(composite.current).toBeNull();
  });
});
