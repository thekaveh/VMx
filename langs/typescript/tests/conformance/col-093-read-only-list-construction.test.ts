// Conformance tests: COL-093 — a consumer wraps its own list in a read-only
// facade. `new ReadOnlyObservableList(source)` is public, so a consumer builds
// one over an ObservableList it owns. The facade reads through to that list and
// forwards its item-added stream. See spec/21-collections.md §3.7 and ADR-0313
// (#1861).

import { describe, expect, it } from "vitest";
import { ObservableList, ReadOnlyObservableList } from "../../src/index.js";

describe("COL-093", () => {
  it("a consumer wraps its own list in a read-only facade", () => {
    const list = new ObservableList<string>();
    list.push("a");

    const view = new ReadOnlyObservableList(list);
    const seen: Array<[string, number]> = [];
    const sub = view.itemAdded.subscribe((e) => seen.push([e.item, e.index]));

    list.push("b");
    sub.unsubscribe();

    expect(seen).toEqual([["b", 1]]);
    expect(view.length).toBe(2);
    expect([...view]).toEqual(["a", "b"]);
  });
});
