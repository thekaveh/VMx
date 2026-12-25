/**
 * The cases of `KeyedCompositeVM` that no conformance ID covers
 * (spec/06-composite-vm.md §10, ADR-0452).
 */
import { beforeEach, describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  ConstructionStatus,
  FilteredCompositeVM,
  KeyedCompositeVM,
  KeyedRetention,
  MessageHub,
  PropertyChangedMessage,
  reconcile,
  RxDispatcher,
  type ComponentVMBase,
} from "../../src/index.js";

const dispatcher = RxDispatcher.immediate();
const { Constructed, Destructed, Disposed } = ConstructionStatus;

let hub: MessageHub;
let pages: KeyedCompositeVM<string, ComponentVMBase>;
let kept: KeyedCompositeVM<string, ComponentVMBase>;

const page = (name: string): ComponentVM => new ComponentVM({ name, hub, dispatcher });
const names = (composite: Iterable<ComponentVMBase>): string[] => [...composite].map((child) => child.name);

beforeEach(() => {
  hub = new MessageHub();
  pages = new KeyedCompositeVM({ name: "pages", hub, dispatcher });
  kept = new KeyedCompositeVM({ name: "kept", hub, dispatcher, retention: KeyedRetention.RetainAll });
  pages.construct();
  kept.construct();
});

describe("KeyedCompositeVM candidates", () => {
  it("moves a child of another composite, and returns nothing to it later", () => {
    const other = new CompositeVM<ComponentVMBase>({ name: "other", hub, dispatcher });
    const child = page("x");
    other.add(child);

    expect(pages.open("a", () => child)).toBe(child);
    expect(other.count).toBe(0);
    pages.open("b", page);
    expect(child.status).toBe(Disposed);
  });

  it("refuses itself and a missing child, and disposes neither", () => {
    const a = pages.open("a", page);
    expect(() => pages.open("b", () => pages)).toThrow(/parent cycle/);
    expect(() => pages.open("b", () => null as unknown as ComponentVM)).toThrow(/must not be null/);
    expect(pages.status).toBe(Constructed);
    expect(pages.current).toBe(a);
  });

  it("takes a Disposed child out again when the setter refuses it", () => {
    const idle = new KeyedCompositeVM<string, ComponentVMBase>({ name: "idle", hub, dispatcher });
    const a = idle.open("a", page);
    const dead = page("dead");
    dead.dispose();

    expect(() => idle.open("b", () => dead)).toThrow(/not a member/);

    expect([...idle]).toEqual([a]);
    expect(idle.current).toBe(a);
    expect(idle.get("b")).toBeNull();
  });

  it("keeps the key of a child that disposed itself until close", () => {
    const a = pages.open("a", page);
    a.dispose();

    expect(pages.activeKey).toBeNull();
    expect(() => pages.open("a", page)).toThrow(/not a member/);
    expect(pages.close("a")).toBe(true);
    expect(pages.open("a", page)).not.toBe(a);
  });

  it("does not wait for a background construct", async () => {
    const scheduled = RxDispatcher.default();
    const own = new KeyedCompositeVM<string, ComponentVM>({ name: "own", hub, dispatcher: scheduled });
    own.construct();
    const slow = (name: string): ComponentVM =>
      new ComponentVM({ name, hub, dispatcher: scheduled, background: true });
    const a = own.open("a", slow);
    const b = own.open("b", slow);

    expect(b.status).toBe(ConstructionStatus.Constructing);
    expect(own.current).toBe(b);
    expect(a.status).toBe(Disposed);
    await expect.poll(() => b.status).toBe(Constructed);
  });
});

