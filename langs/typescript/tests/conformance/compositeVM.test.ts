import { describe, it, expect } from "vitest";
import { TestScheduler } from "rxjs/testing";
import { observeOn } from "rxjs";
import {
  CollectionChangedMessage,
  ConstructionStatus,
  MessageHub,
  RxDispatcher,
  ComponentVM,
  ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  CompositeVMOf,
  ContainerRollbackError,
  GroupVM,
  PropertyChangedMessage,
  ViewModelType,
} from "../../src/index.js";
import type { CollectionChangedEvent } from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

function makeChild(hub: MessageHub, name: string) {
  return ComponentVM.builder().name(name).services(hub, makeDispatcher()).build();
}

class DisposeFailingComponent extends ComponentVMBase {
  constructor(name: string, hub: MessageHub, onConstruct: (() => void) | null = null) {
    super({ name, hint: "", hub, dispatcher: makeDispatcher(), onConstruct });
  }

  get type(): ViewModelType { return ViewModelType.Component; }

  protected override _onDispose(): void { throw new Error("dispose failure"); }
}

class DisposeFailingComposite extends CompositeVM<ComponentVM> {
  protected override _onDispose(): void {
    super._onDispose();
    throw new Error("destination dispose failure");
  }
}

// ---------------------------------------------------------------------------
// COMP-001
// ---------------------------------------------------------------------------

describe("COMP-001", () => {
  it("Add emits CollectionChanged(action=Add)", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [])
      .build();
    composite.construct();

    const events: CollectionChangedEvent[] = [];
    composite.collectionChanged.subscribe((e) => events.push(e));

    const vm = makeChild(hub, "child");
    composite.add(vm);

    expect(events).toHaveLength(1);
    expect(events[0]?.action).toBe("add");
    expect(events[0]?.newItems).toContain(vm);
    expect(events[0]?.newIndex).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// COMP-002
// ---------------------------------------------------------------------------

describe("COMP-002", () => {
  it("Remove emits CollectionChanged(action=Remove)", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm = makeChild(hub, "child");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [vm])
      .build();
    composite.construct();

    const events: CollectionChangedEvent[] = [];
    composite.collectionChanged.subscribe((e) => events.push(e));

    composite.remove(vm);

    expect(events).toHaveLength(1);
    expect(events[0]?.action).toBe("remove");
    expect(events[0]?.oldItems).toContain(vm);
    expect(events[0]?.oldIndex).toBe(0);
  });
});

// ---------------------------------------------------------------------------
// COMP-003
// ---------------------------------------------------------------------------

describe("COMP-003", () => {
  it("select_component sets Current and emits PropertyChanged messages", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm = ComponentVM.builder().name("child").services(hub, disp).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [vm])
      .build();
    composite.construct();

    const propNames: string[] = [];
    const isCurrentSenders: unknown[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) {
        propNames.push(m.propertyName);
        if (m.propertyName === "isCurrent") isCurrentSenders.push(m.sender);
      }
    });

    composite.selectComponent(vm);

    expect(composite.current).toBe(vm);
    expect(vm.isCurrent).toBe(true);
    expect(propNames).toContain("current");
    // Spec COMP-003: exactly one IsCurrent PropertyChangedMessage with Sender == vm.
    expect(isCurrentSenders).toEqual([vm]);
  });
});

// ---------------------------------------------------------------------------
// COMP-004
// ---------------------------------------------------------------------------

describe("COMP-004", () => {
  it("Construct waits until all children reach Constructed", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [c1, c2])
      .build();

    composite.construct();

    expect(c1.status).toBe(ConstructionStatus.Constructed);
    expect(c2.status).toBe(ConstructionStatus.Constructed);
    expect(composite.status).toBe(ConstructionStatus.Constructed);
  });
});

// ---------------------------------------------------------------------------
// COMP-005
// ---------------------------------------------------------------------------

describe("COMP-005", () => {
  it("Destruct waits until all children reach Destructed and unsets Current", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [c1, c2])
      .build();
    composite.construct();
    composite.selectComponent(c1);
    expect(composite.current).toBe(c1);

    composite.destruct();

    expect(composite.current).toBeNull();
    expect(c1.status).toBe(ConstructionStatus.Destructed);
    expect(c2.status).toBe(ConstructionStatus.Destructed);
    expect(composite.status).toBe(ConstructionStatus.Destructed);
  });
});

// ---------------------------------------------------------------------------
// COMP-006
// ---------------------------------------------------------------------------

describe("COMP-006", () => {
  it("IsCurrent change on previously-Current child dispatches on foreground scheduler", () => {
    const testScheduler = new TestScheduler((actual, expected) => {
      expect(actual).toEqual(expected);
    });

    testScheduler.run(({ flush }) => {
      const hub = makeHub();
      const disp = makeDispatcher();
      const vmA = makeChild(hub, "vmA");
      const vmB = makeChild(hub, "vmB");
      const composite = CompositeVM.builder<ComponentVM>()
        .name("composite")
        .services(hub, disp)
        .children(() => [vmA, vmB])
        .build();
      composite.construct();
      composite.selectComponent(vmA);

      // Catalog: the subscriber observes the change via the foreground
      // scheduler ("using ObserveOn(dispatcher.Foreground)") — pipe through
      // a controllable scheduler and assert delivery only after it runs.
      const isCurrentChanges: boolean[] = [];
      vmA.propertyChanged.pipe(observeOn(testScheduler)).subscribe((p) => {
        if (p === "isCurrent") isCurrentChanges.push(vmA.isCurrent);
      });

      composite.deselectComponent(vmA);

      expect(isCurrentChanges, "buffered until the scheduler runs").toHaveLength(0);
      flush();
      expect(isCurrentChanges).toContain(false);
    });
  });
});

// ---------------------------------------------------------------------------
// COMP-007
// ---------------------------------------------------------------------------

describe("COMP-007", () => {
  it("Modeled composite maps model factory output to children", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }
    const m1: M = { id: 1 };
    const m2: M = { id: 2 };

    const composite = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("composite")
      .services(hub, disp)
      .childrenModels(() => [m1, m2])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .build();

    composite.construct();

    expect(composite.count).toBe(2);
    expect(composite.at(0).model).toBe(m1);
    expect(composite.at(1).model).toBe(m2);
  });
});

