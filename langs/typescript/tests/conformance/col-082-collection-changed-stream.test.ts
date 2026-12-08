// Conformance tests: COL-082 — ObservableList.collectionChanged emits once for
// each effective change, after the granular event and before "Count"; no
// no-op emits it; ReadOnlyObservableList delivers the same emissions. See
// spec/21-collections.md §3.2 and ADR-0304.

import { describe, expect, it } from "vitest";
import { makeCollectionChangedEvent } from "../../src/collections/collectionChangedEvent.js";
import { ObservableList } from "../../src/collections/observableList.js";
import { ReadOnlyObservableList } from "../../src/collections/readOnlyObservableList.js";

type List = ObservableList<number>;

/** Subscribes one ordered log to every mutation stream and to "Count". */
function logged(list: List | ReadOnlyObservableList<number>): string[] {
  const events: string[] = [];
  list.itemAdded.subscribe(() => events.push("itemAdded"));
  list.itemRemoved.subscribe(() => events.push("itemRemoved"));
  list.itemReplaced.subscribe(() => events.push("itemReplaced"));
  list.reset.subscribe(() => events.push("reset"));
  list.collectionChanged.subscribe(() => events.push("collectionChanged"));
  list.propertyChanged.subscribe((name) => events.push(`property:${name}`));
  return events;
}

const effectiveCases: ReadonlyArray<
  readonly [string, number[], (list: List) => void, string[]]
> = [
  ["push", [1], (l) => l.push(2), ["itemAdded", "collectionChanged", "property:Count"]],
  ["insert", [1], (l) => l.insert(0, 2), ["itemAdded", "collectionChanged", "property:Count"]],
  ["remove", [1, 2], (l) => void l.remove(1), ["itemRemoved", "collectionChanged", "property:Count"]],
  ["replace", [1], (l) => l.replace(0, 2), ["itemReplaced", "collectionChanged"]],
  ["clear", [1, 2], (l) => l.clear(), ["reset", "collectionChanged", "property:Count"]],
  ["replaceAll (count changes)", [1], (l) => l.replaceAll([2, 3]), ["reset", "collectionChanged", "property:Count"]],
  ["replaceAll (same length)", [1, 2], (l) => l.replaceAll([3, 4]), ["reset", "collectionChanged"]],
];

const noOpCases: ReadonlyArray<readonly [string, (list: List) => void]> = [
  ["clear of an empty list", (l) => l.clear()],
  ["empty replaceAll of an empty list", (l) => l.replaceAll([])],
];

describe("COL-082", () => {
  for (const [name, initial, act, expected] of effectiveCases) {
    it(`ObservableList ${name} emits one collectionChanged after the granular event and before Count`, () => {
      const list: List = new ObservableList<number>();
      initial.forEach((item) => list.push(item));
      const events = logged(list);

      act(list);

      expect(events).toEqual(expected);
    });
  }

  it("collectionChanged carries the reset-action payload for every effective change", () => {
    const list: List = new ObservableList<number>();
    const payloads: unknown[] = [];
    list.collectionChanged.subscribe((event) => payloads.push(event));

    list.push(1);
    list.replace(0, 2);
    list.clear();

    expect(payloads).toEqual([
      makeCollectionChangedEvent("reset"),
      makeCollectionChangedEvent("reset"),
      makeCollectionChangedEvent("reset"),
    ]);
  });

  for (const [name, act] of noOpCases) {
    it(`ObservableList ${name} emits no collectionChanged`, () => {
      const list: List = new ObservableList<number>();
      const events = logged(list);

      act(list);

      expect(events).toEqual([]);
    });
  }

  it("ReadOnlyObservableList delivers the same collectionChanged emissions as its source", () => {
    const source: List = new ObservableList<number>();
    source.push(1);
    const view = new ReadOnlyObservableList(source);
    const sourceEvents = logged(source);
    const viewEvents = logged(view);

    source.push(2);
    source.replace(0, 3);
    source.clear();

    expect(viewEvents).toEqual(sourceEvents);
    expect(viewEvents).toEqual([
      "itemAdded",
      "collectionChanged",
      "property:Count",
      "itemReplaced",
      "collectionChanged",
      "reset",
      "collectionChanged",
      "property:Count",
    ]);
  });
});
