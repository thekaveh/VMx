// Conformance tests: COMP-028..037 — filtered and scored composite views.

import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  FilteredCompositeVM,
  FilteredCursorPolicy,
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

describe("COMP-028", () => {
  it("filtered visible projection applies the predicate", () => {
    const src = source("alpha", "bee", "beta", "zzz", "gamma");
    const sut = new FilteredCompositeVM(src, { predicate: (vm) => vm.name.includes("a") });
    // Excluded items ("bee", "zzz") are absent; source order is preserved.
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "beta", "gamma"]);
    expect(sut.visible).toEqual([src.at(0), src.at(2), src.at(4)]);
  });
});

describe("COMP-029", () => {
  it("visibleCount reports projection length", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee"), { predicate: (vm) => vm.name.includes("a") });
    expect(sut.visibleCount).toBe(1);
  });
});

describe("COMP-030", () => {
  it("current maps to the visible domain", () => {
    const src = source("alpha", "bee", "gamma");
    const sut = new FilteredCompositeVM(src, { predicate: (vm) => vm.name.includes("a") });
    // Non-first visible item, at a source index different from its visible index.
    const target = sut.visible[1]!;
    expect(target).toBe(src.at(2));
    sut.current = target;
    expect(sut.current).toBe(src.at(2));
  });
});

describe("COMP-031", () => {
  it("predicate change recomputes projection", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee"), { predicate: (vm) => vm.name.includes("a") });
    sut.setPredicate((vm) => vm.name.includes("e"));
    expect(sut.visible.map((vm) => vm.name)).toEqual(["bee"]);
  });
});

describe("COMP-032", () => {
  it("source mutation reconciles projection", () => {
    const src = source("alpha");
    const sut = new FilteredCompositeVM(src, { predicate: (vm) => vm.name.includes("z") });
    src.add(child("zulu"));
    expect(sut.visible.map((vm) => vm.name)).toEqual(["zulu"]);
  });
});

describe("COMP-033", () => {
  it("cursor policies handle filtered-out current", () => {
    const src = source("alpha", "bee");
    const snap = new FilteredCompositeVM(src, { predicate: () => true });
    snap.current = src.at(1);
    snap.setPredicate((vm) => vm.name === "alpha");
    expect(snap.current).toBe(src.at(0));

    const clear = new FilteredCompositeVM(src, { predicate: () => true, cursorPolicy: FilteredCursorPolicy.Clear });
    clear.current = src.at(1);
    clear.setPredicate((vm) => vm.name === "alpha");
    expect(clear.current).toBeNull();
  });
});

describe("COMP-034", () => {
  it("visible navigation moves previous and next", () => {
    const sut = new FilteredCompositeVM(source("alpha", "bee", "gamma"), { predicate: (vm) => vm.name.includes("a") });
    sut.current = sut.visible[0]!;
    // Clamps at the lower bound.
    sut.moveToPreviousVisible();
    expect(sut.current).toBe(sut.visible[0]);
    sut.moveToNextVisible();
    expect(sut.current).toBe(sut.visible[1]);
    expect(sut.current?.name).toBe("gamma");
    // Clamps at the upper bound.
    sut.moveToNextVisible();
    expect(sut.current).toBe(sut.visible[1]);
    sut.moveToPreviousVisible();
    expect(sut.current).toBe(sut.visible[0]);
  });
});

describe("COMP-035", () => {
  it("dispose stops source subscription", () => {
    const src = source("alpha");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    sut.dispose();
    src.add(child("bee"));
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha"]);
  });

  it("a disposed projection ignores its mutators", () => {
    const src = source("alpha", "bee", "cat");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    sut.current = sut.visible[0]!;
    sut.dispose();
    let changes = 0;
    sut.changed.subscribe(() => changes++);

    sut.setPredicate((vm) => vm.name === "cat");
    sut.setCurrent(null);
    sut.moveToNextVisible();
    sut.moveToPreviousVisible();

    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "bee", "cat"]);
    expect(sut.current?.name).toBe("alpha");
    expect(changes).toBe(0);
  });
});