// ---------------------------------------------------------------------------
// COMP-071
// ---------------------------------------------------------------------------

describe("COMP-071", () => {
  it("a composite, modeled or not, calls its children factory once per committed population", () => {
    const hub = makeHub();
    let calls = 0;
    let modelCalls = 0;
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, makeDispatcher())
      .children(() => {
        calls += 1;
        return [makeChild(hub, "a")];
      })
      .build();
    const modeled = CompositeVMOf.builder<string, ComponentVM>()
      .name("modeled")
      .services(hub, makeDispatcher())
      .childrenModels(() => {
        modelCalls += 1;
        return ["a"];
      })
      .childModelToChildViewModel((name) => makeChild(hub, name))
      .build();

    for (const vm of [composite, modeled]) {
      vm.construct();
      const first = vm.at(0);
      vm.destruct();
      vm.construct();
      vm.reconstruct();
      expect(vm.count).toBe(1);
      expect(vm.at(0)).toBe(first);
    }

    expect(calls).toBe(1);
    expect(modelCalls).toBe(1);
  });
});

// ---------------------------------------------------------------------------
// COMP-008
// ---------------------------------------------------------------------------

describe("COMP-008", () => {
  it("can_select_component returns false for non-children", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vmA = makeChild(hub, "vmA");
    const vmB = makeChild(hub, "vmB");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [vmA])
      .build();
    composite.construct();

    expect(composite.canSelectComponent(vmB)).toBe(false);
    expect(() => composite.selectComponent(vmB)).toThrow();
  });
});

// ---------------------------------------------------------------------------
// COMP-009
// ---------------------------------------------------------------------------

describe("COMP-009", () => {
  it("Current setter raises when assigned a non-child", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vmA = makeChild(hub, "vmA");
    const vmB = makeChild(hub, "vmB");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [vmA])
      .build();
    composite.construct();

    expect(() => { composite.current = vmB; }).toThrow();
    expect(composite.current).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// COMP-010
// ---------------------------------------------------------------------------

describe("COMP-010", () => {
  it("AsyncSelection defers the Current change to the foreground scheduler", () => {
    const hub = makeHub();
    // A controllable virtual-time scheduler as the composite's foreground, so
    // the test can prove the selection is deferred (not synchronous) — mirrors
    // the Python TestDispatcher and C# TestScheduler bodies. queueScheduler
    // (immediate) would mask the deferral and pass even for synchronous select.
    const foreground = new TestScheduler((actual, expected) => {
      expect(actual).toEqual(expected);
    });
    const disp = new RxDispatcher(foreground, foreground);
    const vmA = makeChild(hub, "vmA");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .asyncSelection(true)
      .children(() => [vmA])
      .build();
    composite.construct();

    const currentMessages: PropertyChangedMessage<unknown>[] = [];
    hub.messages.subscribe((m) => {
      if (
        m instanceof PropertyChangedMessage &&
        m.propertyName === "current" &&
        m.sender === composite
      ) {
        currentMessages.push(m);
      }
    });

    composite.selectComponent(vmA);

    // With AsyncSelection, Current does NOT change synchronously.
    expect(composite.current, "Current must not change synchronously").toBeNull();
    // The hub receives no Current change before the foreground dispatch runs.
    expect(currentMessages, "no PropertyChangedMessage(current) before the dispatch").toEqual([]);

    // Advancing the foreground scheduler completes the dispatch.
    foreground.flush();

    expect(composite.current).toBe(vmA);
    expect(currentMessages, "one Current change is published after the dispatch").toHaveLength(1);
  });

  it("drops the selection when the child is removed before the foreground dispatch", () => {
    // Regression: a child removed between selectComponent and the deferred
    // foreground dispatch must NOT become current (spec/06 §3 — a non-null
    // current is always a member of the children collection).
    const hub = makeHub();
    const foreground = new TestScheduler((actual, expected) => {
      expect(actual).toEqual(expected);
    });
    const disp = new RxDispatcher(foreground, foreground);
    const vmA = makeChild(hub, "vmA");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .asyncSelection(true)
      .children(() => [vmA])
      .build();
    composite.construct();

    composite.selectComponent(vmA); // deferred
    composite.remove(vmA); // removed before dispatch
    foreground.flush(); // deliver

    expect(composite.current).toBeNull();
    expect(vmA.isCurrent).toBe(false);
  });

  it("drops a deferred selection when the composite is disposed before delivery", () => {
    const hub = makeHub();
    const foreground = new TestScheduler((actual, expected) => {
      expect(actual).toEqual(expected);
    });
    const disp = new RxDispatcher(foreground, foreground);
    const vmA = makeChild(hub, "vmA");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .asyncSelection(true)
      .children(() => [vmA])
      .build();
    composite.construct();

    composite.selectComponent(vmA);
    composite.dispose();

    expect(() => foreground.flush()).not.toThrow();
    expect(composite.current).toBeNull();
    expect(vmA.isCurrent).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// COMP-011
// ---------------------------------------------------------------------------

describe("COMP-011", () => {
  it("deselect_component raises when vm is not Current", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vmA = makeChild(hub, "vmA");
    const vmB = makeChild(hub, "vmB");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [vmA, vmB])
      .build();
    composite.construct();
    composite.selectComponent(vmA);

    expect(() => composite.deselectComponent(vmB)).toThrow();
    expect(composite.current).toBe(vmA);
  });
});

// ---------------------------------------------------------------------------
// COMP-012
// ---------------------------------------------------------------------------

describe("COMP-012", () => {
  it("AutoConstructOnAdd(true) auto-constructs late children", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .autoConstructOnAdd(true)
      .children(() => [])
      .build();
    composite.construct();

    const child = makeChild(hub, "late-child");
    const events: CollectionChangedEvent[] = [];
    const statusAtEvent: ConstructionStatus[] = [];
    composite.collectionChanged.subscribe((e) => {
      events.push(e);
      statusAtEvent.push(child.status);
    });

    composite.add(child);

    // Event should have been emitted.
    expect(events).toHaveLength(1);
    expect(events[0]?.action).toBe("add");
    // Catalog: the child reaches Constructed BEFORE the Add event is
    // observed — capture the status inside the handler, not post-hoc.
    expect(statusAtEvent[0]).toBe(ConstructionStatus.Constructed);
  });
});

// ---------------------------------------------------------------------------
// COMP-013
// ---------------------------------------------------------------------------

describe("COMP-013", () => {
  it("BatchUpdate suppresses per-mutation events and emits one Reset", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [])
      .build();
    composite.construct();

    const events: CollectionChangedEvent[] = [];
    composite.collectionChanged.subscribe((e) => events.push(e));

    const c1 = makeChild(hub, "c1");
    const c2 = makeChild(hub, "c2");
    const c3 = makeChild(hub, "c3");

    const batch = composite.batchUpdate();
    composite.add(c1);
    composite.add(c2);
    composite.insert(0, c3);
    // No events yet
    expect(events).toHaveLength(0);
    batch.dispose();

    // Exactly one Reset event
    expect(events).toHaveLength(1);
    expect(events[0]?.action).toBe("reset");
    // Children reflect post-batch state
    expect(composite.count).toBe(3);
  });
});

// ---------------------------------------------------------------------------
// setAt _current handling (unit; not a conformance ID)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// CompositeVMOfBuilder.current(selector) — ADR-0042, spec/06 §3.2 (modeled)
// ---------------------------------------------------------------------------

describe("CompositeVMOfBuilder.current(selector) (modeled)", () => {
  it("drives initial selection after construct", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }
    const models: M[] = [{ id: 1 }, { id: 2 }, { id: 3 }];

    const composite = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("composite")
      .services(hub, disp)
      .childrenModels(() => models)
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .current((xs) => [...xs][1] ?? null)
      .build();
    composite.construct();

    expect(composite.current).toBe(composite.at(1));
  });

  it("returning null leaves current null", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }

    const composite = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("composite")
      .services(hub, disp)
      .childrenModels(() => [{ id: 1 }])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .current(() => null)
      .build();
    composite.construct();

    expect(composite.current).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// CompositeVMOfBuilder.onCurrentChanged(callback) — ADR-0042, spec/06 §3.2 (modeled)
// ---------------------------------------------------------------------------

describe("CompositeVMOfBuilder.onCurrentChanged(callback) (modeled)", () => {
  it("fires after each current change", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }
    const models: M[] = [{ id: 1 }, { id: 2 }];
    const observed: (ComponentVMOf<M> | null)[] = [];

    const composite = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("composite")
      .services(hub, disp)
      .childrenModels(() => models)
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    composite.construct();
    const second = composite.at(1);
    composite.selectComponent(second);
    composite.deselectComponent(second);

    expect(observed).toEqual([second, null]);
  });

  it("fires once for initial selector", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }
    const observed: (ComponentVMOf<M> | null)[] = [];

    const composite = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("composite")
      .services(hub, disp)
      .childrenModels(() => [{ id: 1 }])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .current((xs) => [...xs][0] ?? null)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    composite.construct();

    expect(observed).toEqual([composite.at(0)]);
  });

  it("does not fire when selector returns null or out-of-set (ADR-0042 §5.4)", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    interface M { id: number }
    const observed: (ComponentVMOf<M> | null)[] = [];

    // Case 1: selector returns null
    const c1 = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("c-null")
      .services(hub, disp)
      .childrenModels(() => [{ id: 1 }])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .current(() => null)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    c1.construct();
    expect(observed).toEqual([]);

    // Case 2: selector returns out-of-set
    const foreign = ComponentVMOf.builder<M>()
      .name("foreign")
      .model({ id: 999 })
      .services(hub, disp)
      .build();
    const c2 = CompositeVMOf.builder<M, ComponentVMOf<M>>()
      .name("c-foreign")
      .services(hub, disp)
      .childrenModels(() => [{ id: 1 }])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder<M>().name(`vm-${m.id}`).model(m).services(hub, disp).build()
      )
      .current(() => foreign)
      .onCurrentChanged((vm) => observed.push(vm))
      .build();
    c2.construct();
    expect(observed).toEqual([]);
  });
});