describe("KeyedCompositeVM and other changes", () => {
  it("closes the batch of the caller after the previous child is disposed", () => {
    const a = pages.open("a", page);
    const events: string[] = [];
    pages.collectionChanged.subscribe((event) => events.push(`${event.action} ${String(a.status === Disposed)}`));

    const batch = pages.batchUpdate();
    pages.open("b", page);
    expect(events).toEqual([]);
    batch.dispose();

    expect(events).toEqual(["reset true"]);
  });

  it("leaves a previous child alone that a subscriber gave another owner", () => {
    const other = new CompositeVM<ComponentVMBase>({ name: "other", hub, dispatcher });
    const a = pages.open("a", page);
    pages.collectionChanged.subscribe((event) => {
      if (event.action === "remove") other.add(a);
    });

    pages.open("b", page);

    expect([...other]).toEqual([a]);
    expect(a.status).toBe(Constructed);
  });

  it("keeps the keys through a move and a refused transfer, and drops them in a reconcile", () => {
    const a = kept.open("a", page);
    const b = kept.open("b", page);
    kept.move(0, 1);
    const closed = new CompositeVM<ComponentVMBase>({ name: "closed", hub, dispatcher });
    closed.dispose();
    expect(() => closed.add(b)).toThrow(/disposing/);
    expect([kept.get("a"), kept.get("b"), kept.activeKey]).toEqual([a, b, "b"]);

    reconcile(kept, ["b", "c"], { itemKey: (key) => key, childKey: (child) => child.name, create: page });

    expect(names(kept)).toEqual(["b", "c"]);
    expect([kept.get("a"), kept.get("b"), kept.get("c")]).toEqual([null, b, null]);
    expect(a.status).toBe(Disposed);
  });

  it("feeds a filtered view as any composite", () => {
    const view = new FilteredCompositeVM(kept, { predicate: (child) => child.name !== "a" });
    kept.open("a", page);
    kept.open("b", page);
    expect(names(view.visible)).toEqual(["b"]);
  });
});

describe("KeyedCompositeVM and callbacks", () => {
  /** Runs `action` once, at the next `Current` message of `composite`. */
  function atNextCurrent(composite: ComponentVMBase, action: () => void): void {
    const subscription = hub.messages.subscribe((message) => {
      if (message.sender !== composite || !(message instanceof PropertyChangedMessage)) return;
      subscription.unsubscribe();
      action();
    });
  }

  it("no longer holds a child that disposed itself for the active one", () => {
    const a = pages.open("a", page);
    a.dispose();
    pages.reconstruct();
    expect(pages.current).toBeNull();

    const b = pages.open("b", page);

    expect([...pages]).toEqual([a, b]);
    expect(pages.get("a")).toBe(a);
  });

  it("ends a child that disposed itself while Destructed at the next open", () => {
    const a = pages.open("a", page);
    pages.destruct();
    a.dispose();

    const b = pages.open("b", page);

    expect([...pages]).toEqual([b]);
    expect(pages.get("a")).toBeNull();
  });

  it("does not end a current child without a key", () => {
    pages.open("a", page);
    const unkeyed = page("u");
    pages.add(unkeyed);
    pages.current = unkeyed;

    const b = pages.open("b", page);

    expect(pages.current).toBe(b);
    expect(unkeyed.status).toBe(Constructed);
    expect(names(pages)).toEqual(["a", "u", "b"]);
  });

  it("ends the previous child when a handler selects a third one", () => {
    const c = pages.open("c", page);
    pages.current = null;
    const a = pages.open("a", page);
    atNextCurrent(pages, () => {
      pages.current = c;
    });

    const b = pages.open("b", page);

    expect(pages.current).toBe(c);
    expect(pages.get("b")).toBe(b);
    expect(b.status).toBe(Constructed);
    expect(a.status).toBe(Disposed);
    expect([...pages]).toEqual([c, b]);
  });

  it("gives no key to another child that a callback adds", () => {
    const [x, y] = [page("x"), page("y")];
    atNextCurrent(kept, () => {
      kept.add(y);
    });

    const b = kept.open("b", (key) => {
      kept.add(x);
      return page(key);
    });

    expect([...kept]).toEqual([x, b, y]);
    expect(kept.get("b")).toBe(b);
    for (const child of [x, y]) {
      kept.current = child;
      expect(kept.activeKey).toBeNull();
    }
  });

  it("gives the key of a failed open to no child that a dispose hook adds", () => {
    const z = page("z");
    class Failing extends ComponentVM {
      protected override _onConstruct(): void {
        throw new Error("construct failed");
      }

      protected override _onDispose(): void {
        kept.add(z);
      }
    }

    expect(() => kept.open("b", (name) => new Failing({ name, hub, dispatcher }))).toThrow("construct failed");

    expect([...kept]).toEqual([z]);
    expect(kept.get("b")).toBeNull();
  });

  it("gives the key only at its own add, and not when a callback adds the child again", () => {
    const again = (): void => {
      const child = kept.current;
      if (child === null) return;
      kept.remove(child);
      kept.add(child);
    };
    atNextCurrent(kept, again);
    const b = kept.open("b", page);
    expect([...kept]).toEqual([b]);
    expect(kept.get("b")).toBeNull();

    const a = kept.open("a", page);
    kept.current = b;
    expect(kept.activeKey).toBeNull();
    atNextCurrent(kept, again);
    expect(kept.open("a", page)).toBe(a);
    expect([...kept]).toEqual([b, a]);
    expect(kept.get("a")).toBeNull();
  });

  it("completes a switch that a callback made, and throws the first failure", () => {
    const a = pages.open("a", (name) => new ComponentVM({
      name,
      hub,
      dispatcher,
      onDestruct: () => {
        throw new Error("destruct failed");
      },
    }));
    pages.collectionChanged.subscribe((event) => {
      if (event.action !== "add") return;
      pages.current = pages.get("b");
      pages.get("b")?.dispose();
    });

    // The refusal of the setter comes before the failure of the leave.
    expect(() => pages.open("b", page)).toThrow(/not a member/);

    expect(a.status).toBe(Disposed);
    expect(pages.current).toBeNull();
    expect(names(pages)).toEqual(["b"]);
  });
});

