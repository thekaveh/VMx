// Conformance tests: COL-095..COL-097 — SelectionSet<TKey> holds the selected
// keys in selection order, emits its items once for each effective operation,
// delivers a change made during delivery after the value in progress, and
// empties and completes on dispose. See spec/21-collections.md §11, ADR-0324
// and #1643.

import { describe, expect, it } from "vitest";
import { SelectionSet } from "../../src/collections/selectionSet.js";

// Given an empty SelectionSet with a Changed subscriber
// When these run in order: add a, add a, toggle b, toggle a, add range
// [c, b, d], add range [c], replace [d, c, d], replace [d, c], retain keys other
// than c, retain all keys, clear, clear
// Then the subscriber received exactly [a], [a, b], [b], [b, c, d], [d, c],
// [d] and []
// And the two adds returned true and false, the toggles true and false, and
// Items, Count and Contains show an empty set at the end
describe("COL-095", () => {
  it("each selection-set operation emits once, and nothing when unchanged", () => {
    const set = new SelectionSet<string>();
    const received: (readonly string[])[] = [];
    set.changed.subscribe((items) => {
      received.push(items);
    });

    const adds = [set.add("a"), set.add("a")];
    const toggles = [set.toggle("b"), set.toggle("a")];
    set.addRange(["c", "b", "d"]);
    set.addRange(["c"]);
    set.replace(["d", "c", "d"]);
    set.replace(["d", "c"]);
    set.retain((key) => key !== "c");
    set.retain(() => true);
    set.clear();
    set.clear();

    expect(received).toEqual([
      ["a"],
      ["a", "b"],
      ["b"],
      ["b", "c", "d"],
      ["d", "c"],
      ["d"],
      [],
    ]);
    expect(adds).toEqual([true, false]);
    expect(toggles).toEqual([true, false]);
    expect(set.items).toEqual([]);
    expect(set.count).toBe(0);
    expect(set.contains("a")).toBe(false);
  });
});

// Given two Changed subscribers, the first of which adds key 2 when it receives [1]
// When key 1 is added
// Then each subscriber received [1] and then [1, 2]
describe("COL-096", () => {
  it("a change made during delivery reaches every subscriber in order", () => {
    const set = new SelectionSet<number>();
    const first: (readonly number[])[] = [];
    const second: (readonly number[])[] = [];
    set.changed.subscribe((items) => {
      first.push(items);
      if (items.length === 1 && items[0] === 1) set.add(2);
    });
    set.changed.subscribe((items) => {
      second.push(items);
    });

    set.add(1);

    expect(first).toEqual([[1], [1, 2]]);
    expect(second).toEqual([[1], [1, 2]]);
  });
});

// Given a SelectionSet holding key 1 with a Changed subscriber
// When Dispose() runs twice and key 2 is then added
// Then Changed completed once and emitted nothing after [1], Add returned false,
// and Items is empty and Count is 0
describe("COL-097", () => {
  it("disposal empties the set and completes Changed", () => {
    const set = new SelectionSet<number>();
    const values: (readonly number[])[] = [];
    let completed = 0;
    set.changed.subscribe({
      next: (items) => {
        values.push(items);
      },
      complete: () => {
        completed += 1;
      },
    });
    set.add(1);

    set.dispose();
    set.dispose();
    const added = set.add(2);

    expect(completed).toBe(1);
    expect(values).toEqual([[1]]);
    expect(added).toBe(false);
    expect(set.items).toEqual([]);
    expect(set.count).toBe(0);
  });
});