describe("setAt _current handling", () => {
  it("setAt replacing the current slot clears current to null", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const oldChild = makeChild(hub, "old");
    const newChild = makeChild(hub, "new");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [oldChild])
      .build();
    composite.construct();
    composite.current = oldChild;
    expect(composite.current).toBe(oldChild);

    composite.setAt(0, newChild);

    expect(composite.current).toBeNull();
    expect(composite.at(0)).toBe(newChild);
    expect(oldChild._parent).toBeNull();
    expect(newChild._parent).toBe(composite);
  });

  it("setAt replacing a non-current slot leaves current intact", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const other = makeChild(hub, "other");
    const sticky = makeChild(hub, "sticky");
    const replacement = makeChild(hub, "replacement");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("c")
      .services(hub, disp)
      .children(() => [other, sticky])
      .build();
    composite.construct();
    composite.current = sticky;

    composite.setAt(0, replacement);  // replace `other`, not `sticky`

    expect(composite.current).toBe(sticky);
  });
});

// ---------------------------------------------------------------------------
// COMP-025 — Current(selector) builder hook drives initial selection during construct
// ---------------------------------------------------------------------------

describe("COMP-025", () => {
  it("Current(selector) builder hook drives initial selection during construct", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const children = ["a", "b", "c"].map((n) => makeChild(hub, n));

    let selectorCalls = 0;
    let childStatusesInSelector: ConstructionStatus[] = [];
    let compositeStatusInSelector: ConstructionStatus | null = null;
    let composite: CompositeVM<ComponentVM>;
    composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => children)
      .current((xs) => {
        selectorCalls++;
        childStatusesInSelector = children.map((c) => c.status);
        compositeStatusInSelector = composite.status;
        return [...xs][1] ?? null;
      })
      .build();
    composite.construct();

    expect(composite.current).toBe(children[1]);
    expect(selectorCalls, "the selector must run exactly once during construct").toBe(1);
    // Ran after every child reached Constructed and before the composite did.
    expect(childStatusesInSelector).toEqual([
      ConstructionStatus.Constructed,
      ConstructionStatus.Constructed,
      ConstructionStatus.Constructed,
    ]);
    expect(compositeStatusInSelector).not.toBeNull();
    expect(compositeStatusInSelector).not.toBe(ConstructionStatus.Constructed);
    expect(compositeStatusInSelector).toBe(ConstructionStatus.Constructing);

    // The selector runs on every construct: destruct clears current
    // (COMP-005), and the next construct runs the selector again.
    composite.selectComponent(children[2]!);
    expect(composite.current).toBe(children[2]);
    composite.destruct();
    expect(composite.current, "destruct clears current (COMP-005)").toBeNull();
    composite.construct();
    expect(selectorCalls, "the selector must run again on a later construct").toBe(2);
    expect(composite.current).toBe(children[1]);

    // Reconstruct runs a construct phase, so the selector runs again.
    composite.reconstruct();
    expect(selectorCalls, "the selector must run during the construct phase of a reconstruct").toBe(3);
    expect(composite.current).toBe(children[1]);
    expect(composite.status).toBe(ConstructionStatus.Constructed);

    // A null-returning selector leaves current null and publishes no
    // PropertyChangedMessage("current").
    const hub2 = makeHub();
    const children2 = ["a", "b", "c"].map((n) => makeChild(hub2, n));
    const propNames: string[] = [];
    hub2.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) propNames.push(m.propertyName);
    });
    const composite2 = CompositeVM.builder<ComponentVM>()
      .name("composite2")
      .services(hub2, disp)
      .children(() => children2)
      .current(() => null)
      .build();
    composite2.construct();

    expect(composite2.current).toBeNull();
    expect(propNames).not.toContain("current");
  });
});