describe("COMP-036", () => {
  it("scored filter sorts by score with stable ties", () => {
    // Distinct scores test descending order; "ax"/"arc" tie (stable source
    // order); "bee" has a null score and is excluded.
    const scores = new Map<string, number | null>([
      ["alpha", 1], ["bee", null], ["ax", 2], ["arc", 2], ["zed", 5],
    ]);
    const sut = new ScoredFilteredCompositeVM(source("alpha", "bee", "ax", "arc", "zed"), {
      scorer: (vm) => scores.get(vm.name) ?? null,
    });
    expect(sut.visible.map((vm) => vm.name)).toEqual(["zed", "ax", "arc", "alpha"]);
  });
});

describe("COMP-037", () => {
  it("scored filter recomputes order when scores change", () => {
    const weights = new Map([["alpha", 1], ["bee", 2]]);
    const sut = new ScoredFilteredCompositeVM(source("alpha", "bee"), {
      scorer: (vm) => weights.get(vm.name) ?? null,
    });
    expect(sut.visible.map((vm) => vm.name)).toEqual(["bee", "alpha"]);
    weights.set("alpha", 3);
    sut.refreshScores();
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "bee"]);
  });
});

describe("FilteredCompositeVM – throwing predicate", () => {
  it("leaves the previous predicate, projection, and current in place", () => {
    const src = source("alpha", "beta");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    const beta = sut.visible[1]!;
    sut.setCurrent(beta);

    expect(() =>
      sut.setPredicate(() => {
        throw new Error("boom");
      }),
    ).toThrow("boom");

    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "beta"]);
    expect(sut.current).toBe(beta);
    src.add(child("gamma"));
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "beta", "gamma"]);
  });
});

function byName(a: ComponentVM, b: ComponentVM): number {
  return a.name < b.name ? -1 : a.name > b.name ? 1 : 0;
}

// Asserts identity, not name, so two items with the same name stay apart.
function expectOrder(actual: readonly ComponentVM[], expected: readonly ComponentVM[]): void {
  expect(actual).toHaveLength(expected.length);
  expected.forEach((vm, index) => expect(actual[index]).toBe(vm));
}

describe("COMP-059", () => {
  it("a comparer orders Visible and keeps source order for equal items", () => {
    // "b" appears twice; the stable sort keeps b1 before b2.
    const src = source("b", "a", "b", "c");
    const sut = new FilteredCompositeVM(src, { predicate: () => true, comparer: byName });
    expectOrder(sut.visible, [src.at(1), src.at(0), src.at(2), src.at(3)]);
  });

  it("setting the comparer fires one changed, one reset, and keeps current", () => {
    const src = source("b", "a", "b", "c");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    const b2 = src.at(2);
    sut.current = b2;
    let changes = 0;
    let resets = 0;
    sut.changed.subscribe(() => changes++);
    sut.collectionChanged.subscribe(() => resets++);

    sut.setComparer(byName);

    expect(changes).toBe(1);
    expect(resets).toBe(1);
    expect(sut.current).toBe(b2);
    expectOrder(sut.visible, [src.at(1), src.at(0), src.at(2), src.at(3)]);
  });

  it("clearing the comparer restores source order", () => {
    const src = source("b", "a", "b", "c");
    const sut = new FilteredCompositeVM(src, { predicate: () => true, comparer: byName });
    sut.setComparer(null);
    expectOrder(sut.visible, [src.at(0), src.at(1), src.at(2), src.at(3)]);
  });

  it("after dispose, setting the comparer fires nothing", () => {
    const src = source("b", "a", "b", "c");
    const sut = new FilteredCompositeVM(src, { predicate: () => true });
    sut.dispose();
    let changes = 0;
    sut.changed.subscribe(() => changes++);

    sut.setComparer(byName);

    expect(changes).toBe(0);
    expectOrder(sut.visible, [src.at(0), src.at(1), src.at(2), src.at(3)]);
  });

  it("a throwing comparer leaves Visible and Current in place", () => {
    const src = source("b", "a", "b", "c");
    const sut = new FilteredCompositeVM(src, { predicate: () => true, comparer: byName });
    const a = src.at(1);
    sut.current = a;
    const before = [...sut.visible];

    expect(() =>
      sut.setComparer(() => {
        throw new Error("boom");
      }),
    ).toThrow("boom");

    expectOrder(sut.visible, before);
    expect(sut.current).toBe(a);
    // The previous comparer still orders later source changes.
    src.add(child("aa"));
    expect(sut.visible.map((vm) => vm.name)).toEqual(["a", "aa", "b", "b", "c"]);
  });
});

