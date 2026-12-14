import { describe, expect, it } from "vitest";
import {
  asCapability,
  type CapabilityMap,
  type CapabilityName,
  declareCapabilities,
  hasCapability,
  type IDeletable,
  type IFilterable,
  type ISelectable,
} from "../../../src/index.js";

type IsAny<T> = 0 extends 1 & T ? true : false;

type IsExact<TActual, TExpected> = IsAny<TActual> extends true
  ? false
  : IsAny<TExpected> extends true
    ? false
    : (<T>() => T extends TActual ? 1 : 2) extends <T>() =>
          T extends TExpected ? 1 : 2
      ? (<T>() => T extends TExpected ? 1 : 2) extends <T>() =>
          T extends TActual ? 1 : 2
        ? true
        : false
      : false;

function expectExactType<_T extends true>(_value: unknown): void {}

class SelectableNode {
  constructor() {
    declareCapabilities(this, "ISelectable", "IDeletable");
  }

  canSelect(): boolean {
    return true;
  }

  select(): void {}

  canDelete(_item: unknown): boolean {
    return true;
  }

  delete(_item: unknown): void {}
}

describe("asCapability", () => {
  it("types a declared capability without a cast", () => {
    expectExactType<IsExact<keyof CapabilityMap, CapabilityName>>(true);

    const node = new SelectableNode();

    const selectable = asCapability(node, "ISelectable");
    expectExactType<IsExact<typeof selectable, ISelectable | undefined>>(true);
    expect(selectable?.canSelect()).toBe(true);

    const deletable = asCapability(node, "IDeletable");
    expectExactType<
      IsExact<typeof deletable, IDeletable<unknown> | undefined>
    >(true);
    expect(deletable?.canDelete("note")).toBe(true);
  });

  it("returns undefined for an object with the methods but no marker", () => {
    const shaped: { canSelect(): boolean; select(): void } = {
      canSelect: () => true,
      select: () => undefined,
    };

    expect(asCapability(shaped, "ISelectable")).toBeUndefined();

    if (hasCapability(shaped, "ISelectable")) {
      expect.fail("a shape without the marker is not a capability");
    } else {
      expectExactType<
        IsExact<typeof shaped, { canSelect(): boolean; select(): void }>
      >(true);
    }
  });

  it("keeps IFilterable.filter checked", () => {
    class FilterNode {
      filter: ((item: unknown) => boolean) | null = null;

      constructor() {
        declareCapabilities(this, "IFilterable");
      }

      canFilter(): boolean {
        return true;
      }
    }

    const filterable = asCapability(new FilterNode(), "IFilterable");
    expectExactType<
      IsExact<typeof filterable, IFilterable<unknown> | undefined>
    >(true);
    if (filterable !== undefined) {
      // @ts-expect-error a typed predicate is not assignable to IFilterable<unknown>.filter
      filterable.filter = (n: { title: string }) => n.title.length > 0;
    }

    // @ts-expect-error "IUnknown" is not a capability name
    asCapability({}, "IUnknown");
  });
});