// ---------------------------------------------------------------------------
// COMP-026 — OnCurrentChanged(callback) fires synchronously after each Current change
// ---------------------------------------------------------------------------

describe("COMP-026", () => {
  it("OnCurrentChanged(callback) fires synchronously after each Current change", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const children = ["a", "b", "c"].map((n) => makeChild(hub, n));
    const observed: (ComponentVM | null)[] = [];
    const order: string[] = [];

    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => children)
      .onCurrentChanged((vm) => {
        observed.push(vm);
        order.push(`callback:${vm?.name ?? "null"}`);
      })
      .build();
    hub.messages.subscribe((m) => {
      if (
        m instanceof PropertyChangedMessage &&
        m.propertyName === "current" &&
        m.sender === composite
      ) {
        order.push(`message:${composite.current?.name ?? "null"}`);
      }
    });
    composite.construct();
    expect(composite.current).toBeNull();
    composite.selectComponent(children[1]!);
    composite.deselectComponent(children[1]!);

    expect(observed).toEqual([children[1], null]);
    // Each callback runs after its PropertyChangedMessage("current").
    expect(order).toEqual(["message:b", "callback:b", "message:null", "callback:null"]);

    // Combined current(first) + onCurrentChanged: the initial-selector
    // assignment fires the hook exactly once with the first child.
    const hub2 = makeHub();
    const children2 = ["a", "b"].map((n) => makeChild(hub2, n));
    const observed2: (ComponentVM | null)[] = [];
    const composite2 = CompositeVM.builder<ComponentVM>()
      .name("composite2")
      .services(hub2, disp)
      .children(() => children2)
      .current((xs) => [...xs][0] ?? null)
      .onCurrentChanged((vm) => observed2.push(vm))
      .build();
    composite2.construct();

    expect(observed2).toEqual([children2[0]]);

    let reentrant!: CompositeVM<ComponentVM>;
    const reentrantHub = makeHub();
    const reentrantChild = makeChild(reentrantHub, "reentrant");
    const callbackStatuses: ConstructionStatus[] = [];
    reentrant = CompositeVM.builder<ComponentVM>()
      .name("reentrant-composite")
      .services(reentrantHub, disp)
      .children(() => [reentrantChild])
      .onCurrentChanged((selected) => {
        callbackStatuses.push(selected!.status);
        reentrant.dispose();
      })
      .build();
    reentrant.construct();

    reentrant.selectComponent(reentrantChild);

    expect(callbackStatuses).toEqual([ConstructionStatus.Constructed]);
    expect(reentrant.status).toBe(ConstructionStatus.Disposed);
  });

  it("opposing synchronous current callbacks terminate", () => {
    const hubA = makeHub();
    const hubB = makeHub();
    const childA = makeChild(hubA, "a");
    const childB = makeChild(hubB, "b");
    let firstA = true;
    let firstB = true;
    let compositeA!: CompositeVM<ComponentVM>;
    let compositeB!: CompositeVM<ComponentVM>;
    compositeA = CompositeVM.builder<ComponentVM>()
      .name("a").services(hubA, makeDispatcher()).children(() => [childA])
      .onCurrentChanged(() => {
        if (!firstA) return;
        firstA = false;
        if (compositeB.current !== childB) compositeB.selectComponent(childB);
      }).build();
    compositeB = CompositeVM.builder<ComponentVM>()
      .name("b").services(hubB, makeDispatcher()).children(() => [childB])
      .onCurrentChanged(() => {
        if (!firstB) return;
        firstB = false;
        if (compositeA.current !== childA) compositeA.selectComponent(childA);
      }).build();
    compositeA.construct();
    compositeB.construct();

    compositeA.selectComponent(childA);

    expect(compositeA.current).toBe(childA);
    expect(compositeB.current).toBe(childB);
  });

  it("publishes remove and reset before callback-requested disposal completes", () => {
    const exercise = (clear: boolean): string[] => {
      const hub = makeHub();
      const child = makeChild(hub, "child");
      let composite!: CompositeVM<ComponentVM>;
      composite = CompositeVM.builder<ComponentVM>()
        .name("composite").services(hub, makeDispatcher()).children(() => [child])
        .onCurrentChanged((selected) => {
          if (selected === null) composite.dispose();
        }).build();
      composite.construct();
      composite.selectComponent(child);
      const events: string[] = [];
      composite.collectionChanged.subscribe((event) => events.push(event.action));

      if (clear) composite.clear();
      else expect(composite.remove(child)).toBe(true);

      expect(composite.status).toBe(ConstructionStatus.Disposed);
      return events;
    };

    expect(exercise(false)).toEqual(["remove"]);
    expect(exercise(true)).toEqual(["reset"]);
  });
});

