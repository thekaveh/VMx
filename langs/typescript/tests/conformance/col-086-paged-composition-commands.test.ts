// Conformance tests: COL-086 — PagedComposition exposes four page commands
// (moveToFirstPageCommand, moveToPreviousPageCommand, moveToNextPageCommand,
// moveToLastPageCommand). Each predicate reads the pager's own state, its
// CanExecuteChanged fires after a CurrentPageIndex or PageCount change, and
// disposal makes every command inert. See spec/21-collections.md §5.1, §5.6
// and ADR-0308.

import { describe, expect, it } from "vitest";
import { ObservableList } from "../../src/collections/observableList.js";
import { PagedComposition } from "../../src/collections/pagedComposition.js";
import type { RelayCommand } from "../../src/commands/relayCommand.js";

/** Ten items, pageSize 3: pageCount 4 (pages 0..3). */
function observedPager(): { list: ObservableList<number>; pager: PagedComposition<number> } {
  const list = new ObservableList<number>();
  for (let i = 0; i < 10; i++) list.push(i);
  return { list, pager: new PagedComposition<number>(list, 3) };
}

/** Ten items, pageSize 3, read through a factory the pager cannot observe. */
function factoryPager(): { items: number[]; pager: PagedComposition<number> } {
  const items = Array.from({ length: 10 }, (_, i) => i);
  return { items, pager: new PagedComposition<number>(() => items, 3) };
}

/** Counts CanExecuteChanged emissions from the moment of the call. */
function countChanges(command: RelayCommand): { count: () => number } {
  let n = 0;
  command.canExecuteChanged.subscribe(() => {
    n++;
  });
  return { count: () => n };
}

