// Builder entries take their type-carrying setter values as optional arguments,
// so the compiler infers the type arguments that a later setter cannot change
// (ADR-0328, #1584). A passed argument is set as its setter would set it, even
// when it is undefined; an absent argument sets nothing.
import { describe, expect, expectTypeOf, it } from "vitest";
import {
  AggregateVM1,
  AggregateVM6,
  BuilderValidationError,
  ComponentVM,
  ComponentVMOf,
  CompositeVM,
  CompositeVMOf,
  FormVM,
  GroupVM,
  MessageHub,
  ReadonlyComponentVMOf,
  RelayCommandOf,
  RxDispatcher,
} from "../../src/index.js";

const hub = new MessageHub();
const dispatcher = RxDispatcher.immediate();

// docs-snippet:start builder-inference
interface UserModel {
  name: string;
  email: string;
}

const alice: UserModel = { name: "Alice", email: "alice@example.com" };
const aliceVM = ComponentVMOf.builder(alice)
  .name("alice-card")
  .services(hub, dispatcher)
  .build();
// docs-snippet:end builder-inference

const leaf = () =>
  ComponentVMOf.builder(alice).name("leaf").services(hub, dispatcher).build();
const plain = (): ComponentVM =>
  ComponentVM.builder().name("plain").services(hub, dispatcher).build();

describe("builder entries infer their type arguments", () => {
  it("types a leaf from its model argument", () => {
    expectTypeOf(aliceVM).toEqualTypeOf<ComponentVMOf<UserModel>>();
    expect(aliceVM.model).toBe(alice);
  });

  it("types a read-only leaf from its model argument", () => {
    const vm = ReadonlyComponentVMOf.builder(alice)
      .name("readonly")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(vm).toEqualTypeOf<ReadonlyComponentVMOf<UserModel>>();
    expect(vm.model).toBe(alice);
  });

  it("types a composite from its children argument", () => {
    const tabs = CompositeVM.builder(() => [leaf()])
      .name("tabs")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(tabs).toEqualTypeOf<CompositeVM<ComponentVMOf<UserModel>>>();
  });

  it("types a modeled composite from its two mapping arguments", () => {
    const list = CompositeVMOf.builder(
      () => [alice],
      (m) => ComponentVMOf.builder(m).name(m.name).services(hub, dispatcher).build(),
    )
      .name("list")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(list).toEqualTypeOf<
      CompositeVMOf<UserModel, ComponentVMOf<UserModel>>
    >();
  });

  it("types a group from its children argument", () => {
    const group = GroupVM.builder(() => [leaf()])
      .name("group")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(group).toEqualTypeOf<GroupVM<ComponentVMOf<UserModel>>>();
  });

  it("types an aggregate of one and of six from their component arguments", () => {
    const one = AggregateVM1.builder(() => leaf())
      .name("one")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(one).toEqualTypeOf<AggregateVM1<ComponentVMOf<UserModel>>>();

    const six = AggregateVM6.builder(
      () => leaf(),
      () => plain(),
      () => plain(),
      () => plain(),
      () => plain(),
      () => plain(),
    )
      .name("six")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(six).toEqualTypeOf<
      AggregateVM6<
        ComponentVMOf<UserModel>,
        ComponentVM,
        ComponentVM,
        ComponentVM,
        ComponentVM,
        ComponentVM
      >
    >();
  });

  it("types a form from its initial argument", () => {
    const form = FormVM.builder(alice)
      .persister(() => Promise.resolve())
      .build();
    expectTypeOf(form).toEqualTypeOf<FormVM<UserModel>>();
  });

  it("types a parameterized command from its task argument", () => {
    const seen: number[] = [];
    const command = RelayCommandOf.builder((n: number) => {
      seen.push(n);
    }).build();
    expectTypeOf(command).toEqualTypeOf<RelayCommandOf<number>>();
    command.execute(3);
    expect(seen).toEqual([3]);
  });

  it("keeps explicit type arguments and the no-argument form compiling", () => {
    const typed = ComponentVMOf.builder<UserModel>()
      .model(alice)
      .name("typed")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(typed).toEqualTypeOf<ComponentVMOf<UserModel>>();

    const explicit = CompositeVMOf.builder<
      UserModel,
      ComponentVMOf<UserModel>
    >()
      .childrenModels(() => [alice])
      .childModelToChildViewModel((m) =>
        ComponentVMOf.builder(m).name(m.name).services(hub, dispatcher).build(),
      )
      .name("explicit")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(explicit).toEqualTypeOf<
      CompositeVMOf<UserModel, ComponentVMOf<UserModel>>
    >();

    const explicitSix = AggregateVM6.builder<
      ComponentVMOf<UserModel>,
      ComponentVM,
      ComponentVM,
      ComponentVM,
      ComponentVM,
      ComponentVM
    >(
      () => leaf(),
      () => plain(),
      () => plain(),
      () => plain(),
      () => plain(),
      () => plain(),
    )
      .name("explicit-six")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(explicitSix).toEqualTypeOf<
      AggregateVM6<
        ComponentVMOf<UserModel>,
        ComponentVM,
        ComponentVM,
        ComponentVM,
        ComponentVM,
        ComponentVM
      >
    >();
  });

  it("keeps an explicit undefined model and treats no argument as unset", () => {
    const maybe = ComponentVMOf.builder<string | undefined>(undefined)
      .name("maybe")
      .services(hub, dispatcher)
      .build();
    expectTypeOf(maybe.model).toEqualTypeOf<string | undefined>();
    expect(maybe.model).toBeUndefined();

    expect(() =>
      ComponentVMOf.builder<string | undefined>()
        .name("unset")
        .services(hub, dispatcher)
        .build(),
    ).toThrow(BuilderValidationError);
  });
});
