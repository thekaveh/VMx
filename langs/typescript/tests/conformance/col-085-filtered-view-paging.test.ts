// Conformance tests: COL-085 — a PagedComposition over a FilteredCompositeVM
// pages Visible in view order, clamps its page index on each reset, never reads
// or changes Current, and keeps the last Visible after the view is disposed.
// See spec/21-collections.md §5.5 and ADR-0305.

import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  FilteredCompositeVM,
  NullDispatcher,
  NullMessageHub,
  PagedComposition,
} from "../../src/index.js";

function child(name: string): ComponentVM {
  return ComponentVM.builder().name(name).withNullServices().build();
}

function source(names: readonly string[]): CompositeVM<ComponentVM> {
  const vm = CompositeVM.builder<ComponentVM>()
    .name("source")
    .services(NullMessageHub.INSTANCE, NullDispatcher.INSTANCE)
    .children(() => [])
    .build();
  for (const name of names) vm.add(child(name));
  return vm;
}

/** Keeps n0, n3, n6 and n9: four of the ten items. */
const keepMultiplesOfThree = (vm: ComponentVM): boolean => Number(vm.name.slice(1)) % 3 === 0;

const names = (vms: readonly ComponentVM[]): string[] => vms.map((vm) => vm.name);

/** Ten items n0..n9, a view that shows all of them, and a pager on page 3. */
function setup() {
  const src = source(Array.from({ length: 10 }, (_, i) => `n${i}`));
  const view = new FilteredCompositeVM(src, { predicate: () => true });
  const pager = new PagedComposition(view, 3);
  pager.currentPageIndex = 3;
  return { src, view, pager };
}

describe("COL-085", () => {
  it("a predicate that leaves 4 items gives PageCount 2, CurrentPageIndex 1, and Items equal to the last visible item", () => {
    const { view, pager } = setup();
    expect(pager.items.map((vm) => vm.name)).toEqual(["n9"]);

    view.setPredicate(keepMultiplesOfThree);

    expect(view.visibleCount).toBe(4);
    expect(pager.pageCount).toBe(2);
    expect(pager.currentPageIndex).toBe(1);
    expect(pager.items).toHaveLength(1);
    expect(pager.items[0]).toBe(view.visible[3]);
  });

  it("pages Visible in view order", () => {
    // docs-snippet:start filtered-pager
    const src = source(Array.from({ length: 10 }, (_, i) => `n${i}`));
    const view = new FilteredCompositeVM(src, { predicate: keepMultiplesOfThree });
    const pager = new PagedComposition(view, 3);
    // Page 0 holds the first three visible items, in view order.
    expect(names(pager.items)).toEqual(["n0", "n3", "n6"]);

    // A predicate change re-pages the view; the last page shows the last visible item.
    view.setPredicate(() => true);
    pager.moveToLastPage();
    expect(names(pager.items)).toEqual(["n9"]);
    // docs-snippet:end filtered-pager
  });

  it("the source composite's Current, set before the change, is unchanged", () => {
    const { src, view } = setup();
    // n5 is filtered out by the predicate, so a view that touched the source
    // Current would have to move it.
    const before = src.at(5);
    src.current = before;

    view.setPredicate(keepMultiplesOfThree);

    expect(src.current).toBe(before);
  });

  it("after the view's Dispose, a source add leaves Items unchanged", () => {
    const { src, view, pager } = setup();
    view.setPredicate(keepMultiplesOfThree);
    const before = names(pager.items);

    view.dispose();
    src.add(child("n10"));

    expect(names(pager.items)).toEqual(before);
    expect(before).toEqual(["n9"]);
  });
});