describe("COL-086", () => {
  it("moveToFirstPageCommand is enabled only when currentPageIndex is above 0, and runs moveToFirstPage", () => {
    const { pager } = observedPager();
    const command = pager.moveToFirstPageCommand;
    expect(command.canExecute()).toBe(false);

    pager.currentPageIndex = 2;
    expect(command.canExecute()).toBe(true);

    command.execute();
    expect(pager.currentPageIndex).toBe(0);
    expect(command.canExecute()).toBe(false);

    pager.dispose();
  });

  it("moveToPreviousPageCommand is enabled only when currentPageIndex is above 0, and steps back one page", () => {
    const { pager } = observedPager();
    const command = pager.moveToPreviousPageCommand;
    expect(command.canExecute()).toBe(false);

    pager.currentPageIndex = 2;
    expect(command.canExecute()).toBe(true);

    command.execute();
    expect(pager.currentPageIndex).toBe(1);

    pager.dispose();
  });

  it("moveToNextPageCommand is enabled only below pageCount - 1, and steps forward one page", () => {
    const { pager } = observedPager();
    const command = pager.moveToNextPageCommand;
    expect(pager.pageCount).toBe(4);
    expect(command.canExecute()).toBe(true);

    command.execute();
    expect(pager.currentPageIndex).toBe(1);

    pager.currentPageIndex = 3;
    expect(command.canExecute()).toBe(false);

    pager.dispose();
  });

  it("moveToLastPageCommand is enabled only below pageCount - 1, and runs moveToLastPage", () => {
    const { pager } = observedPager();
    const command = pager.moveToLastPageCommand;
    expect(command.canExecute()).toBe(true);

    command.execute();
    expect(pager.currentPageIndex).toBe(3);
    expect(command.canExecute()).toBe(false);

    pager.dispose();
  });

  it("an empty source disables next and last, and paging disabled (pageSize 0) disables them too", () => {
    const empty = new PagedComposition<number>(() => [], 3);
    expect(empty.pageCount).toBe(0);
    expect(empty.moveToNextPageCommand.canExecute()).toBe(false);
    expect(empty.moveToLastPageCommand.canExecute()).toBe(false);
    expect(empty.moveToFirstPageCommand.canExecute()).toBe(false);
    empty.dispose();

    const unpaged = new PagedComposition<number>([1, 2, 3], 0);
    expect(unpaged.pageCount).toBe(1);
    expect(unpaged.moveToNextPageCommand.canExecute()).toBe(false);
    expect(unpaged.moveToLastPageCommand.canExecute()).toBe(false);
    unpaged.dispose();
  });

  it("each read returns the same cached command instance", () => {
    const { pager } = observedPager();
    expect(pager.moveToFirstPageCommand).toBe(pager.moveToFirstPageCommand);
    expect(pager.moveToPreviousPageCommand).toBe(pager.moveToPreviousPageCommand);
    expect(pager.moveToNextPageCommand).toBe(pager.moveToNextPageCommand);
    expect(pager.moveToLastPageCommand).toBe(pager.moveToLastPageCommand);
    pager.dispose();
  });

  it("a CurrentPageIndex change raises CanExecuteChanged on each command", () => {
    const { pager } = observedPager();
    const first = countChanges(pager.moveToFirstPageCommand);
    const next = countChanges(pager.moveToNextPageCommand);

    pager.currentPageIndex = 1;

    expect(first.count()).toBe(1);
    expect(next.count()).toBe(1);
    pager.dispose();
  });

  it("a PageCount increase from an observed source raises CanExecuteChanged and enables last", () => {
    const { list, pager } = observedPager();
    pager.currentPageIndex = 3;
    const last = pager.moveToLastPageCommand;
    const changes = countChanges(last);
    expect(last.canExecute()).toBe(false);

    for (let i = 10; i < 15; i++) list.push(i);

    expect(pager.pageCount).toBe(5);
    expect(changes.count()).toBeGreaterThan(0);
    expect(last.canExecute()).toBe(true);
    pager.dispose();
  });

  it("a PageCount decrease from an observed source raises CanExecuteChanged and keeps next and last disabled", () => {
    const { list, pager } = observedPager();
    pager.currentPageIndex = 1;
    const next = pager.moveToNextPageCommand;
    const changes = countChanges(next);
    expect(next.canExecute()).toBe(true);

    while (list.length > 4) list.removeAt(list.length - 1);

    expect(pager.pageCount).toBe(2);
    expect(changes.count()).toBeGreaterThan(0);
    expect(next.canExecute()).toBe(false);
    pager.dispose();
  });

  it("a PageCount change from a refresh raises CanExecuteChanged on next", () => {
    const { items, pager } = factoryPager();
    pager.currentPageIndex = 1;
    const next = pager.moveToNextPageCommand;
    const changes = countChanges(next);
    expect(next.canExecute()).toBe(true);

    items.splice(4);
    pager.refresh();

    expect(pager.pageCount).toBe(2);
    expect(changes.count()).toBeGreaterThan(0);
    expect(next.canExecute()).toBe(false);
    pager.dispose();
  });

  it("a predicate reads the live state: a stale index on an unobserved source keeps next disabled and previous enabled", () => {
    const { items, pager } = factoryPager();
    pager.currentPageIndex = 3;
    expect(pager.moveToNextPageCommand.canExecute()).toBe(false);

    items.splice(4);

    // The stored index is still 3 until a refresh: pageCount is now 2.
    expect(pager.currentPageIndex).toBe(3);
    expect(pager.moveToNextPageCommand.canExecute()).toBe(false);
    expect(pager.moveToPreviousPageCommand.canExecute()).toBe(true);
    pager.dispose();
  });

  it("disposing the pager disposes read commands: canExecute is false, execute moves nothing, and CanExecuteChanged completes", () => {
    const { pager } = observedPager();
    const first = pager.moveToFirstPageCommand;
    const next = pager.moveToNextPageCommand;
    pager.currentPageIndex = 2;
    let firstCompleted = false;
    first.canExecuteChanged.subscribe({
      complete: () => {
        firstCompleted = true;
      },
    });

    pager.dispose();

    expect(firstCompleted).toBe(true);
    expect(first.canExecute()).toBe(false);
    expect(next.canExecute()).toBe(false);
    first.execute();
    next.execute();
    expect(pager.currentPageIndex).toBe(2);
  });

  it("a command read after disposal is inert and raises no CanExecuteChanged", () => {
    const { list, pager } = observedPager();
    pager.dispose();

    const late = pager.moveToLastPageCommand;
    const changes = countChanges(late);
    expect(late.canExecute()).toBe(false);

    list.push(20);
    expect(changes.count()).toBe(0);
    expect(late.canExecute()).toBe(false);
    late.execute();
    expect(pager.currentPageIndex).toBe(0);
  });

  it("a pager whose commands were never read creates no command and still disposes cleanly", () => {
    const { pager } = observedPager();
    expect(() => {
      pager.dispose();
      pager.dispose();
    }).not.toThrow();
  });
});
