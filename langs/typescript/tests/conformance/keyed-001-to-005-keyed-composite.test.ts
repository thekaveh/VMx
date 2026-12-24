/**
 * KEYED-001 to KEYED-005 — a composite that opens one child per key: opening and
 * finding a child, the leave of the previous one, failures, close and other
 * changes, re-entrant calls and reconstruct (spec/06-composite-vm.md §10,
 * ADR-0452).
 *
 * TypeScript runs on one thread, so the cross-thread clause of KEYED-005 does
 * not apply.
 */
import { beforeEach, describe, expect, it } from "vitest";
import {
  CollectionChangedMessage,
  ComponentVMBase,
  CompositeVM,
  ConstructionStatus,
  KeyedCompositeVM,
  KeyedRetention,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

const dispatcher = RxDispatcher.immediate();
const { Constructed, Destructed, Disposed } = ConstructionStatus;

let hub: MessageHub;
let log: string[];
let created: string[];

/** A child that records its construct, destruct and dispose hooks. */
class Page extends ComponentVMBase {
  failsConstruct = false;
  failsDestruct = false;

  constructor(name: string) {
    super({ name, hub, dispatcher });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  protected override _onConstruct(): void {
    log.push(`construct ${this.name}`);
    if (this.failsConstruct) throw new Error(`construct ${this.name} failed`);
  }

  protected override _onDestruct(): void {
    log.push(`destruct ${this.name}`);
    if (this.failsDestruct) throw new Error(`destruct ${this.name} failed`);
  }

  protected override _onDispose(): void {
    super._onDispose();
    log.push(`dispose ${this.name}`);
  }
}

type Pages = KeyedCompositeVM<string, Page>;

function create(key: string): Page {
  created.push(key);
  return new Page(key);
}

/** A Constructed composite, whose hub messages go to `log`. */
function pages(retention?: KeyedRetention): Pages {
  const composite: Pages = new KeyedCompositeVM({
    name: "pages",
    hub,
    dispatcher,
    ...(retention === undefined ? {} : { retention }),
  });
  composite.construct();
  hub.messages.subscribe((message) => {
    if (message.sender !== composite) return;
    if (message instanceof CollectionChangedMessage) log.push(message.action);
    if (message instanceof PropertyChangedMessage) log.push(message.propertyName);
  });
  return composite;
}

const names = (composite: Iterable<Page>): string => [...composite].map((page) => page.name).join("");

beforeEach(() => {
  hub = new MessageHub();
  log = [];
  created = [];
});

describe("KEYED-001", () => {
  it("opens one child per key, and finds and selects it again", () => {
    const composite = pages(KeyedRetention.RetainAll);
    const seen: (Page | null)[] = [];
    composite.collectionChanged.subscribe(() => seen.push(composite.get("a")));

    const a = composite.open("a", create);

    expect(created).toEqual(["a"]);
    expect([...composite]).toEqual([a]);
    expect(a.status).toBe(Constructed);
    expect(composite.current).toBe(a);
    expect(composite.activeKey).toBe("a");
    expect(composite.get("a")).toBe(a);
    expect(seen).toEqual([a]);
    expect(composite.get("b")).toBeNull();

    composite.open("b", create);
    expect(composite.activeKey).toBe("b");
    expect(composite.open("a", create)).toBe(a);
    expect(created).toEqual(["a", "b"]);
    expect(composite.current).toBe(a);
    expect(composite.activeKey).toBe("a");

    const unkeyed = new Page("u");
    composite.add(unkeyed);
    composite.current = unkeyed;
    expect(composite.activeKey).toBeNull();

    composite.current = null;
    expect(composite.activeKey).toBeNull();
    expect(names(composite)).toBe("abu");
  });

  it("opens a key before the construct", () => {
    const composite: Pages = new KeyedCompositeVM({ name: "pages", hub, dispatcher });

    const a = composite.open("a", create);
    expect(composite.current).toBe(a);
    expect(a.status).toBe(Destructed);

    composite.construct();
    expect(composite.current).toBe(a);
    expect(a.status).toBe(Constructed);
  });
});

describe("KEYED-002", () => {
  it("ends the previous child after the switch", () => {
    const composite = pages();
    const a = composite.open("a", create);
    log.length = 0;

    const b = composite.open("b", create);

    expect(log).toEqual(["construct b", "add", "current", "remove", "destruct a", "dispose a"]);
    expect(a.status).toBe(Disposed);
    expect([...composite]).toEqual([b]);
    expect(composite.get("a")).toBeNull();
    expect(composite.current).toBe(b);
  });

  it("ends only the child that an open replaces", () => {
    const composite = pages();
    const b = composite.open("b", create);
    composite.current = null;
    const c = composite.open("c", create);
    expect(b.status).toBe(Constructed);
    expect(composite.get("b")).toBe(b);

    composite.current = b;
    expect(c.status).toBe(Constructed);
    expect(composite.get("c")).toBe(c);

    created.length = 0;
    expect(composite.open("c", create)).toBe(c);
    expect(created).toEqual([]);
    expect(b.status).toBe(Disposed);
    expect(names(composite)).toBe("c");

    const subscription = hub.messages.subscribe((message) => {
      if (message.sender !== composite || !(message instanceof PropertyChangedMessage)) return;
      subscription.unsubscribe();
      composite.current = c;
    });
    const d = composite.open("d", create);
    expect(composite.current).toBe(c);
    expect(c.status).toBe(Constructed);
    expect(composite.activeKey).toBe("c");
    expect([...composite]).toEqual([c, d]);
  });

  it("ends the child that was active before a destruct", () => {
    const composite = pages();
    const a = composite.open("a", create);
    composite.destruct();
    const b = composite.open("b", create);
    composite.construct();

    expect(a.status).toBe(Disposed);
    expect([...composite]).toEqual([b]);
    expect(composite.get("a")).toBeNull();
    expect(composite.current).toBe(b);
    expect(b.status).toBe(Constructed);
  });

  it("keeps the previous child with RetainAll", () => {
    const composite = pages(KeyedRetention.RetainAll);
    const a = composite.open("a", create);
    const b = composite.open("b", create);

    expect(a.status).toBe(Constructed);
    expect(composite.current).toBe(b);
    expect([...composite]).toEqual([a, b]);
    expect(composite.get("a")).toBe(a);
  });
});

describe("KEYED-003", () => {
  it("keeps the previous child when the create or the add fails", () => {
    const composite = pages();
    const a = composite.open("a", create);
    const other = new CompositeVM<Page>({ name: "other", hub, dispatcher });
    const owned = new Page("owned");
    owned.failsConstruct = true;
    other.add(owned);
    const failing = new Page("b");
    failing.failsConstruct = true;

    const cases: [create: () => Page, error: RegExp][] = [
      [() => { throw new Error("create failed"); }, /create failed/],
      [() => failing, /construct b failed/],
      [() => a, /already contains/],
      [() => owned, /construct owned failed/],
    ];
    for (const [createB, error] of cases) {
      log.length = 0;
      expect(() => composite.open("b", createB)).toThrow(error);

      expect([...composite]).toEqual([a]);
      expect(composite.current).toBe(a);
      expect(a.status).toBe(Constructed);
      expect(composite.activeKey).toBe("a");
      expect(composite.get("a")).toBe(a);
      expect(composite.get("b")).toBeNull();
      expect(log.filter((entry) => ["add", "remove", "current"].includes(entry))).toEqual([]);
    }

    expect(failing.status).toBe(Disposed);
    expect(failing._parent).toBeNull();
    expect([...other]).toEqual([owned]);
    expect(owned.status).toBe(Destructed);
  });

  it("completes the switch before it throws a failure of the leave", () => {
    const composite = pages();
    const a = composite.open("a", create);
    a.failsDestruct = true;

    expect(() => composite.open("b", create)).toThrow("destruct a failed");

    expect(names(composite)).toBe("b");
    expect(composite.activeKey).toBe("b");
    expect(composite.current).toBe(composite.get("b"));
    expect(a.status).toBe(Disposed);
  });
});

describe("KEYED-004", () => {
  it("closes a key, and drops the key of a child that leaves in another way", () => {
    const composite = pages(KeyedRetention.RetainAll);
    const [a, b, c, d, e, f] = [..."abcdef"].map((key) => composite.open(key, create)) as [
      Page, Page, Page, Page, Page, Page,
    ];
    log.length = 0;

    expect(composite.close("x")).toBe(false);
    expect(composite.close("a")).toBe(true);
    expect(composite.close("f")).toBe(true);
    expect(log).toEqual([
      "remove", "destruct a", "dispose a", "current", "remove", "destruct f", "dispose f",
    ]);
    expect([a.status, f.status]).toEqual([Disposed, Disposed]);
    expect(names(composite)).toBe("bcde");
    expect(composite.current).toBeNull();
    expect(composite.activeKey).toBeNull();

    composite.remove(b);
    expect(composite.get("b")).toBeNull();
    composite.setAt(0, new Page("n"));
    expect(composite.get("c")).toBeNull();
    new CompositeVM<Page>({ name: "other", hub, dispatcher }).add(d);
    expect(composite.get("d")).toBeNull();
    expect(composite.get("e")).toBe(e);
    composite.clear();
    expect(composite.get("e")).toBeNull();
    expect([b, c, d, e].map((page) => page.status)).toEqual(Array(4).fill(Constructed));

    for (const page of [b, c, d, e]) composite.add(page);
    composite.current = d;
    expect([..."bcde"].map((key) => composite.get(key))).toEqual([null, null, null, null]);
    expect(composite.activeKey).toBeNull();
    created.length = 0;
    composite.open("b", create);
    expect(created).toEqual(["b"]);

    composite.dispose();
    expect(composite.get("b")).toBeNull();
    expect(composite.activeKey).toBeNull();
    expect(composite.close("b")).toBe(false);
    const late = new Page("late");
    expect(() => composite.open("b", () => late)).toThrow(/disposing/);
    expect(late.status).toBe(Disposed);
  });
});

describe("KEYED-005", () => {
  it("refuses an open or a close while one runs", () => {
    const composite = pages(KeyedRetention.RetainAll);
    const a = composite.open("a", create);

    const b = composite.open("b", (key) => {
      expect(() => composite.open("c", create)).toThrow(/already opening or closing/);
      expect(() => composite.close("a")).toThrow(/already opening or closing/);
      return create(key);
    });

    expect(created).toEqual(["a", "b"]);
    expect(composite.get("a")).toBe(a);
    expect(composite.current).toBe(b);
    expect(composite.close("a")).toBe(true);
  });

  it("restores the active key at a reconstruct", () => {
    const composite = pages(KeyedRetention.RetainAll);
    const a = composite.open("a", create);
    const b = composite.open("b", create);

    composite.open("a", create);
    composite.reconstruct();
    expect(composite.current).toBe(a);
    expect(composite.activeKey).toBe("a");
    expect([a.status, b.status]).toEqual([Constructed, Constructed]);

    composite.current = null;
    composite.reconstruct();
    expect(composite.current).toBeNull();

    composite.open("a", create);
    composite.destruct();
    composite.remove(a);
    composite.construct();
    expect(composite.current).toBeNull();
  });
});