// ---------------------------------------------------------------------------
// COMP-027 — Add sets a child's Parent; Remove clears it
// ---------------------------------------------------------------------------

describe("COMP-027", () => {
  it("Add sets a child's parent (selectable + select() delegates); Remove clears it", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [] as ComponentVM[])
      .build();
    composite.construct();

    const child = makeChild(hub, "c");
    child.construct();

    // No parent yet → not selectable.
    expect(child.canSelect()).toBe(false);

    // Add wires parent → selectable, and select() delegates through it.
    composite.add(child);
    expect(child.canSelect()).toBe(true);
    child.select();
    expect(composite.current).toBe(child);
    expect(child.isCurrent).toBe(true);

    // Deselect, then remove: Remove clears parent → not selectable, select() no-op.
    child.deselect();
    expect(composite.current).toBeNull();
    expect(composite.remove(child)).toBe(true);
    expect(child.canSelect()).toBe(false);
    child.select(); // no-op: parent is null
    expect(composite.current).toBeNull();
  });
});

describe("COMP-038", () => {
  it("transfers a child from its previous parent", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const child = makeChild(hub, "c");
    oldParent.add(child);
    oldParent.construct();
    const group = GroupVM.builder<ComponentVM>()
      .name("group").services(hub, dispatcher).children(() => []).build();

    group.add(child);

    expect(oldParent.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([child]);
    expect(child.status).toBe(ConstructionStatus.Constructed);
    expect(oldParent.remove(child)).toBe(false);

    const nextParent = CompositeVM.builder<ComponentVM>()
      .name("next").services(hub, dispatcher).children(() => []).build();
    nextParent.construct();
    nextParent.add(child);
    expect(group.snapshot()).toEqual([]);
    expect(child.canSelect()).toBe(true);
    child.select();
    expect(nextParent.current).toBe(child);
  });
});

describe("COMP-039", () => {
  it("rejects duplicate identity and ancestor cycles without mutation", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const parent = CompositeVM.builder<ComponentVM>()
      .name("parent").services(hub, dispatcher).children(() => []).build();
    const child = makeChild(hub, "child");
    parent.add(child);
    parent.construct();
    parent.selectComponent(child);
    const parentLink = child._parent;
    const events: CollectionChangedEvent[] = [];
    parent.collectionChanged.subscribe((event) => events.push(event));

    expect(() => parent.add(child)).toThrow(/already contains/);
    expect(parent.snapshot()).toEqual([child]);
    expect(child._parent).toBe(parentLink);
    expect(parent.current).toBe(child);
    expect(child.isCurrent).toBe(true);
    expect(child.status).toBe(ConstructionStatus.Constructed);
    expect(events).toEqual([]);

    const outer = CompositeVM.builder<ComponentVMBase>()
      .name("outer").services(hub, dispatcher).children(() => []).build();
    const inner = CompositeVM.builder<ComponentVMBase>()
      .name("inner").services(hub, dispatcher).children(() => []).build();
    outer.add(inner);
    expect(() => inner.add(outer)).toThrow(/parent cycle/);
    expect(outer.snapshot()).toEqual([inner]);
    expect(inner.snapshot()).toEqual([]);

    // Attaching a container to itself is rejected with the same mutation-free guarantee.
    const selfEvents: CollectionChangedEvent[] = [];
    outer.collectionChanged.subscribe((event) => selfEvents.push(event));
    expect(() => outer.add(outer)).toThrow();
    expect(outer.snapshot()).toEqual([inner]);
    expect(outer._parent).toBeNull();
    expect(outer.status).toBe(ConstructionStatus.Destructed);
    expect(selfEvents).toEqual([]);

    // A group refuses a duplicate add with the same mutation-free guarantee.
    const group = GroupVM.builder<ComponentVM>()
      .name("group").services(hub, dispatcher).children(() => []).build();
    const groupChild = makeChild(hub, "grouped");
    group.add(groupChild);
    const groupLink = groupChild._parent;
    const groupStatus = groupChild.status;
    const groupEvents: CollectionChangedEvent[] = [];
    group.collectionChanged.subscribe((event) => groupEvents.push(event));

    expect(() => group.add(groupChild)).toThrow(/already contains/);
    expect(group.snapshot()).toEqual([groupChild]);
    expect(groupChild._parent).toBe(groupLink);
    expect(groupChild.status).toBe(groupStatus);
    expect(groupEvents).toEqual([]);
  });
});

