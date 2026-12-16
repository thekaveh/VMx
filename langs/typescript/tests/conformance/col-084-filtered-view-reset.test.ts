// Conformance tests: COL-084 — a FilteredCompositeVM publishes one collection
// reset after each projection recompute, after Visible and Current are
// installed and before changed; a Current-only change publishes none; dispose
// completes the stream. See spec/06-composite-vm.md §9 and ADR-0305.

import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  FilteredCompositeVM,
  NullDispatcher,
  NullMessageHub,
  ScoredFilteredCompositeVM,
} from "../../src/index.js";

function child(name: string): ComponentVM {
  return ComponentVM.builder().name(name).withNullServices().build();
}

function source(...names: string[]): CompositeVM<ComponentVM> {
  const vm = CompositeVM.builder<ComponentVM>()
    .name("source")
    .services(NullMessageHub.INSTANCE, NullDispatcher.INSTANCE)
    .children(() => [])
    .build();
  for (const name of names) vm.add(child(name));
  return vm;
}

/** Subscribes one ordered log to the reset stream and to changed. */
function logged(view: FilteredCompositeVM<ComponentVM>): string[] {
  const events: string[] = [];
  view.collectionChanged.subscribe((event) => events.push(`reset:${event.action}`));
  view.changed.subscribe(() => events.push("changed"));
  return events;
}

describe("COL-084", () => {
  it("a predicate change publishes exactly one reset, before changed", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee"), {
      predicate: (vm) => vm.name.includes("a"),
    });
    const events = logged(sut);

    sut.setPredicate((vm) => vm.name.includes("e"));

    expect(events).toEqual(["reset:reset", "changed"]);
  });

  it("a source add publishes exactly one reset, before changed", () => {
    const src = source("alpha");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    const events = logged(sut);

    src.add(child("bee"));

    expect(events).toEqual(["reset:reset", "changed"]);
  });

  it("a scored RefreshScores publishes exactly one reset, before changed", () => {
    const src = source("alpha", "bee", "cat");
    const scores = new Map<string, number>([
      ["alpha", 1],
      ["bee", 2],
      ["cat", 3],
    ]);
    const sut = new ScoredFilteredCompositeVM(src, {
      scorer: (vm) => scores.get(vm.name) ?? null,
    });
    const events = logged(sut);

    scores.set("alpha", 9);
    sut.refreshScores();

    expect(events).toEqual(["reset:reset", "changed"]);
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "cat", "bee"]);
  });

  it("a SetCurrent to another visible item publishes no reset", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee"), { predicate: () => true });
    const events = logged(sut);

    sut.current = sut.visible[1]!;

    expect(events).toEqual(["changed"]);
  });

  it("the reset follows the installed Visible and reconciled Current", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee", "cat"), {
      predicate: () => true,
    });
    sut.current = sut.visible[2]!;
    const seen: string[] = [];
    const names = (): string => sut.visible.map((vm) => vm.name).join(",");
    sut.collectionChanged.subscribe(() => seen.push(`reset:${names()}:${sut.current?.name}`));
    sut.changed.subscribe(() => seen.push(`changed:${names()}:${sut.current?.name}`));

    // "cat" leaves the projection, so SnapToFirst moves Current to "alpha".
    sut.setPredicate((vm) => vm.name !== "cat");

    expect(seen).toEqual(["reset:alpha,bee:alpha", "changed:alpha,bee:alpha"]);
  });

  it("after dispose, SetPredicate publishes no reset and the stream has completed", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee"), { predicate: () => true });
    const events: string[] = [];
    sut.collectionChanged.subscribe({
      next: () => events.push("reset"),
      complete: () => events.push("complete"),
    });

    sut.dispose();
    sut.setPredicate((vm) => vm.name === "bee");

    expect(events).toEqual(["complete"]);
  });
});