describe("COMP-060", () => {
  // Score ties: c and a share 2; d and b share 1.
  const scores = new Map<string, number>([["d", 1], ["c", 2], ["a", 2], ["b", 1]]);
  const scorer = (vm: ComponentVM): number | null => scores.get(vm.name) ?? null;

  it("without a comparer, a scored view keeps source order on score ties", () => {
    const sut = new ScoredFilteredCompositeVM(source("d", "c", "a", "b"), { scorer });
    expect(sut.visible.map((vm) => vm.name)).toEqual(["c", "a", "d", "b"]);
  });

  it("a comparer breaks score ties on a scored view", () => {
    const sut = new ScoredFilteredCompositeVM(source("d", "c", "a", "b"), { scorer });
    sut.setComparer(byName);
    // Score first, then the comparer: a before c at score 2, b before d at score 1.
    expect(sut.visible.map((vm) => vm.name)).toEqual(["a", "c", "b", "d"]);
  });
});

describe("COMP-061", () => {
  it("refresh reruns a predicate that reads state outside the source", () => {
    let term = "a";
    const src = source("alpha", "bee", "gamma");
    const sut = new FilteredCompositeVM(src, { predicate: (vm) => vm.name.includes(term) });
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "gamma"]);
    sut.current = src.at(2);
    let changes = 0;
    let resets = 0;
    sut.changed.subscribe(() => changes++);
    sut.collectionChanged.subscribe(() => resets++);

    // The flag changes with no source mutation, so only refresh picks it up.
    term = "e";
    sut.refresh();

    expect(sut.visible.map((vm) => vm.name)).toEqual(["bee"]);
    // Current was hidden, so the default SnapToFirst policy selects the first visible item.
    expect(sut.current).toBe(src.at(1));
    expect(changes).toBe(1);
    expect(resets).toBe(1);
  });

  it("refresh applies the cursor policy to a hidden current", () => {
    let term = "a";
    const src = source("alpha", "gamma");
    const sut = new FilteredCompositeVM(src, {
      predicate: (vm) => vm.name.includes(term),
      cursorPolicy: FilteredCursorPolicy.Clear,
    });
    sut.current = src.at(1);
    term = "e";
    sut.refresh();
    expect(sut.visible).toEqual([]);
    expect(sut.current).toBeNull();
  });

  it("a disposed view ignores refresh", () => {
    let term = "a";
    const src = source("alpha", "bee");
    const sut = new FilteredCompositeVM(src, { predicate: (vm) => vm.name.includes(term) });
    sut.dispose();
    let changes = 0;
    sut.changed.subscribe(() => changes++);

    term = "e";
    sut.refresh();

    expect(changes).toBe(0);
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha"]);
  });

  it("a throwing predicate leaves Visible and Current in place and reaches the caller", () => {
    let broken = false;
    const src = source("alpha", "beta");
    const sut = new FilteredCompositeVM(src, {
      predicate: () => {
        if (broken) throw new Error("boom");
        return true;
      },
    });
    const beta = src.at(1);
    sut.current = beta;
    const before = [...sut.visible];

    broken = true;
    expect(() => sut.refresh()).toThrow("boom");

    expectOrder(sut.visible, before);
    expect(sut.current).toBe(beta);
    // The predicate is not replaced, so a later refresh runs it again.
    broken = false;
    sut.refresh();
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "beta"]);
  });

  it("on a scored view, refresh reorders by the current scores", () => {
    const weights = new Map([["alpha", 1], ["bee", 2]]);
    const sut = new ScoredFilteredCompositeVM(source("alpha", "bee"), {
      scorer: (vm) => weights.get(vm.name) ?? null,
    });
    expect(sut.visible.map((vm) => vm.name)).toEqual(["bee", "alpha"]);
    weights.set("alpha", 3);
    sut.refresh();
    expect(sut.visible.map((vm) => vm.name)).toEqual(["alpha", "bee"]);
  });
});