describe("COMP-040", () => {
  it("rejects duplicate identities in composite and group factory populations", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const child = makeChild(hub, "duplicate");
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite").services(hub, dispatcher)
      .children(() => [child, child]).build();
    const group = GroupVM.builder<ComponentVM>()
      .name("group").services(hub, dispatcher)
      .children(() => [child, child]).build();

    expect(() => composite.construct()).toThrow(/duplicate child identity/);
    expect(() => group.construct()).toThrow(/duplicate child identity/);
    expect(composite.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([]);
  });

  it("rejects reparenting from an auto-construct hook before admission commits", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const source = CompositeVM.builder<ComponentVM>()
      .name("source").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher)
      .children(() => []).build();
    let child: ComponentVM;
    child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => destination.add(child)).build();
    source.construct();
    const events: string[] = [];
    source.collectionChanged.subscribe(() => events.push("source"));
    destination.collectionChanged.subscribe(() => events.push("destination"));

    expect(() => source.add(child)).toThrow(/ownership transaction is already in progress/);
    expect(source.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([]);
    expect(events).toEqual([]);
  });

  it("aborts composite and group admission when auto-construction disposes the destination", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const group = GroupVM.builder<ComponentVM>()
      .name("group").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const compositeChild = ComponentVM.builder().name("composite-child")
      .services(hub, dispatcher).onConstruct(() => composite.dispose()).build();
    const groupChild = ComponentVM.builder().name("group-child")
      .services(hub, dispatcher).onConstruct(() => group.dispose()).build();
    composite.construct();
    group.construct();

    expect(() => composite.add(compositeChild)).toThrow(/disposing/);
    expect(() => group.add(groupChild)).toThrow(/disposing/);
    expect(composite.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([]);
    expect(compositeChild._parent).toBeNull();
    expect(groupChild._parent).toBeNull();
    expect(compositeChild.status).toBe(ConstructionStatus.Destructed);
    expect(groupChild.status).toBe(ConstructionStatus.Destructed);
  });

  it("rolls back factory population when construction disposes the destination", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    let destination!: CompositeVM<ComponentVM>;
    const child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => destination.dispose()).build();
    destination = CompositeVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher).children(() => [child]).build();

    expect(() => destination.construct()).toThrow();

    expect(destination.snapshot()).toEqual([]);
    expect(child.status).toBe(ConstructionStatus.Destructed);
    expect(destination.status).toBe(ConstructionStatus.Disposed);
  });

  it("keeps an attachment error ahead of destination deferred-disposal failure", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const destination = new DisposeFailingComposite({
      name: "destination",
      hint: "",
      hub,
      dispatcher,
      childrenFactory: () => [],
      autoConstructOnAdd: true,
    });
    const child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => {
        destination.dispose();
        throw new Error("attachment failure");
      }).build();
    destination.construct();

    expect(() => destination.add(child)).toThrow("attachment failure");
    expect(destination.status).toBe(ConstructionStatus.Disposed);
    expect(destination.snapshot()).toEqual([]);
  });

  it("defers old-composite disposal until a successful transfer commits", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => oldParent.dispose()).build();
    oldParent.add(child);
    destination.construct();

    destination.add(child);

    expect(oldParent.status).toBe(ConstructionStatus.Disposed);
    expect(oldParent.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([child]);
    expect(child.status).toBe(ConstructionStatus.Constructed);
    expect(child._parent?.owner).toBe(destination);
  });

  it("rolls back before deferred old-group disposal after transfer failure", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = GroupVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const destination = CompositeVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => {
        oldParent.dispose();
        throw new Error("boom");
      }).build();
    oldParent.add(child);
    destination.construct();

    expect(() => destination.add(child)).toThrow("boom");

    expect(oldParent.status).toBe(ConstructionStatus.Disposed);
    expect(oldParent.snapshot()).toEqual([child]);
    expect(destination.snapshot()).toEqual([]);
    expect(child.status).toBe(ConstructionStatus.Disposed);
    expect(child._parent?.owner).toBe(oldParent);
  });

  it("surfaces deferred disposal failure after committed transfer events", () => {
    const hub = makeHub();
    const oldParent = GroupVM.builder<ComponentVMBase>()
      .name("old").services(hub, makeDispatcher()).children(() => []).build();
    const destination = CompositeVM.builder<ComponentVMBase>()
      .name("destination").services(hub, makeDispatcher())
      .children(() => []).autoConstructOnAdd(true).build();
    const moving = new DisposeFailingComponent("moving", hub, () => oldParent.dispose());
    const failingSibling = new DisposeFailingComponent("failing-sibling", hub);
    oldParent.add(moving);
    oldParent.add(failingSibling);
    destination.construct();
    const events: string[] = [];
    oldParent.collectionChanged.subscribe(() => events.push("old:remove"));
    destination.collectionChanged.subscribe(() => events.push("new:add"));

    expect(() => destination.add(moving)).toThrow("dispose failure");

    expect(events).toEqual(["old:remove", "new:add"]);
    expect(oldParent.status).toBe(ConstructionStatus.Disposed);
    expect(failingSibling.status).toBe(ConstructionStatus.Disposed);
    expect(destination.snapshot()).toEqual([moving]);
    expect(moving._parent?.owner).toBe(destination);
  });

  it("keeps attachment failure ahead of deferred disposal failure", () => {
    const hub = makeHub();
    const oldParent = GroupVM.builder<ComponentVMBase>()
      .name("old").services(hub, makeDispatcher()).children(() => []).build();
    const destination = CompositeVM.builder<ComponentVMBase>()
      .name("destination").services(hub, makeDispatcher())
      .children(() => []).autoConstructOnAdd(true).build();
    const moving = new DisposeFailingComponent("moving", hub, () => {
      oldParent.dispose();
      throw new Error("attachment failure");
    });
    oldParent.add(moving);
    destination.construct();

    expect(() => destination.add(moving)).toThrow("attachment failure");

    expect(oldParent.status).toBe(ConstructionStatus.Disposed);
    expect(moving.status).toBe(ConstructionStatus.Disposed);
    expect(oldParent.snapshot()).toEqual([moving]);
    expect(destination.snapshot()).toEqual([]);
  });

  it("does not retry population committed before a late disposal failure", () => {
    const hub = makeHub();
    const oldParent = GroupVM.builder<ComponentVMBase>()
      .name("old").services(hub, makeDispatcher()).children(() => []).build();
    const moving = new DisposeFailingComponent("moving", hub, () => oldParent.dispose());
    const failingSibling = new DisposeFailingComponent("failing-sibling", hub);
    oldParent.add(moving);
    oldParent.add(failingSibling);
    let factoryCalls = 0;
    const destination = CompositeVM.builder<ComponentVMBase>()
      .name("destination").services(hub, makeDispatcher())
      .children(() => {
        factoryCalls += 1;
        return [moving];
      }).build();
    const events: string[] = [];
    oldParent.collectionChanged.subscribe(() => events.push("old:remove"));
    destination.collectionChanged.subscribe(() => events.push("new:add"));

    expect(() => destination.construct()).toThrow("dispose failure");

    expect(events).toEqual(["old:remove", "new:add"]);
    expect(factoryCalls).toBe(1);
    expect(destination.snapshot()).toEqual([moving]);

    destination.construct();

    expect(factoryCalls).toBe(1);
    expect(destination.status).toBe(ConstructionStatus.Constructed);
  });

  it("restores parent, index, current, and lifecycle when construction fails", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const child = ComponentVM.builder()
      .name("failing")
      .services(hub, dispatcher)
      .onConstruct(() => { throw new Error("boom"); })
      .build();
    const sibling = makeChild(hub, "sibling");
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    oldParent.add(sibling);
    oldParent.add(child);
    oldParent.current = child;
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination")
      .services(hub, dispatcher)
      .children(() => [])
      .autoConstructOnAdd(true)
      .build();
    destination.construct();
    const events: string[] = [];
    oldParent.collectionChanged.subscribe(() => events.push("old"));
    destination.collectionChanged.subscribe(() => events.push("new"));

    expect(() => destination.add(child)).toThrow("boom");
    expect(oldParent.snapshot()).toEqual([sibling, child]);
    expect(oldParent.current).toBe(child);
    expect(child.isCurrent).toBe(true);
    expect(child.status).toBe(ConstructionStatus.Destructed);
    expect(destination.snapshot()).toEqual([]);
    expect(events).toEqual([]);
  });

  it("rolls back an entire lazy population and remains retryable", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    let destination: GroupVM<ComponentVM>;
    const first = ComponentVM.builder()
      .name("first")
      .services(hub, dispatcher)
      .onConstruct(() => { expect(destination.snapshot()).toHaveLength(2); })
      .build();
    const blocker = ComponentVM.builder()
      .name("bulk-failing")
      .services(hub, dispatcher)
      .onConstruct(() => { throw new Error("boom"); })
      .build();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("bulk-old").services(hub, dispatcher).children(() => []).build();
    oldParent.add(first);
    const batch = [first, blocker];
    destination = GroupVM.builder<ComponentVM>()
      .name("bulk-destination")
      .services(hub, dispatcher)
      .children(() => batch)
      .build();
    const events: string[] = [];
    oldParent.collectionChanged.subscribe(() => events.push("old"));
    destination.collectionChanged.subscribe(() => events.push("new"));

    expect(() => destination.construct()).toThrow("boom");

    expect(oldParent.snapshot()).toEqual([first]);
    expect(first.status).toBe(ConstructionStatus.Destructed);
    expect(destination.snapshot()).toEqual([]);
    expect(events).toEqual([]);
    batch.length = 0;
    destination.construct();
    expect(destination.snapshot()).toEqual([]);
  });

  it("rejects re-entrant structural mutation of the old parent before mutation", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const intruder = makeChild(hub, "intruder");
    let reentrantError: unknown;
    const child = ComponentVM.builder().name("child").services(hub, dispatcher)
      .onConstruct(() => {
        try {
          oldParent.add(intruder);
        } catch (error) {
          reentrantError = error;
        }
      }).build();
    oldParent.add(child);
    destination.construct();

    destination.add(child);

    expect(reentrantError).toBeInstanceOf(Error);
    expect(oldParent.snapshot()).toEqual([]);
    expect(intruder._parent).toBeNull();
    expect(destination.snapshot()).toEqual([child]);
  });

  it("restores a displaced member before deferred destination disposal snapshots", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const destination = CompositeVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher)
      .children(() => []).autoConstructOnAdd(true).build();
    const displaced = makeChild(hub, "displaced");
    destination.add(displaced);
    destination.construct();
    const replacement = ComponentVM.builder().name("replacement").services(hub, dispatcher)
      .onConstruct(() => {
        destination.dispose();
        throw new Error("replacement failure");
      }).build();
    const events: CollectionChangedEvent[] = [];
    destination.collectionChanged.subscribe((event) => events.push(event));

    expect(() => destination.setAt(0, replacement)).toThrow("replacement failure");

    expect(destination.status).toBe(ConstructionStatus.Disposed);
    // The displaced member was restored first, so the terminal cascade included it.
    expect(destination.snapshot()).toEqual([displaced]);
    expect(displaced.status).toBe(ConstructionStatus.Disposed);
    expect(displaced._parent?.owner).toBe(destination);
    expect(replacement._parent).toBeNull();
    expect(replacement.status).not.toBe(ConstructionStatus.Constructed);
    expect(events).toEqual([]);
  });

  it("surfaces a lifecycle compensation failure after restoring membership", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const compensated = ComponentVM.builder()
      .name("compensated")
      .services(hub, dispatcher)
      .onDestruct(() => { throw new Error("compensation failed"); })
      .build();
    const blocker = ComponentVM.builder()
      .name("blocker")
      .services(hub, dispatcher)
      .onConstruct(() => { throw new Error("population failed"); })
      .build();
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination")
      .services(hub, dispatcher)
      .children(() => [compensated, blocker])
      .build();

    let caught: unknown;
    try {
      destination.construct();
    } catch (error) {
      caught = error;
    }

    expect(caught).toBeInstanceOf(Error);
    const rollback = caught as Error & { rollbackError: unknown };
    expect(rollback).toBeInstanceOf(ContainerRollbackError);
    expect((rollback.cause as Error).message).toBe("population failed");
    expect((rollback.rollbackError as Error).message).toBe("compensation failed");
    expect(destination.snapshot()).toEqual([]);
  });

  // ADR-0218 rule 1: the error carries the original and the first compensation failure.
  for (const kind of ["composite", "group"] as const) {
    for (const operation of ["add", "insert", "setAt"] as const) {
      it(`${kind} ${operation} reports the original and the compensation failure`, () => {
        const hub = makeHub();
        const dispatcher = makeDispatcher();
        const member = makeChild(hub, "member");
        const destination =
          kind === "composite"
            ? CompositeVM.builder<ComponentVM>()
                .name("destination")
                .services(hub, dispatcher)
                .children(() => [member])
                .autoConstructOnAdd(true)
                .build()
            : GroupVM.builder<ComponentVM>()
                .name("destination")
                .services(hub, dispatcher)
                .children(() => [member])
                .autoConstructOnAdd(true)
                .build();
        destination.construct();
        const child = ComponentVM.builder()
          .name("child")
          .services(hub, dispatcher)
          .onConstruct(() => { destination.dispose(); })
          .onDestruct(() => { throw new Error("compensation failed"); })
          .build();

        let caught: unknown;
        try {
          if (operation === "add") destination.add(child);
          else if (operation === "insert") destination.insert(0, child);
          else destination.setAt(0, child);
        } catch (error) {
          caught = error;
        }

        expect(caught).toBeInstanceOf(Error);
        const rollback = caught as Error & { rollbackError: unknown };
        expect(rollback).toBeInstanceOf(ContainerRollbackError);
        expect((rollback.cause as Error).message).toBe(
          "Cannot attach a child while the container is disposing",
        );
        expect((rollback.rollbackError as Error).message).toBe("compensation failed");
        expect(child._parent).toBeNull();
      });
    }

    it(`${kind} population reports the first compensation failure`, () => {
      const hub = makeHub();
      const dispatcher = makeDispatcher();
      const compensated = (name: string): ComponentVM =>
        ComponentVM.builder()
          .name(name)
          .services(hub, dispatcher)
          .onDestruct(() => { throw new Error(`${name} compensation failed`); })
          .build();
      const first = compensated("first");
      const second = compensated("second");
      const blocker = ComponentVM.builder()
        .name("blocker")
        .services(hub, dispatcher)
        .onConstruct(() => { throw new Error("population failed"); })
        .build();
      const members = (): ComponentVM[] => [first, second, blocker];
      const destination =
        kind === "composite"
          ? CompositeVM.builder<ComponentVM>()
              .name("destination").services(hub, dispatcher).children(members).build()
          : GroupVM.builder<ComponentVM>()
              .name("destination").services(hub, dispatcher).children(members).build();

      let caught: unknown;
      try {
        destination.construct();
      } catch (error) {
        caught = error;
      }

      expect(caught).toBeInstanceOf(Error);
      const rollback = caught as Error & { rollbackError: unknown };
      expect(rollback).toBeInstanceOf(ContainerRollbackError);
      expect((rollback.cause as Error).message).toBe("population failed");
      // Rollback runs in reverse order, so `second` is compensated first.
      expect((rollback.rollbackError as Error).message).toBe("second compensation failed");
      expect(destination.snapshot()).toEqual([]);
    });

    it(`${kind} population compensates every child after a compensation failure`, () => {
      const hub = makeHub();
      const dispatcher = makeDispatcher();
      const first = ComponentVM.builder().name("first").services(hub, dispatcher).build();
      const second = ComponentVM.builder()
        .name("second")
        .services(hub, dispatcher)
        .onDestruct(() => { throw new Error("second compensation failed"); })
        .build();
      const blocker = ComponentVM.builder()
        .name("blocker")
        .services(hub, dispatcher)
        .onConstruct(() => { throw new Error("population failed"); })
        .build();
      const members = (): ComponentVM[] => [first, second, blocker];
      const destination =
        kind === "composite"
          ? CompositeVM.builder<ComponentVM>()
              .name("destination").services(hub, dispatcher).children(members).build()
          : GroupVM.builder<ComponentVM>()
              .name("destination").services(hub, dispatcher).children(members).build();

      let caught: unknown;
      try {
        destination.construct();
      } catch (error) {
        caught = error;
      }

      const rollback = caught as Error & { rollbackError: unknown };
      expect(rollback).toBeInstanceOf(ContainerRollbackError);
      expect((rollback.rollbackError as Error).message).toBe("second compensation failed");
      // `second` failed first; `first` is still compensated after it.
      expect(first.status).toBe(ConstructionStatus.Destructed);
      expect(first._parent).toBeNull();
    });
  }
});

