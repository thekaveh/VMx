import { describe, expect, it } from "vitest";
import type { Observable } from "rxjs";
import {
  ComponentVMBase,
  ConstructionStatus,
  observeProperty,
  ViewModelType,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

// A VM with two properties. `touch` notifies without a change, and every read
// of `count` is counted, so a test can see whether the helper read it.
class ProbeVM extends ComponentVMBase {
  #count = 0;
  #label = "";
  countReads = 0;
  readError: Error | undefined;

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get count(): number {
    this.countReads += 1;
    if (this.readError !== undefined) throw this.readError;
    return this.#count;
  }

  set count(value: number) {
    if (this.#count === value) return;
    this.#count = value;
    this._notifyPropertyChanged("count");
  }

  get label(): string {
    return this.#label;
  }

  set label(value: string) {
    if (this.#label === value) return;
    this.#label = value;
    this._notifyPropertyChanged("label");
  }

  touch(name: "count" | "label"): void {
    this._notifyPropertyChanged(name);
  }
}

function makeProbe(): ProbeVM {
  return new ProbeVM({ name: "probe", hub: makeHub(), dispatcher: makeDispatcher() });
}

describe("observeProperty", () => {
  // Rule 1: the current value is emitted before the subscribe call returns.
  it("emits the current value during the subscribe call", () => {
    const vm = makeProbe();
    vm.count = 3;
    const seen: number[] = [];

    observeProperty(vm, "count").subscribe((value) => seen.push(value));

    expect(seen).toEqual([3]);
  });

  // Rule 2: a changed value is emitted; an equal value is not.
  it("emits each changed value and nothing for an equal one", () => {
    const vm = makeProbe();
    const seen: number[] = [];
    const subscription = observeProperty(vm, "count").subscribe((value) => seen.push(value));

    vm.count = 1;
    vm.touch("count");
    vm.count = 2;

    expect(seen).toEqual([0, 1, 2]);
    subscription.unsubscribe();
  });

  // Rule 3: a name of another property emits nothing and does not read the property.
  it("ignores another property's name without reading the property", () => {
    const vm = makeProbe();
    const seen: number[] = [];
    const subscription = observeProperty(vm, "count").subscribe((value) => seen.push(value));
    const readsBefore = vm.countReads;

    vm.label = "changed";

    expect(seen).toEqual([0]);
    expect(vm.countReads).toBe(readsBefore);
    subscription.unsubscribe();
  });

  // Rule 4: each subscription keeps its own baseline.
  it("gives each subscription its own baseline", () => {
    const vm = makeProbe();
    const first: number[] = [];
    const firstSub = observeProperty(vm, "count").subscribe((value) => first.push(value));

    vm.count = 5;
    const second: number[] = [];
    const secondSub = observeProperty(vm, "count").subscribe((value) => second.push(value));
    vm.count = 6;

    expect(first).toEqual([0, 5, 6]);
    expect(second).toEqual([5, 6]);
    firstSub.unsubscribe();
    secondSub.unsubscribe();
  });

  // Rule 5: disposal completes the stream.
  it("completes when the source is disposed", () => {
    const vm = makeProbe();
    let completed = false;
    const subscription = observeProperty(vm, "count").subscribe({
      complete: () => {
        completed = true;
      },
    });

    vm.dispose();

    expect(completed).toBe(true);
    subscription.unsubscribe();
  });

  // Rule 5: the IsConstructed stream receives false before it completes.
  it("emits isConstructed as false during disposal, then completes", () => {
    const vm = makeProbe();
    vm.construct();
    const events: string[] = [];
    observeProperty(vm, "isConstructed").subscribe({
      next: (value) => events.push(`value:${value}`),
      complete: () => events.push("complete"),
    });

    vm.dispose();

    expect(events).toEqual(["value:true", "value:false", "complete"]);
  });

  // Rule 5: a subscription after disposal emits nothing and completes at once.
  it("completes at once, without a value, for a subscription made after disposal", () => {
    const vm = makeProbe();
    vm.dispose();
    const seen: number[] = [];
    let completed = false;

    observeProperty(vm, "count").subscribe({
      next: (value) => seen.push(value),
      complete: () => {
        completed = true;
      },
    });

    expect(seen).toEqual([]);
    expect(completed).toBe(true);
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });

  // Rule 6: unsubscribing detaches the subscription and reads nothing afterwards.
  it("detaches on unsubscribe and reads nothing afterwards", () => {
    const vm = makeProbe();
    const seen: number[] = [];
    const subscription = observeProperty(vm, "count").subscribe((value) => seen.push(value));
    subscription.unsubscribe();
    const readsBefore = vm.countReads;

    vm.count = 9;

    expect(seen).toEqual([0]);
    expect(vm.countReads).toBe(readsBefore);
  });

  // Rule 7: a throwing getter ends the subscription with that error.
  it("ends the subscription with the error when the getter throws", () => {
    const vm = makeProbe();
    const boom = new Error("getter failed");
    const errors: unknown[] = [];
    const seen: number[] = [];
    observeProperty(vm, "count").subscribe({
      next: (value) => seen.push(value),
      error: (error: unknown) => errors.push(error),
    });

    vm.readError = boom;
    vm.touch("count");

    expect(errors).toEqual([boom]);
    expect(seen).toEqual([0]);
  });

  // Rule 7: a throwing getter at the first read errors the subscribe call's stream.
  it("errors at the first read when the getter already throws", () => {
    const vm = makeProbe();
    const boom = new Error("first read failed");
    vm.readError = boom;
    const errors: unknown[] = [];

    observeProperty(vm, "count").subscribe({ error: (error: unknown) => errors.push(error) });

    expect(errors).toEqual([boom]);
  });

  // Rule 7: a throwing equality ends the subscription with that error.
  it("ends the subscription with the error when equality throws", () => {
    const vm = makeProbe();
    const boom = new Error("equality failed");
    const errors: unknown[] = [];
    observeProperty(vm, "count", {
      equality: () => {
        throw boom;
      },
    }).subscribe({ error: (error: unknown) => errors.push(error) });

    vm.touch("count");

    expect(errors).toEqual([boom]);
  });

  // Custom equality decides which changed values are emitted.
  it("suppresses values that the custom equality calls equal", () => {
    const vm = makeProbe();
    const seen: string[] = [];
    const subscription = observeProperty(vm, "label", {
      equality: (a, b) => a.toLowerCase() === b.toLowerCase(),
    }).subscribe((value) => seen.push(value));

    vm.label = "Alpha";
    vm.label = "ALPHA";
    vm.label = "beta";

    expect(seen).toEqual(["", "Alpha", "beta"]);
    subscription.unsubscribe();
  });

  // The default equality is Object.is (spec/03 §7.4): NaN equals NaN, and +0 differs from -0.
  it("uses Object.is by default", () => {
    const vm = makeProbe();
    vm.count = Number.NaN;
    const seen: number[] = [];
    const subscription = observeProperty(vm, "count").subscribe((value) => seen.push(value));

    vm.touch("count");
    vm.count = Number.NaN;

    expect(seen).toEqual([Number.NaN]);
    subscription.unsubscribe();
  });

  // Types: the name must be a property of the source, and the value has the property's type.
  it("types the stream by the property and rejects an unknown name", () => {
    const vm = makeProbe();
    const count: Observable<number> = observeProperty(vm, "count");
    const label: Observable<string> = observeProperty(vm, "label");
    // @ts-expect-error — "cuont" is not a property of ProbeVM.
    observeProperty(vm, "cuont");
    expect(count).toBeDefined();
    expect(label).toBeDefined();
  });
});
