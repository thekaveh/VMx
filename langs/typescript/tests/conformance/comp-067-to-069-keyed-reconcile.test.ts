/**
 * COMP-067 to COMP-069 — the keyed reconcile of a composite: one reset for all
 * changes, `current` and the removed children, duplicate keys and failures
 * (spec/06-composite-vm.md §4.5, ADR-0451).
 */
import { beforeEach, describe, expect, it } from "vitest";
import {
  CollectionChangedMessage,
  ComponentVMBase,
  CompositeVM,
  ConstructionStatus,
  MessageHub,
  PropertyChangedMessage,
  reconcile,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

interface Item {
  readonly key: string;
  readonly value: number;
}

const RESET = ["local reset", "hub reset"];
const dispatcher = RxDispatcher.immediate();

let hub: MessageHub;
let log: string[];
let a: Row;
let b: Row;
let c: Row;
let composite: CompositeVM<Row>;

/** A child with a key and a value, which records the end of its life. */
class Row extends ComponentVMBase {
  readonly key: string;
  value: number;
  failsConstruct = false;
  failsDestruct = false;

  constructor(item: Item) {
    super({ name: item.key, hub, dispatcher });
    this.key = item.key;
    this.value = item.value;
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    if (this.failsConstruct) throw new Error(`construct ${this.key} failed`);
  }

  protected override _onDestruct(): void {
    super._onDestruct();
    log.push(`destruct ${this.key}`);
    if (this.failsDestruct) throw new Error(`destruct ${this.key} failed`);
  }

  protected override _onDispose(): void {
    super._onDispose();
    log.push(`dispose ${this.key}`);
  }
}

const row = (key: string): Row => new Row({ key, value: 0 });

function create(item: Item): Row {
  log.push(`create ${item.key}`);
  return new Row(item);
}

function update(child: Row, item: Item): void {
  log.push(`update ${child.key}`);
  child.value = item.value;
}

/** Reconciles with one item for each letter of `keys`. `log` then holds what the call did. */
function run(
  keys: string,
  options: {
    value?: number;
    childKey?: (child: Row) => string;
    create?: (item: Item) => Row;
    update?: (child: Row, item: Item) => void;
  } = {},
): void {
  log.length = 0;
  reconcile(
    composite,
    [...keys].map((key) => ({ key, value: options.value ?? 1 })),
    {
      itemKey: (item) => item.key,
      childKey: options.childKey ?? ((child) => child.key),
      create: options.create ?? create,
      update: options.update ?? update,
    },
  );
}

const keys = (): string => [...composite].map((child) => child.key).join("");

beforeEach(() => {
  hub = new MessageHub();
  log = [];
  a = row("a");
  b = row("b");
  c = row("c");
  composite = CompositeVM.builder<Row>()
    .name("palette")
    .services(hub, dispatcher)
    .children(() => [a, b, c])
    .autoConstructOnAdd(true)
    .build();
  composite.construct();
  composite.collectionChanged.subscribe((event) => log.push(`local ${event.action}`));
  hub.messages.subscribe((message) => {
    if (message instanceof CollectionChangedMessage) log.push(`hub ${message.action}`);
    if (message instanceof PropertyChangedMessage && message.sender === composite) {
      log.push(`hub ${message.propertyName}`);
    }
  });
});

describe("COMP-067", () => {
  it("adds, updates in place, moves and removes with one reset", () => {
    run("cbd");

    expect(log).toEqual([
      ...["update c", "update b", "create d"],
      ...RESET,
      ...["destruct a", "dispose a"],
    ]);
    expect(keys()).toBe("cbd");
    expect(composite.at(0)).toBe(c);
    expect(composite.at(1)).toBe(b);
    expect([c.value, b.value]).toEqual([1, 1]);
    for (const child of composite) expect(child.status).toBe(ConstructionStatus.Constructed);
    expect(a.status).toBe(ConstructionStatus.Disposed);
  });

  it("publishes nothing when the members and their order stay", () => {
    run("abc", { value: 2 });

    expect(log).toEqual(["update a", "update b", "update c"]);
    expect([...composite]).toEqual([a, b, c]);
    expect([...composite].map((child) => child.value)).toEqual([2, 2, 2]);
  });

  it("keeps every child in a new order", () => {
    run("acb");

    expect(log).toEqual(["update a", "update c", "update b", ...RESET]);
    expect([...composite]).toEqual([a, c, b]);
  });

  it("removes every child once for an empty snapshot", () => {
    run("");
    expect(log).toEqual([
      ...RESET,
      ...["destruct a", "dispose a", "destruct b", "dispose b", "destruct c", "dispose c"],
    ]);

    run("");
    expect(log).toEqual([]);
  });
});

describe("COMP-068", () => {
  it("keeps current through a move and clears it with its child, before the reset", () => {
    composite.current = b;

    run("cba");
    expect(log).toEqual(["update c", "update b", "update a", ...RESET]);
    expect(composite.current).toBe(b);
    expect(b.isCurrent).toBe(true);

    run("ca");
    expect(log).toEqual([
      ...["hub current", "update c", "update a"],
      ...RESET,
      ...["destruct b", "dispose b"],
    ]);
    expect(composite.current).toBeNull();
  });

  it("disposes every removed child and throws the first failure", () => {
    a.destruct();
    b.failsDestruct = true;

    expect(() => {
      run("");
    }).toThrow("destruct b failed");

    expect(log).toEqual([
      ...RESET,
      ...["dispose a", "destruct b", "dispose b", "destruct c", "dispose c"],
    ]);
    expect(composite.count).toBe(0);
  });

  it("does not dispose a removed child that has an owner again", () => {
    run("bz", { create: () => a });

    expect(log).toEqual(["update b", ...RESET, "destruct c", "dispose c"]);
    expect([...composite]).toEqual([b, a]);
    expect(a.status).toBe(ConstructionStatus.Constructed);
  });
});

describe("COMP-069", () => {
  it("changes nothing for duplicate keys", () => {
    expect(() => {
      run("xx");
    }).toThrow(/items have the key x/);
    expect(log).toEqual([]);
    expect(() => {
      run("x", { childKey: () => "same" });
    }).toThrow(/children have the key same/);

    expect(log).toEqual([]);
    expect([...composite]).toEqual([a, b, c]);
  });

  it("keeps the changes so far when create fails", () => {
    expect(() => {
      run("bxyc", {
        create: (item) => {
          if (item.key === "y") throw new Error("create y failed");
          return create(item);
        },
      });
    }).toThrow("create y failed");

    expect(log).toEqual(["update b", "create x", ...RESET, "destruct a", "dispose a"]);
    expect(keys()).toBe("bxc");
  });

  it("leaves a refused child with the caller", () => {
    const broken = row("x");
    broken.failsConstruct = true;

    expect(() => {
      run("abx", { create: () => broken });
    }).toThrow("construct x failed");

    expect(log).toEqual(["update a", "update b", ...RESET, "destruct c", "dispose c"]);
    expect([...composite]).toEqual([a, b]);
    expect(broken.status).toBe(ConstructionStatus.Destructed);
  });

  it("refuses a nested reconcile before it reads a key", () => {
    const nestedKeys: string[] = [];

    run("abc", {
      update: () => {
        expect(() => {
          reconcile(composite, ["z"], {
            itemKey: (key) => key,
            childKey: (child) => {
              nestedKeys.push(child.key);
              return child.key;
            },
            create: row,
          });
        }).toThrow(/already being reconciled/);
      },
    });

    expect(nestedKeys).toEqual([]);
    expect(log).toEqual([]);
    expect([...composite]).toEqual([a, b, c]);
  });

  it("stops when a callback changes the composite", () => {
    expect(() => {
      run("abc", {
        update: () => {
          composite.add(row("z"));
        },
      });
    }).toThrow(/changed during the call/);

    expect(log).toEqual(RESET);
    expect(keys()).toBe("abcz");
  });

  it("refuses a disposed composite and runs no callback", () => {
    composite.dispose();
    const childKey = (child: Row): string => {
      log.push(`key ${child.key}`);
      return child.key;
    };

    expect(() => {
      run("abc", { childKey });
    }).toThrow(/disposed/);
    expect(log).toEqual([]);
  });
});
