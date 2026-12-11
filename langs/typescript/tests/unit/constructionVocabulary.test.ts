// One option vocabulary for constructors, create() and builders (ADR-0325, #1593).
import { describe, it, expect } from "vitest";
import {
  AggregateVM1,
  AggregateVM2,
  AggregateVM3,
  AggregateVM4,
  AggregateVM5,
  AggregateVM6,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  CompositeVMOf,
  GroupVM,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

function services() {
  return { hub: makeHub(), dispatcher: makeDispatcher() };
}

function leaf(name: string, s: ReturnType<typeof services>): () => ComponentVM {
  return () => ComponentVM.create({ name, ...s });
}

describe("constructor option vocabulary (#1593)", () => {
  it("ComponentVMOf takes model on every path", () => {
    const s = services();
    const built = [
      new ComponentVMOf({ name: "c", model: 7, ...s }),
      ComponentVMOf.create({ name: "c", model: 7, ...s }),
      ComponentVMOf.builder<number>().name("c").model(7).services(s.hub, s.dispatcher).build(),
    ];
    expect(built.map((vm) => vm.model)).toEqual([7, 7, 7]);
  });

  it("CompositeVM takes children and current on every path", () => {
    const s = services();
    const children = (): ComponentVM[] => [leaf("a", s)(), leaf("b", s)()];
    const pick = (xs: Iterable<ComponentVM>): ComponentVM | null => [...xs].at(-1) ?? null;
    const built = [
      new CompositeVM<ComponentVM>({ name: "c", children, current: pick, ...s }),
      CompositeVM.create<ComponentVM>({ name: "c", children, current: pick, ...s }),
      CompositeVM.builder<ComponentVM>()
        .name("c")
        .children(children)
        .current(pick)
        .services(s.hub, s.dispatcher)
        .build(),
    ];
    for (const vm of built) {
      vm.construct();
      expect([...vm].map((child) => child.name)).toEqual(["a", "b"]);
      expect(vm.current?.name).toBe("b");
    }
  });

  it("CompositeVMOf takes current on both paths", () => {
    const s = services();
    const toVM = (model: string): ComponentVM => leaf(model, s)();
    const pick = (xs: Iterable<ComponentVM>): ComponentVM | null => [...xs].at(0) ?? null;
    const built = [
      new CompositeVMOf<string, ComponentVM>({
        name: "c",
        childrenModels: () => ["x", "y"],
        childModelToChildViewModel: toVM,
        current: pick,
        ...s,
      }),
      CompositeVMOf.builder<string, ComponentVM>()
        .name("c")
        .childrenModels(() => ["x", "y"])
        .childModelToChildViewModel(toVM)
        .current(pick)
        .services(s.hub, s.dispatcher)
        .build(),
    ];
    for (const vm of built) {
      vm.construct();
      expect([...vm].map((child) => child.name)).toEqual(["x", "y"]);
      expect(vm.current?.name).toBe("x");
    }
  });

  it("GroupVM takes children on every path", () => {
    const s = services();
    const children = (): ComponentVM[] => [leaf("a", s)()];
    const built = [
      new GroupVM<ComponentVM>({ name: "g", children, ...s }),
      GroupVM.create<ComponentVM>({ name: "g", children, ...s }),
      GroupVM.builder<ComponentVM>().name("g").children(children).services(s.hub, s.dispatcher).build(),
    ];
    for (const vm of built) {
      vm.construct();
      expect(vm.count).toBe(1);
    }
  });

  it("aggregates take component1 to componentN on both paths", () => {
    const s = services();
    const viaConstructor = [
      new AggregateVM1({ name: "a", component1: leaf("m1", s), ...s }),
      new AggregateVM2({ name: "a", component1: leaf("m1", s), component2: leaf("m2", s), ...s }),
      new AggregateVM3({
        name: "a", component1: leaf("m1", s), component2: leaf("m2", s), component3: leaf("m3", s), ...s,
      }),
      new AggregateVM4({
        name: "a", component1: leaf("m1", s), component2: leaf("m2", s), component3: leaf("m3", s),
        component4: leaf("m4", s), ...s,
      }),
      new AggregateVM5({
        name: "a", component1: leaf("m1", s), component2: leaf("m2", s), component3: leaf("m3", s),
        component4: leaf("m4", s), component5: leaf("m5", s), ...s,
      }),
      new AggregateVM6({
        name: "a", component1: leaf("m1", s), component2: leaf("m2", s), component3: leaf("m3", s),
        component4: leaf("m4", s), component5: leaf("m5", s), component6: leaf("m6", s), ...s,
      }),
    ];
    viaConstructor.forEach((vm, index) => {
      vm.construct();
      expect(vm.components().map((child) => child.name)).toEqual(
        Array.from({ length: index + 1 }, (_, i) => `m${String(i + 1)}`),
      );
    });
    const viaBuilder = AggregateVM2.builder<ComponentVM, ComponentVM>()
      .name("a")
      .component1(leaf("m1", s))
      .component2(leaf("m2", s))
      .services(s.hub, s.dispatcher)
      .build();
    viaBuilder.construct();
    expect(viaBuilder.components().map((child) => child.name)).toEqual(["m1", "m2"]);
  });

  it("a constructor without children builds an empty container", () => {
    const composite = new CompositeVM<ComponentVM>({ name: "c", ...services() });
    const group = new GroupVM<ComponentVM>({ name: "g", ...services() });
    composite.construct();
    group.construct();
    expect([composite.count, group.count]).toEqual([0, 0]);
  });

  it("ConstructorParameters reads the new signature, as member() needs", () => {
    const options: ConstructorParameters<typeof CompositeVM<ComponentVM>>[0] = {
      name: "c", children: () => [], current: () => null, ...services(),
    };
    expect(new CompositeVM<ComponentVM>(options).name).toBe("c");
  });

  it("the deprecated keys still construct the same view-models", () => {
    const s = services();
    const model = new ComponentVMOf({ name: "c", initialModel: 3, ...s });
    const composite = new CompositeVM<ComponentVM>({
      name: "c", childrenFactory: () => [leaf("a", s)()], currentSelector: (xs) => [...xs].at(0) ?? null, ...s,
    });
    const group = new GroupVM<ComponentVM>({ name: "g", childrenFactory: () => [leaf("a", s)()], ...s });
    const aggregate = new AggregateVM1({ name: "a", factory1: leaf("m1", s), ...s });
    for (const vm of [composite, group, aggregate]) vm.construct();
    expect(model.model).toBe(3);
    expect(composite.current?.name).toBe("a");
    expect(group.count).toBe(1);
    expect(aggregate.component1?.name).toBe("m1");
  });
});
