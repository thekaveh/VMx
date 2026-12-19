// Every index refusal names the index and is a RangeError (#1892).

import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  GroupVM,
  MessageHub,
  ObservableList,
  RxDispatcher,
} from "../../src/index.js";

describe("index refusals name the index and are RangeErrors", () => {
  it("GroupVM.at on an empty group", () => {
    const group = GroupVM.builder<ComponentVM>()
      .name("group")
      .services(new MessageHub(), RxDispatcher.immediate())
      .children(() => [])
      .build();

    expect(() => group.at(5)).toThrow("Index 5 out of range");
    expect(() => group.at(5)).toThrow(RangeError);
  });

  it("ObservableList.removeAt on an empty list", () => {
    const list = new ObservableList<number>();

    expect(() => list.removeAt(5)).toThrow("Index 5 out of range");
    expect(() => list.removeAt(5)).toThrow(RangeError);
  });

  it("CompositeVM.move with an index past the children", () => {
    const composite = CompositeVM.builder<ComponentVM>()
      .name("composite")
      .services(new MessageHub(), RxDispatcher.immediate())
      .children(() => [])
      .build();
    composite.add(
      ComponentVM.builder().name("only").services(new MessageHub(), RxDispatcher.immediate()).build(),
    );

    expect(() => composite.move(0, 5)).toThrow("Index 5 out of range");
    expect(() => composite.move(0, 5)).toThrow(RangeError);
  });
});