describe("KeyedCompositeVM lifecycle", () => {
  it("refuses an unknown retention", () => {
    const create = (retention: unknown): KeyedCompositeVM<string, ComponentVM> =>
      new KeyedCompositeVM({ name: "x", hub, dispatcher, retention: retention as KeyedRetention });
    expect(() => create("RetainAll")).toThrow(TypeError);
    expect(() => create(1)).toThrow(/retention must be/);
  });

  it("does not remember a current child without a key", () => {
    kept.open("a", page);
    const unkeyed = page("u");
    kept.add(unkeyed);
    kept.current = unkeyed;

    kept.reconstruct();

    expect(kept.current).toBeNull();
  });

  it("changes neither the selection nor the active child while it is destructing", () => {
    const opened: ComponentVMBase[] = [];
    const a = pages.open("a", (name) => new ComponentVM({
      name,
      hub,
      dispatcher,
      onDestruct: () => {
        if (opened.length === 0) opened.push(pages.open("b", page));
      },
    }));

    pages.destruct();
    expect([...pages]).toEqual([a, ...opened]);
    expect(pages.current).toBeNull();

    pages.construct();
    expect(pages.current).toBe(a);
    expect(pages.get("b")).toBe(opened[0]);
  });

  it("disposes the new child when the composite is disposed during the open", () => {
    const made: ComponentVM[] = [];
    const make = (name: string): ComponentVM => {
      made.push(page(name));
      return made[made.length - 1] as ComponentVM;
    };
    const a = pages.open("a", page);
    expect(() => pages.open("b", (key) => {
      pages.dispose();
      return make(key);
    })).toThrow(/disposing/);

    kept.collectionChanged.subscribe(() => {
      kept.dispose();
    });
    expect(() => kept.open("b", make)).toThrow(/disposing/);

    expect([a, ...made, pages, kept].map((vm) => vm.status)).toEqual(Array(5).fill(Disposed));
  });

  it("prefers a selection made while it is destructed", () => {
    kept.open("a", page);
    kept.destruct();
    const b = kept.open("b", page);
    expect(b.status).toBe(Destructed);

    kept.construct();

    expect(kept.current).toBe(b);
    expect(names(kept)).toEqual(["a", "b"]);
  });

  it("switches to a child that the open added while it was destructed", () => {
    const a = pages.open("a", page);
    const b = pages.open("b", (key) => {
      pages.destruct();
      return page(key);
    });

    expect([...pages]).toEqual([b]);
    expect(pages.current).toBe(b);
    expect(a.status).toBe(Disposed);
  });
});
