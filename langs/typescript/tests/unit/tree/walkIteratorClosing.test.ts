/**
 * Child-iterator cleanup in the iterative tree walk (spec/13-tree-utilities.md,
 * UTIL-001 to UTIL-004). An early stop, or a throwing child, closes every child
 * iterator the walk still holds, as the recursive walk did through `yield*`.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  MessageHub,
  RxDispatcher,
  ViewModelType,
  find,
  walk,
  walkExpanded,
  type IDispatcher,
  type IMessageHub,
} from "../../../src/index.js";

/**
 * A container whose children iterator counts how often it is closed. The
 * counter moves in `finally`, so it shows whether the walk returned the
 * iterator or left it open.
 */
class Container extends ComponentVMBase {
  readonly kids: ComponentVMBase[];
  closes = 0;
  throwAfterKids: string | undefined;
  failOnClose: string | undefined;

  constructor(
    hub: IMessageHub,
    dispatcher: IDispatcher,
    name: string,
    kids: ComponentVMBase[] = [],
  ) {
    super({ name, hub, dispatcher });
    this.kids = kids;
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  *[Symbol.iterator](): Iterator<ComponentVMBase> {
    try {
      for (const kid of this.kids) yield kid;
      if (this.throwAfterKids !== undefined) {
        throw new Error(this.throwAfterKids);
      }
    } finally {
      this.closes += 1;
      this.raiseCloseFailure();
    }
  }

  private raiseCloseFailure(): void {
    if (this.failOnClose !== undefined) throw new Error(this.failOnClose);
  }
}

function newContainer(name: string, kids: ComponentVMBase[] = []): Container {
  return new Container(new MessageHub(), RxDispatcher.immediate(), name, kids);
}

describe("walk closes the child iterators it holds", () => {
  it("find closes every open child iterator", () => {
    const b1 = newContainer("b1");
    const b = newContainer("b", [b1, newContainer("b2")]);
    const a = newContainer("a", [b]);
    const root = newContainer("root", [a, newContainer("c")]);

    expect(find(root, (vm) => vm === b1)).toBe(b1);

    expect([root.closes, a.closes, b.closes]).toEqual([1, 1, 1]);
  });

  it("a broken-off for...of over walk closes every open child iterator", () => {
    const b1 = newContainer("b1");
    const b = newContainer("b", [b1, newContainer("b2")]);
    const a = newContainer("a", [b]);
    const root = newContainer("root", [a]);

    for (const node of walk(root)) {
      if (node === b1) break;
    }

    expect([root.closes, a.closes, b.closes]).toEqual([1, 1, 1]);
  });

  it("a broken-off for...of over walkExpanded closes every open child iterator", () => {
    const b1 = newContainer("b1");
    const b = newContainer("b", [b1, newContainer("b2")]);
    const a = newContainer("a", [b]);
    const root = newContainer("root", [a]);

    for (const node of walkExpanded(root)) {
      if (node === b1) break;
    }

    expect([root.closes, a.closes, b.closes]).toEqual([1, 1, 1]);
  });

  it("a throwing children iterator closes its parents and keeps its own error", () => {
    const failing = newContainer("failing", [newContainer("leaf")]);
    failing.throwAfterKids = "boom";
    const root = newContainer("root", [failing]);

    expect(() => [...walk(root)]).toThrow("boom");

    expect(root.closes).toBe(1);
  });

  it("a failing close does not skip the parents, and a break reports the failure", () => {
    const b1 = newContainer("b1");
    const b = newContainer("b", [b1]);
    b.failOnClose = "close failed";
    const a = newContainer("a", [b]);
    const root = newContainer("root", [a]);

    expect(() => {
      for (const node of walk(root)) {
        if (node === b1) break;
      }
    }).toThrow("close failed");

    expect([root.closes, a.closes, b.closes]).toEqual([1, 1, 1]);
  });
});