describe("COMP-041", () => {
  it("publishes old removal before new addition after commit", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const child = makeChild(hub, "child");
    oldParent.add(child);
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher).children(() => []).build();
    const observed: string[] = [];
    oldParent.collectionChanged.subscribe((event) => {
      expect(event.action).toBe("remove");
      expect(oldParent.snapshot()).not.toContain(child);
      expect(destination.snapshot()).toContain(child);
      observed.push("old:remove");
    });
    destination.collectionChanged.subscribe((event) => {
      expect(event.action).toBe("add");
      expect(oldParent.snapshot()).not.toContain(child);
      expect(destination.snapshot()).toContain(child);
      observed.push("new:add");
    });

    destination.add(child);

    expect(observed).toEqual(["old:remove", "new:add"]);
  });

  it("publishes both transfer events before rethrowing a current callback failure", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const oldParent = CompositeVM.builder<ComponentVM>()
      .name("old").services(hub, dispatcher).children(() => [])
      .onCurrentChanged((current) => {
        if (current === null) throw new Error("callback boom");
      }).build();
    const child = makeChild(hub, "child");
    oldParent.add(child);
    oldParent.current = child;
    const destination = GroupVM.builder<ComponentVM>()
      .name("destination").services(hub, dispatcher).children(() => []).build();
    const observed: string[] = [];
    oldParent.collectionChanged.subscribe(() => observed.push("old:remove"));
    destination.collectionChanged.subscribe(() => observed.push("new:add"));

    expect(() => destination.add(child)).toThrow("callback boom");

    expect(observed).toEqual(["old:remove", "new:add"]);
    expect(oldParent.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([child]);
  });
});

