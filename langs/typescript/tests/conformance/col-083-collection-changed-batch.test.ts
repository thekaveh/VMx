// Conformance tests: COL-083 — ObservableList.collectionChanged is suppressed
// inside a batch and emits once at the outermost exit that mutated the list; a
// failing collectionChanged subscriber skips no later step of the change. See
// spec/21-collections.md §3.2, §3.3, §3.5 and ADR-0304 (ADR-0220 for the failing
// subscriber).

import { type Observable } from "rxjs";
import { describe, expect, it } from "vitest";
import { ObservableList } from "../../src/collections/observableList.js";
import { withUnhandledErrors } from "../support/helpers.js";

function fail(): never {
  throw new Error("subscriber failed");
}

type List = ObservableList<number>;

describe("COL-083", () => {
  it("a batch that mutates the list three times emits once, at the outermost exit", () => {
    const list: List = new ObservableList<number>();
    const events: string[] = [];
    list.itemAdded.subscribe(() => events.push("itemAdded"));
    list.itemReplaced.subscribe(() => events.push("itemReplaced"));
    list.reset.subscribe(() => events.push("reset"));
    list.collectionChanged.subscribe(() => events.push("collectionChanged"));
    list.propertyChanged.subscribe((name) => events.push(`property:${name}`));

    list.withBatch(() => {
      list.push(1);
      list.push(2);
      list.replace(0, 3);
    });

    expect(events).toEqual(["reset", "collectionChanged", "property:Count"]);
    expect(list.toArray()).toEqual([3, 2]);
  });

  it("a nested batch emits once, at the exit of the outermost batch", () => {
    const list: List = new ObservableList<number>();
    let emissions = 0;
    list.collectionChanged.subscribe(() => emissions++);

    list.withBatch(() => {
      list.withBatch(() => list.push(1));
      expect(emissions).toBe(0);
      list.push(2);
    });

    expect(emissions).toBe(1);
  });

  it("a batch that changes nothing emits no collectionChanged", () => {
    const list: List = new ObservableList<number>();
    let emissions = 0;
    list.collectionChanged.subscribe(() => emissions++);

    list.withBatch(() => undefined);

    expect(emissions).toBe(0);
  });

  it("a batch, an empty batch and an add: one emission per change, and a failing subscriber skips no step", async () => {
    const list: List = new ObservableList<number>();
    const events: string[] = [];
    list.itemAdded.subscribe(() => events.push("itemAdded"));
    list.itemRemoved.subscribe(() => events.push("itemRemoved"));
    list.itemReplaced.subscribe(() => events.push("itemReplaced"));
    list.reset.subscribe(() => events.push("reset"));
    list.collectionChanged.subscribe(fail);
    list.collectionChanged.subscribe(() => events.push("collectionChanged"));
    list.propertyChanged.subscribe((name) => events.push(`property:${name}`));

    const unhandled = await withUnhandledErrors(() => {
      list.withBatch(() => {
        list.push(1);
        list.push(2);
        list.replace(0, 3);
      });
      list.withBatch(() => undefined);
      list.push(4);
    });

    expect(list.toArray()).toEqual([3, 2, 4]);
    expect(events).toEqual([
      "reset",
      "collectionChanged",
      "property:Count",
      "itemAdded",
      "collectionChanged",
      "property:Count",
    ]);
    expect(unhandled).toHaveLength(2);
  });

  const failingCases: ReadonlyArray<
    readonly [string, number, (l: List) => Observable<unknown>, (l: List) => void, number, string[]]
  > = [
    ["push", 0, (l) => l.itemAdded, (l) => l.push(1), 1, ["property:Count"]],
    ["insert", 0, (l) => l.itemAdded, (l) => l.insert(0, 1), 1, ["property:Count"]],
    ["remove", 1, (l) => l.itemRemoved, (l) => void l.remove(1), 0, ["property:Count"]],
    ["replace", 1, (l) => l.itemReplaced, (l) => l.replace(0, 2), 1, []],
    ["clear", 1, (l) => l.reset, (l) => l.clear(), 0, ["property:Count"]],
    ["replaceAll", 1, (l) => l.reset, (l) => l.replaceAll([1, 2]), 2, ["property:Count"]],
    [
      "withBatch",
      0,
      (l) => l.reset,
      (l) => l.withBatch(() => { l.push(1); l.push(2); }),
      2,
      ["property:Count"],
    ],
  ];

  for (const [name, initial, granular, act, finalLength, countNames] of failingCases) {
    it(`ObservableList ${name}: a failing collectionChanged subscriber skips no later step`, async () => {
      const list: List = new ObservableList<number>();
      for (let n = 0; n < initial; n++) list.push(1);
      const names: string[] = [];
      list.propertyChanged.subscribe((property) => names.push(`property:${property}`));
      let laterGranular = 0;
      let laterCollectionChanged = 0;
      granular(list).subscribe(() => laterGranular++);
      list.collectionChanged.subscribe(fail);
      list.collectionChanged.subscribe(() => laterCollectionChanged++);

      const unhandled = await withUnhandledErrors(() => {
        expect(() => act(list)).not.toThrow();
      });

      expect(list.length).toBe(finalLength);
      expect(laterGranular).toBe(1);
      expect(laterCollectionChanged).toBe(1);
      expect(names).toEqual(countNames);
      expect(unhandled).toHaveLength(1);
    });
  }
});
