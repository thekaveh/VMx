/**
 * Edge cases of `reconcile` beside COMP-067 to COMP-069 (spec/06 §4.5, ADR-0451).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  ComponentVMBase,
  CompositeVM,
  ConstructionStatus,
  ForwardingCompositeVM,
  GroupVM,
  type IVmCollection,
  MessageHub,
  reconcile,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

const hub = new MessageHub();
const dispatcher = RxDispatcher.immediate();

type Rows = IVmCollection<ComponentVM> & ComponentVMBase;

const row = (name: string): ComponentVM =>
  ComponentVM.builder().name(name).services(hub, dispatcher).build();

function composite(
  names: string,
  onCurrentChanged: (current: ComponentVM | null) => void = () => {},
): CompositeVM<ComponentVM> {
  const rows = CompositeVM.builder<ComponentVM>()
    .name("rows")
    .services(hub, dispatcher)
    .children(() => [...names].map(row))
    .onCurrentChanged(onCurrentChanged)
    .build();
  rows.construct();
  return rows;
}

function group(names: string): GroupVM<ComponentVM> {
  const rows = GroupVM.builder<ComponentVM>()
    .name("rows")
    .services(hub, dispatcher)
    .children(() => [...names].map(row))
    .build();
  rows.construct();
  return rows;
}

function actions(rows: Rows): string[] {
  const recorded: string[] = [];
  rows.collectionChanged.subscribe((event) => recorded.push(event.action));
  return recorded;
}

function apply(
  rows: Rows,
  names: Iterable<string>,
  options: {
    create?: (name: string) => ComponentVM;
    update?: (child: ComponentVM, name: string) => void;
  } = {},
): void {
  reconcile(rows, names, {
    itemKey: (name) => name,
    childKey: (child) => child.name,
    create: options.create ?? row,
    ...(options.update === undefined ? {} : { update: options.update }),
  });
}

const names = (rows: Rows): string => [...rows].map((child) => child.name).join("");

/** Every ordered selection of `size` letters. */
function arrangements(letters: string, size: number): string[] {
  if (size === 0) return [""];
  return [...letters].flatMap((letter) =>
    arrangements(letters.replace(letter, ""), size - 1).map((rest) => letter + rest),
  );
}

