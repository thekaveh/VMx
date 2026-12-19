import { describe, expect, it } from "vitest";
import { ComponentVMOf } from "../../src/index.js";
import { captureRxUnhandledErrors } from "../setup.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

// A modeled leaf prepares the hint, commits Model and ModeledHint together, then
// notifies. A nested assignment makes the outer call's remaining steps stale
// (spec/05 §3, CVM-013).
describe("CVM-013", () => {
  it("a model observer reads the new modeled hint", () => {
    const vm = ComponentVMOf.builder<number>()
      .name("count")
      .model(1)
      .modeledHinter((m) => `hint:${m}`)
      .services(makeHub(), makeDispatcher())
      .build();
    const seen: Array<[number, string]> = [];
    const subscription = vm.propertyChanged.subscribe((name) => {
      if (name === "model") seen.push([vm.model, vm.modeledHint]);
    });

    vm.model = 2;

    expect(seen).toEqual([[2, "hint:2"]]);
    subscription.unsubscribe();
  });

  it("a hinter that throws for the new model changes nothing", () => {
    const vm = ComponentVMOf.builder<number>()
      .name("count")
      .model(2)
      .modeledHinter((m) => {
        if (m === 3) throw new Error("hinter failed for model 3");
        return `hint:${m}`;
      })
      .services(makeHub(), makeDispatcher())
      .build();

    expect(() => {
      vm.model = 3;
    }).toThrow("hinter failed for model 3");
    expect(vm.model).toBe(2);
    expect(vm.modeledHint).toBe("hint:2");
  });

  it("a nested assignment from a model observer supersedes the outer call", () => {
    const callbacks: number[] = [];
    const trace: string[] = [];
    const vm = ComponentVMOf.builder<number>()
      .name("count")
      .model(1)
      .modeledHinter((m) => `hint:${m}`)
      .onModelChanged((m) => {
        callbacks.push(m);
      })
      .services(makeHub(), makeDispatcher())
      .build();
    const subscription = vm.propertyChanged.subscribe((name) => {
      trace.push(name);
      if (name === "model" && vm.model === 2) vm.model = 3;
    });

    vm.model = 2;

    expect(vm.model).toBe(3);
    expect(vm.modeledHint).toBe("hint:3");
    expect(callbacks).toEqual([3]);
    expect(trace).toEqual(["model", "model", "modeledHint"]);
    subscription.unsubscribe();
  });

  it("a failing local model observer is reported, and the remaining steps still run", async () => {
    // rxjs reports a throwing subscriber on a macrotask, so the assignment does not
    // throw synchronously; the report arrives afterwards.
    const reports = captureRxUnhandledErrors();
    const callbacks: number[] = [];
    const hints: string[] = [];
    const failure = new Error("local model observer failed");
    const vm = ComponentVMOf.builder<number>()
      .name("count")
      .model(1)
      .modeledHinter((m) => `hint:${m}`)
      .onModelChanged((m) => {
        callbacks.push(m);
      })
      .services(makeHub(), makeDispatcher())
      .build();
    const subscription = vm.propertyChanged.subscribe((name) => {
      if (name === "model") throw failure;
      if (name === "modeledHint") hints.push(vm.modeledHint);
    });

    expect(() => {
      vm.model = 2;
    }).not.toThrow();
    expect(vm.model).toBe(2);
    expect(vm.modeledHint).toBe("hint:2");
    expect(callbacks).toEqual([2]);
    expect(hints).toEqual(["hint:2"]);

    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toEqual([failure]);
    subscription.unsubscribe();
  });

  it("a nested assignment that keeps the committed hint publishes that hint once", () => {
    // The hint is the title. The nested assignment trims the body and keeps the
    // committed hint "b", which was never published, so the nested call publishes it.
    const vm = ComponentVMOf.builder<[string, string]>()
      .name("pair")
      .model(["a", "x"])
      .modeledHinter((pair) => pair[0])
      .services(makeHub(), makeDispatcher())
      .build();
    const trace: string[] = [];
    const subscription = vm.propertyChanged.subscribe((name) => {
      trace.push(name);
      if (name === "model" && vm.model[1].endsWith(" ")) {
        vm.model = [vm.model[0], vm.model[1].trimEnd()];
      }
    });

    vm.model = ["b", "y "];

    expect(vm.model).toEqual(["b", "y"]);
    expect(vm.modeledHint).toBe("b");
    expect(trace).toEqual(["model", "model", "modeledHint"]);
    subscription.unsubscribe();
  });
});
