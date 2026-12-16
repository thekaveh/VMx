import { describe, it, expect, vi } from "vitest";
import {
  ComponentVMOf,
  CompositeVM,
  ComponentVM,
  ConstructionStatus,
  ForwardingComponentVM,
  ForwardingCompositeVM,
  GroupVM,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

// ---------------------------------------------------------------------------
// FWD-001
// ---------------------------------------------------------------------------

describe("FWD-001", () => {
  it("ForwardingComponentVM delegates every member to wrapped", () => {
    const hub = makeHub();
    const inner = ComponentVMOf.builder<string>()
      .name("inner")
      .hint("inner-hint")
      .model("inner-model")
      .services(hub, makeDispatcher())
      .build();

    class NoopForwarding extends ForwardingComponentVM<string> {
      constructor() { super(inner); }
    }

    const fwd = new NoopForwarding();

    // Identity / state / model read-through
    expect(fwd.name).toBe(inner.name);
    expect(fwd.hint).toBe(inner.hint);
    expect(fwd.type).toBe(inner.type);
    expect(fwd.status).toBe(inner.status);
    expect(fwd.isConstructed).toBe(inner.isConstructed);
    expect(fwd.isCurrent).toBe(inner.isCurrent);
    expect(fwd.model).toBe(inner.model);
    expect(fwd.modeledHint).toBe(inner.modeledHint);

    // Command forwarders delegate to the SAME inner command instances
    expect(fwd.selectCommand).toBe(inner.selectCommand);
    expect(fwd.deselectCommand).toBe(inner.deselectCommand);
    expect(fwd.selectNextCommand).toBe(inner.selectNextCommand);
    expect(fwd.selectPreviousCommand).toBe(inner.selectPreviousCommand);
    expect(fwd.reconstructCommand).toBe(inner.reconstructCommand);

    // Lifecycle + selection predicates delegate to the wrapped VM
    expect(fwd.canConstruct()).toBe(inner.canConstruct());
    expect(fwd.canDestruct()).toBe(inner.canDestruct());
    expect(fwd.canReconstruct()).toBe(inner.canReconstruct());
    expect(fwd.canSelect()).toBe(inner.canSelect());
    expect(fwd.canDeselect()).toBe(inner.canDeselect());

    // Lifecycle mutators call through to the wrapped VM, observed via inner
    // state (legal order: construct → reconstruct → destruct → dispose).
    fwd.construct();
    expect(inner.isConstructed).toBe(true);
    expect(fwd.isConstructed).toBe(true);

    fwd.reconstruct();
    expect(inner.status).toBe(ConstructionStatus.Constructed);

    fwd.destruct();
    expect(inner.status).toBe(ConstructionStatus.Destructed);

    fwd.dispose();
    expect(inner.status).toBe(ConstructionStatus.Disposed);
  });

  it("forwards the model setter write-through to the wrapped VM", () => {
    const hub = makeHub();
    const inner = ComponentVMOf.builder<string>()
      .name("inner")
      .model("before")
      .services(hub, makeDispatcher())
      .build();

    class NoopForwarding extends ForwardingComponentVM<string> {
      constructor() {
        super(inner);
      }
    }
    const fwd = new NoopForwarding();

    // Setting the decorator's model delegates to the wrapped instance
    // (spec/09-forwarding.md §1: the modeled component's model is settable and
    // the decorator forwards every member). Parity with C#/Python/Swift.
    fwd.model = "after";
    expect(inner.model).toBe("after");
    expect(fwd.model).toBe("after");
  });

  it("forwards hub, property stream, model publication, and selection", () => {
    const hub = makeHub();
    const inner = ComponentVMOf.builder<string>()
      .name("inner")
      .model("model")
      .services(hub, makeDispatcher())
      .build();
    const parent = CompositeVM.builder<ComponentVMOf<string>>()
      .name("parent")
      .services(hub, makeDispatcher())
      .children(() => [inner])
      .build();
    parent.construct();
    const fwd = new ForwardingComponentVM(inner);
    const changes: string[] = [];
    const subscription = fwd.propertyChanged.subscribe((name) => changes.push(name));

    expect(fwd.hub).toBe(hub);
    fwd.republishModel();
    fwd.select();
    expect(inner.isCurrent).toBe(true);
    fwd.deselect();
    expect(inner.isCurrent).toBe(false);
    expect(changes).toContain("model");
    subscription.unsubscribe();
  });

  it("is a transparent container child", () => {
    const hub = makeHub();
    const inner = ComponentVMOf.builder<string>()
      .name("inner")
      .model("model")
      .services(hub, makeDispatcher())
      .build();
    const forwarding = new ForwardingComponentVM(inner);
    const parent = CompositeVM.builder<ForwardingComponentVM<string>>()
      .name("parent")
      .services(hub, makeDispatcher())
      .children(() => [])
      .build();

    parent.add(forwarding);
    parent.construct();
    forwarding.selectCommand.execute();

    expect(parent.current).toBe(forwarding);
    expect(forwarding.isCurrent).toBe(true);
    expect(inner.isCurrent).toBe(true);
  });
});

describe("FWD-004", () => {
  it("transfers one underlying owner when an already-owned component is wrapped", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const inner = ComponentVMOf.builder<string>()
      .name("inner").model("model").services(hub, dispatcher).build();
    const oldParent = CompositeVM.builder<ComponentVMOf<string>>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const group = GroupVM.builder<ForwardingComponentVM<string>>()
      .name("group").services(hub, dispatcher).children(() => []).build();
    const destination = CompositeVM.builder<ForwardingComponentVM<string>>()
      .name("destination").services(hub, dispatcher).children(() => []).build();
    oldParent.add(inner);
    const forwarding = new ForwardingComponentVM(inner);

    group.add(forwarding);

    expect(oldParent.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([forwarding]);

    const alternateForwarding = new ForwardingComponentVM(inner);
    destination.add(alternateForwarding);
    destination.construct();
    alternateForwarding.selectCommand.execute();

    expect(group.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([alternateForwarding]);
    expect(destination.current).toBe(alternateForwarding);
    expect(inner.isCurrent).toBe(true);

    group.add(forwarding);

    expect(destination.snapshot()).toEqual([]);
    expect(destination.current).toBeNull();
    expect(group.snapshot()).toEqual([forwarding]);

    const nested = new ForwardingComponentVM(forwarding);
    destination.add(nested);
    const finalAlias = new ForwardingComponentVM(inner);
    group.add(finalAlias);

    expect(destination.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([finalAlias]);

    destination.add(nested);
    expect(group.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([nested]);

    const duplicateComposite = CompositeVM.builder<ForwardingComponentVM<string>>()
      .name("duplicate-composite").services(hub, dispatcher)
      .children(() => [new ForwardingComponentVM(inner), new ForwardingComponentVM(inner)])
      .build();
    const duplicateGroup = GroupVM.builder<ForwardingComponentVM<string>>()
      .name("duplicate-group").services(hub, dispatcher)
      .children(() => [new ForwardingComponentVM(inner), new ForwardingComponentVM(inner)])
      .build();

    expect(() => duplicateComposite.construct()).toThrow(/duplicate canonical child identity/);
    expect(() => duplicateGroup.construct()).toThrow(/duplicate canonical child identity/);
  });

  it("transfers a wrapped composite that another composite owns", () => {
    const hub = makeHub();
    const dispatcher = makeDispatcher();
    const inner = CompositeVM.builder<ComponentVM>()
      .name("inner").services(hub, dispatcher).children(() => []).build();
    const old = CompositeVM.builder<CompositeVM<ComponentVM>>()
      .name("old").services(hub, dispatcher).children(() => []).build();
    const group = GroupVM.builder<ForwardingCompositeVM<ComponentVM>>()
      .name("group").services(hub, dispatcher).children(() => []).build();
    const destination = CompositeVM.builder<ForwardingCompositeVM<ComponentVM>>()
      .name("destination").services(hub, dispatcher).children(() => []).build();
    old.add(inner);
    const decorator = new ForwardingCompositeVM(inner);

    group.add(decorator);

    expect(old.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([decorator]);

    destination.add(decorator);

    expect(old.snapshot()).toEqual([]);
    expect(group.snapshot()).toEqual([]);
    expect(destination.snapshot()).toEqual([decorator]);

    destination.construct();
    decorator.selectCommand.execute();

    expect(destination.current).toBe(decorator);
    expect(decorator.isCurrent).toBe(true);
    expect(inner.isCurrent).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// FWD-002
// ---------------------------------------------------------------------------

describe("FWD-002", () => {
  it("Selective override replaces a single behavior", () => {
    const hub = makeHub();
    const inner = ComponentVMOf.builder<string>()
      .name("inner")
      .hint("inner-hint")
      .model("m")
      .services(hub, makeDispatcher())
      .build();

    class OverrideHint extends ForwardingComponentVM<string> {
      constructor() { super(inner); }
      override get hint(): string { return "OVERRIDE"; }
    }

    const fwd = new OverrideHint();

    // Overridden member returns the override value; the wrapped VM is unchanged.
    expect(fwd.hint).toBe("OVERRIDE");
    expect(inner.hint).toBe("inner-hint");

    // All other members still delegate to the wrapped VM unchanged (spec FWD-002).
    expect(fwd.name).toBe(inner.name);
    expect(fwd.type).toBe(inner.type);
    expect(fwd.isConstructed).toBe(inner.isConstructed);
    expect(fwd.status).toBe(inner.status);
    expect(fwd.isCurrent).toBe(inner.isCurrent);
    expect(fwd.model).toBe(inner.model);
    expect(fwd.modeledHint).toBe(inner.modeledHint);

    // Commands still delegate (same instances as the wrapped VM's).
    expect(fwd.selectCommand).toBe(inner.selectCommand);
    expect(fwd.deselectCommand).toBe(inner.deselectCommand);
    expect(fwd.selectNextCommand).toBe(inner.selectNextCommand);
    expect(fwd.selectPreviousCommand).toBe(inner.selectPreviousCommand);
    expect(fwd.reconstructCommand).toBe(inner.reconstructCommand);
  });
});

// ---------------------------------------------------------------------------
// FWD-003
// ---------------------------------------------------------------------------

describe("FWD-003", () => {
  it("ForwardingCompositeVM forwards iteration", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm1 = ComponentVM.builder().name("vm1").services(hub, disp).build();
    const vm2 = ComponentVM.builder().name("vm2").services(hub, disp).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [vm1, vm2])
      .build();
    composite.construct();

    class NoopFwdComposite extends ForwardingCompositeVM<ComponentVM> {
      constructor() { super(composite); }
    }

    const fwd = new NoopFwdComposite();
    const items = [...fwd];

    expect(items).toEqual([vm1, vm2]);
  });

  it("ForwardingCompositeVM forwards setAt to wrapped (parity with C# this[int] setter)", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm1 = ComponentVM.builder().name("vm1").services(hub, disp).build();
    const vm2 = ComponentVM.builder().name("vm2").services(hub, disp).build();
    const vm3 = ComponentVM.builder().name("vm3").services(hub, disp).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [vm1, vm2])
      .build();
    composite.construct();

    class NoopFwdComposite extends ForwardingCompositeVM<ComponentVM> {
      constructor() { super(composite); }
    }

    const fwd = new NoopFwdComposite();
    fwd.setAt(1, vm3);

    expect([...composite]).toEqual([vm1, vm3]);
  });

  it("ForwardingCompositeVM delegates the complete composite surface", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm1 = ComponentVM.builder().name("vm1").services(hub, disp).build();
    const vm2 = ComponentVM.builder().name("vm2").services(hub, disp).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [vm1, vm2])
      .build();
    composite.construct();
    const fwd = new ForwardingCompositeVM(composite);
    let membershipChanges = 0;
    const membership = fwd.subscribeMembership(() => { membershipChanges++; });

    expect(fwd.hub).toBe(hub);
    expect(fwd.supportsChildSelection).toBe(true);
    expect(fwd.currentChild).toBeNull();
    expect(fwd.snapshot()).toEqual([vm1, vm2]);
    expect(fwd.canSelectComponent(vm1)).toBe(true);
    fwd.selectComponent(vm1);
    expect(fwd.current).toBe(vm1);
    fwd.current = vm2;
    expect(composite.current).toBe(vm2);
    fwd.deselectComponent(vm2);
    expect(fwd.current).toBeNull();
    fwd.selectChild(vm1);
    expect(fwd.currentChild).toBe(vm1);
    fwd.deselectChild(vm1);
    expect(fwd.currentChild).toBeNull();
    fwd.move(0, 1);
    expect(fwd.snapshot()).toEqual([vm2, vm1]);
    expect(membershipChanges).toBe(1);
    membership.unsubscribe();
  });

  it("ForwardingCompositeVM forwards the eleven lifecycle and selection methods to the wrapped composite", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm1 = ComponentVM.builder().name("vm1").services(hub, disp).build();
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(hub, disp)
      .children(() => [vm1])
      .build();
    const fwd = new ForwardingCompositeVM(composite);
    const spies = {
      canConstruct: vi.spyOn(composite, "canConstruct").mockReturnValue(true),
      construct: vi.spyOn(composite, "construct").mockImplementation(() => {}),
      canDestruct: vi.spyOn(composite, "canDestruct").mockReturnValue(true),
      destruct: vi.spyOn(composite, "destruct").mockImplementation(() => {}),
      canReconstruct: vi.spyOn(composite, "canReconstruct").mockReturnValue(true),
      reconstruct: vi.spyOn(composite, "reconstruct").mockImplementation(() => {}),
      dispose: vi.spyOn(composite, "dispose").mockImplementation(() => {}),
      canSelect: vi.spyOn(composite, "canSelect").mockReturnValue(true),
      select: vi.spyOn(composite, "select").mockImplementation(() => {}),
      canDeselect: vi.spyOn(composite, "canDeselect").mockReturnValue(true),
      deselect: vi.spyOn(composite, "deselect").mockImplementation(() => {}),
    };

    expect(fwd.canConstruct()).toBe(true);
    fwd.construct();
    expect(fwd.canDestruct()).toBe(true);
    fwd.destruct();
    expect(fwd.canReconstruct()).toBe(true);
    fwd.reconstruct();
    fwd.dispose();
    expect(fwd.canSelect()).toBe(true);
    fwd.select();
    expect(fwd.canDeselect()).toBe(true);
    fwd.deselect();

    for (const spy of Object.values(spies)) {
      expect(spy).toHaveBeenCalledTimes(1);
    }
  });
});

// ---------------------------------------------------------------------------
// FWD-005
// ---------------------------------------------------------------------------

class OwningDecorator extends ForwardingComponentVM<string> {
  register(resource: () => void): void {
    this.own(resource);
  }
}

class OwningCompositeDecorator extends ForwardingCompositeVM<ComponentVM> {
  register(resource: () => void): void {
    this.own(resource);
  }
}

describe("FWD-005", () => {
  function makeInner() {
    return ComponentVMOf.builder<string>()
      .name("inner")
      .model("m")
      .services(makeHub(), makeDispatcher())
      .build();
  }

  it("decorators register owned resources on the wrapped component", () => {
    const inner = makeInner();
    const first = new OwningDecorator(inner);
    const second = new OwningDecorator(first);
    const released: string[] = [];
    first.register(() => released.push("r1"));
    second.register(() => released.push("r2"));
    inner.construct();

    second.dispose();

    expect(inner.status).toBe(ConstructionStatus.Disposed);
    expect(released).toEqual(["r2", "r1"]);

    first.register(() => released.push("r3"));
    expect(released).toEqual(["r2", "r1", "r3"]);

    first.dispose();
    second.dispose();
    inner.dispose();
    expect(released).toEqual(["r2", "r1", "r3"]);
  });

  it("releases decorator registrations when the wrapped component is disposed directly", () => {
    const inner = makeInner();
    const first = new OwningDecorator(inner);
    const second = new OwningDecorator(first);
    const released: string[] = [];
    first.register(() => released.push("r1"));
    second.register(() => released.push("r2"));

    inner.dispose();

    expect(released).toEqual(["r2", "r1"]);
    second.dispose();
    expect(released).toEqual(["r2", "r1"]);
  });

  it("composite decorators register owned resources on the wrapped composite", () => {
    const inner = CompositeVM.builder<ComponentVM>()
      .name("inner").services(makeHub(), makeDispatcher()).children(() => []).build();
    const decorator = new OwningCompositeDecorator(inner);
    const released: string[] = [];
    decorator.register(() => released.push("r1"));
    decorator.register(() => released.push("r2"));
    inner.construct();

    decorator.dispose();

    expect(inner.status).toBe(ConstructionStatus.Disposed);
    expect(released).toEqual(["r2", "r1"]);

    decorator.register(() => released.push("r3"));
    expect(released).toEqual(["r2", "r1", "r3"]);

    decorator.dispose();
    inner.dispose();
    expect(released).toEqual(["r2", "r1", "r3"]);
  });
});