describe("reconcile", () => {
  it.each([
    ["composite", composite],
    ["group", group],
  ] as const)("gives a %s the order of every snapshot and keeps the children", (_kind, make) => {
    for (const wanted of [0, 1, 2, 3, 4, 5].flatMap((size) => arrangements("abcxy", size))) {
      const rows: Rows = make("abc");
      const before = new Map([...rows].map((child) => [child.name, child]));
      const recorded = actions(rows);

      apply(rows, wanted);

      expect(names(rows)).toBe(wanted);
      for (const child of rows) expect(before.get(child.name) ?? child).toBe(child);
      for (const [name, child] of before) {
        expect(child.status === ConstructionStatus.Disposed).toBe(!wanted.includes(name));
      }
      expect(recorded).toEqual(wanted === "abc" ? [] : ["reset"]);
    }
  });

  it("reads the items and every key once", () => {
    const reads: string[] = [];
    function* items(): Generator<string> {
      for (const name of "bc") {
        reads.push(`read ${name}`);
        yield name;
      }
    }

    reconcile(composite("ab"), items(), {
      itemKey: (name) => {
        reads.push(`item ${name}`);
        return name;
      },
      childKey: (child: ComponentVM) => {
        reads.push(`child ${child.name}`);
        return child.name;
      },
      create: row,
    });

    expect(reads).toEqual(["read b", "read c", "item b", "item c", "child a", "child b"]);
  });

  it("changes nothing when a key function fails or changes the collection", () => {
    const rows = composite("ab");
    const recorded = actions(rows);
    const childKey = (child: ComponentVM): string => {
      if (child.name === "a") rows.move(0, 1);
      return child.name;
    };

    expect(() => {
      reconcile(rows, "b", {
        itemKey: () => {
          throw new Error("no key");
        },
        childKey,
        create: row,
      });
    }).toThrow("no key");
    expect([names(rows), recorded]).toEqual(["ab", []]);

    expect(() => {
      reconcile(rows, "", { itemKey: String, childKey, create: row });
    }).toThrow(/changed during the call/);
    expect([names(rows), recorded]).toEqual(["ba", ["move"]]);
  });

  it("counts a key that update changes in the next reconcile", () => {
    const rows = composite("ab");
    const a = rows.at(0);
    const keys = new Map<string, string>();
    const run = (wanted: readonly string[]): void => {
      reconcile(rows, wanted, {
        itemKey: (key) => key,
        childKey: (child) => keys.get(child.name) ?? child.name,
        create: row,
        update: (child, key) => {
          keys.set(child.name, `new ${key}`);
        },
      });
    };

    run(["a", "b"]);
    expect(rows.at(0)).toBe(a);

    keys.set("b", "b");
    run(["b", "new a"]);
    expect(rows.at(1)).toBe(a);
    expect(names(rows)).toBe("ba");
  });

  it("finds a callback that replaced a placed child", () => {
    const rows = composite("ab");

    expect(() => {
      apply(rows, "ab", {
        update: (child) => {
          if (child.name === "b") rows.setAt(0, row("z"));
        },
      });
    }).toThrow(/changed during the call/);

    expect(names(rows)).toBe("zb");
  });

  it("stops when a callback disposes the collection", () => {
    const rows = composite("abc");
    const removed = rows.at(0);
    const created: string[] = [];

    expect(() => {
      apply(rows, "bxc", {
        create: (name) => {
          created.push(name);
          return row(name);
        },
        update: () => {
          rows.dispose();
        },
      });
    }).toThrow(/disposed/);

    expect(created).toEqual([]);
    expect(removed.status).toBe(ConstructionStatus.Disposed);
  });

  it("lets a reset subscriber dispose the collection but not reconcile it", () => {
    const rows = composite("abc");
    let refused = 0;
    rows.collectionChanged.subscribe(() => {
      expect(() => {
        apply(rows, "a");
      }).toThrow(/already being reconciled/);
      refused++;
      rows.dispose();
    });

    apply(rows, "cb");

    expect(refused).toBe(1);
    expect(rows.status).toBe(ConstructionStatus.Disposed);
  });

  it("still disposes a child whose removal threw after its commit", () => {
    const rows = composite("abc", (current) => {
      if (current === null) throw new Error("current callback");
    });
    const [a, b] = [rows.at(0), rows.at(1)];
    rows.current = a;

    expect(() => {
      apply(rows, "c");
    }).toThrow("current callback");

    expect(names(rows)).toBe("bc");
    expect(a.status).toBe(ConstructionStatus.Disposed);
    expect(b.status).toBe(ConstructionStatus.Constructed);
  });

  it("reports a failing reset subscriber as unhandled and returns", async () => {
    const rows = composite("ab");
    const failure = new Error("subscriber");
    rows.collectionChanged.subscribe(() => {
      throw failure;
    });

    const unhandled = await withUnhandledErrors(() => {
      apply(rows, "b");
    });

    expect(unhandled).toEqual([failure]);
    expect(names(rows)).toBe("b");
  });

  it("moves a child of another container over", () => {
    const rows = composite("ab");
    const other = group("xy");
    const x = other.at(0);

    apply(rows, "bx", { create: () => x });

    expect([names(rows), names(other)]).toEqual(["bx", "y"]);
    expect(rows.at(1)).toBe(x);
  });

  it("does not dispose a removed child that a callback gave an owner", () => {
    class Owner extends ComponentVMBase {
      get type(): ViewModelType {
        return ViewModelType.Component;
      }

      take(member: ComponentVM): void {
        this.ownMember(member);
      }
    }
    const rows = composite("abc");
    const other = group("");
    const owner = new Owner({ name: "owner", hub, dispatcher });
    const [a, b] = [rows.at(0), rows.at(1)];

    apply(rows, "c", {
      update: () => {
        other.add(a);
        owner.take(b);
      },
    });

    expect(a.status).toBe(ConstructionStatus.Constructed);
    expect(b.status).toBe(ConstructionStatus.Constructed);
  });

  it("publishes the reset of an outer batch when it closes", () => {
    const rows = composite("abc");
    const a = rows.at(0);
    const recorded = actions(rows);
    const batch = rows.batchUpdate();

    apply(rows, "cb");
    expect(recorded).toEqual([]);
    expect(a.status).toBe(ConstructionStatus.Disposed);
    batch.dispose();

    expect(recorded).toEqual(["reset"]);
  });

  it("treats a decorator and its composite as one collection", () => {
    const rows = composite("ab");
    let refusals = 0;

    apply(new ForwardingCompositeVM(rows), "ba", {
      update: () => {
        expect(() => {
          apply(rows, "");
        }).toThrow(/already being reconciled/);
        refusals++;
      },
    });

    expect(refusals).toBe(2);
    expect(names(rows)).toBe("ba");
  });
});
