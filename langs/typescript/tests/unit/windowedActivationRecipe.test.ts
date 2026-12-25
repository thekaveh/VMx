/**
 * Executable form of the windowed-activation recipe in
 * docs/content/primitives/vm-collection-contract.md (#391). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  ConstructionStatus,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

// docs-snippet:start windowed-activation
/**
 * Keeps one constructed view-model per active key. The host passes the keys
 * it shows: the visible range plus overscan, or the culled set of a map, plus
 * any pinned key such as the selection. A released view-model is destructed
 * and kept for reuse; it is disposed only when the spare pool is full.
 */
class WindowedActivation<K, M> {
  readonly #active = new Map<K, ComponentVMOf<M>>();
  readonly #spare: ComponentVMOf<M>[] = [];
  readonly #create: (model: M) => ComponentVMOf<M>;
  readonly #modelOf: (key: K) => M;
  readonly #maxSpare: number;

  constructor(options: {
    readonly create: (model: M) => ComponentVMOf<M>;
    readonly modelOf: (key: K) => M;
    readonly maxSpare: number;
  }) {
    this.#create = options.create;
    this.#modelOf = options.modelOf;
    this.#maxSpare = options.maxSpare;
  }

  /** The view-model of an active key, if it has one. */
  get(key: K): ComponentVMOf<M> | undefined {
    return this.#active.get(key);
  }

  get activeCount(): number {
    return this.#active.size;
  }

  /** Makes exactly `keys` active. A key that stays active keeps its view-model. */
  show(keys: Iterable<K>): void {
    const next = new Set(keys);
    for (const [key, vm] of [...this.#active]) {
      if (next.has(key)) continue;
      this.#active.delete(key);
      vm.destruct();
      if (this.#spare.length < this.#maxSpare) this.#spare.push(vm);
      else vm.dispose();
    }
    for (const key of next) {
      if (this.#active.has(key)) continue;
      const model = this.#modelOf(key);
      const reused = this.#spare.pop();
      const vm = reused ?? this.#create(model);
      try {
        if (reused !== undefined) vm.model = model;
        vm.construct();
      } catch (error) {
        vm.dispose();
        throw error;
      }
      this.#active.set(key, vm);
    }
  }

  dispose(): void {
    for (const vm of this.#active.values()) vm.dispose();
    for (const vm of this.#spare) vm.dispose();
    this.#active.clear();
    this.#spare.length = 0;
  }
}
// docs-snippet:end windowed-activation

interface Row {
  readonly id: number;
  readonly label: string;
}

describe("windowed activation recipe", () => {
  function setup(maxSpare = 4) {
    const rows = Array.from({ length: 1_000 }, (_, id) => ({ id, label: `row ${id}` }));
    let created = 0;
    const all: ComponentVMOf<Row>[] = [];
    const hub = new MessageHub();
    const window = new WindowedActivation<number, Row>({
      create: (row) => {
        created += 1;
        const vm = new ComponentVMOf({ name: `row-${row.id}`, model: row, hub, dispatcher: NullDispatcher.INSTANCE });
        all.push(vm);
        return vm;
      },
      modelOf: (id) => rows[id]!,
      maxSpare,
    });
    const range = (from: number, to: number) => Array.from({ length: to - from }, (_, i) => from + i);
    return { window, range, all, created: () => created };
  }

  it("the documented instance shows the rows in view", () => {
    const rows = Array.from({ length: 1_000 }, (_, id) => ({ id, label: `row ${id}` }));
    const hub = new MessageHub();
    // docs-snippet:start windowed-activation-use
    const rowsInView = new WindowedActivation<number, Row>({
      // A list of 1,000 rows: only the rows in view have a view-model.
      create: (row) => new ComponentVMOf({ name: `row-${row.id}`, model: row, hub, dispatcher: NullDispatcher.INSTANCE }),
      modelOf: (id) => rows[id]!,
      maxSpare: 4,
    });
    // docs-snippet:end windowed-activation-use
    rowsInView.show([0, 1, 2]);
    expect(rowsInView.activeCount).toBe(3);
    expect(rowsInView.get(2)?.model.label).toBe("row 2");
    expect(rowsInView.get(2)?.isConstructed).toBe(true);
    rowsInView.dispose();
  });

  it("keeps a bounded working set while scrolling and reuses view-models", () => {
    const { window, range, all, created } = setup();
    window.show(range(0, 20));
    expect(window.activeCount).toBe(20);
    for (let top = 1; top <= 500; top += 1) window.show(range(top, top + 20));
    expect(window.activeCount).toBe(20);
    expect(created()).toBeLessThanOrEqual(21);
    expect(all.filter((vm) => vm.status === ConstructionStatus.Constructed)).toHaveLength(20);
    expect(all.filter((vm) => vm.status === ConstructionStatus.Disposed)).toHaveLength(0);
    // A key that stayed in view across one move kept its view-model.
    window.show(range(5, 25));
    window.show(range(10, 30));
    const kept = window.get(10);
    window.show(range(8, 28));
    expect(window.get(10)).toBe(kept);
    window.dispose();
    expect(all.every((vm) => vm.status === ConstructionStatus.Disposed)).toBe(true);
  });

  it("keeps a pinned key active off screen", () => {
    const { window, range } = setup();
    window.show(range(0, 10));
    const selected = window.get(3)!;
    window.show([...range(50, 60), 3]);
    expect(window.get(3)).toBe(selected);
    expect(selected.isConstructed).toBe(true);
  });

  it("disposes released view-models beyond the spare pool", () => {
    const { window, range, all } = setup(2);
    window.show(range(0, 10));
    window.show([]);
    expect(all.filter((vm) => vm.status === ConstructionStatus.Destructed)).toHaveLength(2);
    expect(all.filter((vm) => vm.status === ConstructionStatus.Disposed)).toHaveLength(8);
  });

  it("gives a reused view-model the new key's model", () => {
    const { window } = setup(1);
    window.show([1]);
    const vm = window.get(1)!;
    window.show([2]);
    expect(window.get(2)).toBe(vm);
    expect(vm.model.id).toBe(2);
  });
});
