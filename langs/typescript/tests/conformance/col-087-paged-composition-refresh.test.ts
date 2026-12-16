// Conformance tests: COL-087 — PagedComposition.refresh() re-reads the source
// and clamps the page for a source the pager cannot observe. It publishes
// pageCount, then currentPageIndex when the clamp changed it, then items, and a
// disposed pager changes nothing. See spec/21-collections.md §5.2 and ADR-0308.

import { describe, expect, it } from "vitest";
import { ObservableList } from "../../src/collections/observableList.js";
import { PagedComposition } from "../../src/collections/pagedComposition.js";

/** Ten items read through a factory the pager cannot observe, pageSize 3. */
function factorySetup(): { items: number[]; pager: PagedComposition<number> } {
  const items = Array.from({ length: 10 }, (_, i) => i);
  return { items, pager: new PagedComposition<number>(() => items, 3) };
}

describe("COL-087", () => {
  it("after an unobserved factory source shrinks, refresh clamps the index and publishes pageCount and items", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 3;
    expect(pager.pageCount).toBe(4);
    expect(pager.items).toEqual([9]);

    items.splice(4);
    pager.refresh();

    expect(pager.pageCount).toBe(2);
    expect(pager.currentPageIndex).toBe(1);
    expect(pager.items).toEqual([3]);
    pager.dispose();
  });

  it("publishes pageCount, then currentPageIndex when the clamp changed it, then items", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 3;
    const seen: string[] = [];
    pager.propertyChanged.subscribe((name) => seen.push(name));

    items.splice(4);
    pager.refresh();

    expect(seen).toEqual(["pageCount", "currentPageIndex", "items"]);
    pager.dispose();
  });

  it("publishes pageCount and items but not currentPageIndex when the index is unchanged", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 1;
    const seen: string[] = [];
    pager.propertyChanged.subscribe((name) => seen.push(name));

    items.splice(4);
    pager.refresh();

    expect(pager.currentPageIndex).toBe(1);
    expect(seen).toEqual(["pageCount", "items"]);
    pager.dispose();
  });

  it("an unobserved shrink publishes nothing until refresh runs", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 3;
    const seen: string[] = [];
    pager.propertyChanged.subscribe((name) => seen.push(name));

    items.splice(4);

    expect(seen).toEqual([]);
    expect(pager.currentPageIndex).toBe(3);
    expect(pager.pageCount).toBe(2);
    pager.dispose();
  });

  it("a factory source that grows raises pageCount on refresh and leaves the index alone", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 1;
    const seen: string[] = [];
    pager.propertyChanged.subscribe((name) => seen.push(name));

    for (let i = 10; i < 16; i++) items.push(i);
    pager.refresh();

    expect(pager.pageCount).toBe(6);
    expect(pager.currentPageIndex).toBe(1);
    expect(seen).toEqual(["pageCount", "items"]);
    pager.dispose();
  });

  it("refresh over an empty source sets pageCount 0 and currentPageIndex 0", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 2;

    items.splice(0);
    pager.refresh();

    expect(pager.pageCount).toBe(0);
    expect(pager.currentPageIndex).toBe(0);
    expect(pager.items).toEqual([]);
    pager.dispose();
  });

  it("refresh with paging disabled keeps pageCount 1 and currentPageIndex 0", () => {
    const { items, pager } = factorySetup();
    pager.pageSize = 0;

    items.splice(2);
    pager.refresh();

    expect(pager.pageCount).toBe(1);
    expect(pager.currentPageIndex).toBe(0);
    expect(pager.items).toEqual([0, 1]);
    pager.dispose();
  });

  it("refresh on an observed source republishes pageCount and items with the same clamp", () => {
    const list = new ObservableList<number>();
    for (let i = 0; i < 10; i++) list.push(i);
    const pager = new PagedComposition<number>(list, 3);
    pager.currentPageIndex = 2;
    const seen: string[] = [];
    pager.propertyChanged.subscribe((name) => seen.push(name));

    pager.refresh();

    expect(pager.currentPageIndex).toBe(2);
    expect(seen).toEqual(["pageCount", "items"]);
    pager.dispose();
  });

  it("after disposal, refresh changes nothing and publishes nothing", () => {
    const { items, pager } = factorySetup();
    pager.currentPageIndex = 3;
    const seen: string[] = [];
    pager.propertyChanged.subscribe({
      next: (name) => {
        seen.push(name);
      },
    });
    pager.dispose();

    items.splice(4);
    expect(() => {
      pager.refresh();
    }).not.toThrow();

    expect(seen).toEqual([]);
    expect(pager.currentPageIndex).toBe(3);
  });
});