// ---------------------------------------------------------------------------
// COMP-057
// ---------------------------------------------------------------------------

describe("COMP-057", () => {
  it("refuses add, remove, clear and move on a disposed composite and group, with no change or message", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite").services(hub, dispatcher).children(() => []).build();
    const [a, b] = [makeChild(hub, "a"), makeChild(hub, "b")];
    composite.add(a);
    composite.add(b);
    composite.current = a;
    const peers = GroupVM.builder<ComponentVM>()
      .name("group").services(hub, dispatcher).children(() => []).build();
    const [x, y] = [makeChild(hub, "x"), makeChild(hub, "y")];
    peers.add(x);
    peers.add(y);
    const [c, d] = [makeChild(hub, "c"), makeChild(hub, "d")];
    composite.dispose();
    peers.dispose();
    const messages: CollectionChangedMessage<unknown>[] = [];
    hub.messages.subscribe((message) => {
      if (message instanceof CollectionChangedMessage) messages.push(message);
    });

    expect(() => composite.add(c)).toThrow();
    expect(() => composite.remove(a)).toThrow();
    expect(() => composite.clear()).toThrow();
    expect(() => composite.move(0, 1)).toThrow();
    expect(() => peers.add(d)).toThrow();
    expect(() => peers.remove(x)).toThrow();
    expect(() => peers.clear()).toThrow();
    expect(() => peers.move(0, 1)).toThrow();

    expect(composite.snapshot()).toEqual([a, b]);
    expect(peers.snapshot()).toEqual([x, y]);
    expect(c._parent).toBeNull();
    expect(d._parent).toBeNull();
    expect(messages).toEqual([]);
  });
});
