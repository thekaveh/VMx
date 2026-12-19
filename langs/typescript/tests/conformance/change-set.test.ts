// Conformance tests: COL-088..COL-092 — ChangeSet<TKey> keeps keyed added,
// changed and removed marks until the host takes them. Marks of one key
// coalesce, Take returns the set's order and empties the set, Pending emits
// on each empty-to-non-empty mark, a mark made during a flush belongs to the
// next take, and Dispose clears the set and completes Pending. See
// spec/21-collections.md §10, ADR-0309 and #1658.

import { describe, expect, it } from "vitest";
import {
  ChangeSet,
  type ChangeSetDiff,
} from "../../src/collections/changeSet.js";
import { SelectionSet } from "../../src/collections/selectionSet.js";
import { allowRxUnhandledErrors } from "../setup.js";

describe("COL-088", () => {
  it("marks of one key coalesce by the spec 21 §10.1 table", () => {
    const set = new ChangeSet<string>();
    set.markAdded("a");
    set.markChanged("a");
    set.markAdded("b");
    set.markRemoved("b");
    set.markRemoved("c");
    set.markAdded("c");
    set.markChanged("d");
    set.markRemoved("d");
    set.markRemoved("e");
    set.markChanged("e");
    set.markChanged("f");
    set.markAdded("f");
    set.markAdded("b");

    expect(set.count).toBe(6);
    expect(set.take()).toEqual({
      added: ["a", "b"],
      changed: ["c", "f"],
      removed: ["d", "e"],
    });
  });

  it("a key that changes kind keeps its place in the set order", () => {
    const set = new ChangeSet<string>();
    set.markChanged("x");
    set.markChanged("y");
    set.markChanged("z");
    set.markRemoved("x");
    set.markRemoved("y");

    expect(set.count).toBe(3);
    expect(set.take()).toEqual({
      added: [],
      changed: ["z"],
      removed: ["x", "y"],
    });
  });

  it("a key that goes to none leaves the set and re-enters at the end", () => {
    const set = new ChangeSet<string>();
    set.markAdded("a");
    set.markAdded("b");
    set.markRemoved("a");
    expect(set.count).toBe(1);

    set.markAdded("a");
    expect(set.take()).toEqual({
      added: ["b", "a"],
      changed: [],
      removed: [],
    });
  });
});

describe("COL-089", () => {
  it("Take returns the set's order and empties the set", () => {
    const set = new ChangeSet<string>();
    set.markChanged("x");
    set.markChanged("y");
    set.markChanged("z");
    set.markRemoved("x");

    const first = set.take();
    expect(first).toEqual({ added: [], changed: ["y", "z"], removed: ["x"] });
    expect(set.isEmpty).toBe(true);

    expect(set.take()).toEqual({ added: [], changed: [], removed: [] });
  });

  it("a take of an empty set returns three empty lists and emits nothing", () => {
    const set = new ChangeSet<number>();
    let emissions = 0;
    set.pending.subscribe(() => {
      emissions++;
    });

    expect(set.take()).toEqual({ added: [], changed: [], removed: [] });
    expect(emissions).toBe(0);
  });
});

describe("COL-090", () => {
  it("Pending emits once per empty-to-non-empty mark", () => {
    const set = new ChangeSet<number>();
    let emissions = 0;
    set.pending.subscribe(() => {
      emissions++;
    });

    set.markChanged(1);
    expect(emissions).toBe(1);
    set.markChanged(2);
    set.markChanged(1);
    expect(emissions).toBe(1);

    set.take();
    expect(emissions).toBe(1);

    set.markChanged(3);
    expect(emissions).toBe(2);
  });

  it("a subscriber added after an emission receives no replay", () => {
    const set = new ChangeSet<number>();
    set.markChanged(1);

    let lateEmissions = 0;
    set.pending.subscribe(() => {
      lateEmissions++;
    });
    expect(lateEmissions).toBe(0);

    set.take();
    set.markChanged(2);
    expect(lateEmissions).toBe(1);
  });

  it("a later mark can empty the set again, and the next mark into it emits again", () => {
    const set = new ChangeSet<number>();
    let emissions = 0;
    set.pending.subscribe(() => {
      emissions++;
    });

    set.markAdded(1);
    set.markRemoved(1);
    expect(set.isEmpty).toBe(true);
    expect(emissions).toBe(1);

    expect(set.take()).toEqual({ added: [], changed: [], removed: [] });

    set.markRemoved(2);
    expect(emissions).toBe(2);
  });
});

describe("COL-091", () => {
  it("a mark made during a flush belongs to the next take", () => {
    const set = new ChangeSet<string>();
    const takes: ChangeSetDiff<string>[] = [];
    let firstCall = true;
    set.pending.subscribe(() => {
      takes.push(set.take());
      if (firstCall) {
        firstCall = false;
        set.markChanged("b");
      }
    });

    set.markChanged("a");

    expect(takes).toEqual([
      { added: [], changed: ["a"], removed: [] },
      { added: [], changed: ["b"], removed: [] },
    ]);
    expect(set.isEmpty).toBe(true);
  });

  it("a mark made after Take returns belongs to the next take", () => {
    const set = new ChangeSet<string>();
    set.markChanged("a");
    expect(set.take()).toEqual({ added: [], changed: ["a"], removed: [] });

    set.markChanged("b");
    expect(set.take()).toEqual({ added: [], changed: ["b"], removed: [] });
  });
});

describe("COL-092", () => {
  it("disposal clears the pending changes without a take", () => {
    const set = new ChangeSet<number>();
    set.markChanged(1);
    expect(set.count).toBe(1);

    set.dispose();
    expect(set.count).toBe(0);
    expect(set.isEmpty).toBe(true);
  });

  it("Dispose twice completes Pending once, and a later mark emits nothing and takes nothing", () => {
    const set = new ChangeSet<number>();
    let emissions = 0;
    let completions = 0;
    set.pending.subscribe({
      next: () => {
        emissions++;
      },
      complete: () => {
        completions++;
      },
    });
    set.markChanged(1);
    expect(emissions).toBe(1);

    set.dispose();
    set.dispose();
    expect(completions).toBe(1);

    set.markChanged(2);
    set.markAdded(3);
    expect(emissions).toBe(1);
    expect(completions).toBe(1);
    expect(set.count).toBe(0);
    expect(set.take()).toEqual({ added: [], changed: [], removed: [] });
  });
});

describe("COL-098", () => {
  it("a failing ChangeSet or SelectionSet subscriber does not stop the others", () => {
    // rxjs reports a throwing subscriber on its own and keeps delivering, so the
    // mark and the add return normally (spec 03 §3.6 rule 5).
    allowRxUnhandledErrors();
    const changes = new ChangeSet<number>();
    let a = 0;
    let b = 0;
    changes.pending.subscribe(() => {
      a += 1;
      if (a === 1) throw new Error("A");
    });
    changes.pending.subscribe(() => {
      b += 1;
    });

    expect(() => changes.markAdded(1)).not.toThrow();
    changes.take();
    changes.markAdded(2);

    expect([a, b]).toEqual([2, 2]);

    const selection = new SelectionSet<number>();
    let c = 0;
    let d = 0;
    selection.changed.subscribe(() => {
      c += 1;
      if (c === 1) throw new Error("C");
    });
    selection.changed.subscribe(() => {
      d += 1;
    });

    expect(() => selection.add(1)).not.toThrow();
    selection.add(2);

    expect([c, d]).toEqual([2, 2]);
  });
});
