/**
 * Executable form of the appearance-scoped activation recipe in
 * docs/content/integration/index.md (#392). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus,
  MessageHub,
  NullDispatcher,
} from "../../src/index.js";

// docs-snippet:start activation
/**
 * Keeps a view-model constructed while at least one view shows it. It
 * destructs only a view-model that it constructed, and it never disposes:
 * the owner does.
 */
class Activation {
  readonly #vm: ComponentVMBase;
  #leases = 0;
  #constructedHere = false;

  constructor(vm: ComponentVMBase) {
    this.#vm = vm;
  }

  /** Call when a view appears. Returns the call for its disappearance. */
  acquire(): () => void {
    if (this.#leases === 0 && !this.#vm.isConstructed) {
      // A failure, or a disposed view-model, throws here: no lease is taken.
      this.#vm.construct();
      this.#constructedHere = true;
    }
    this.#leases += 1;
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#leases -= 1;
      if (this.#leases > 0 || !this.#constructedHere) return;
      this.#constructedHere = false;
      if (this.#vm.isConstructed) this.#vm.destruct();
    };
  }
}
// docs-snippet:end activation

const services = () => ({ hub: new MessageHub(), dispatcher: NullDispatcher.INSTANCE });

describe("appearance-scoped activation recipe", () => {
  it("constructs on the first view and destructs after the last", () => {
    const vm = new ComponentVMOf({ name: "note", model: 1, ...services() });
    const activation = new Activation(vm);
    // docs-snippet:start activation-use
    // Two views show one note, for example a list row and a preview pane.
    const releaseRow = activation.acquire(); // constructs
    const releasePreview = activation.acquire();
    releaseRow(); // the preview still shows it: stays constructed
    releasePreview(); // the last view left: destructs
    const releaseAgain = activation.acquire(); // the view returns: constructs again
    // docs-snippet:end activation-use
    expect(vm.isConstructed).toBe(true);
    releaseAgain();
    releaseAgain();
    expect(vm.status).toBe(ConstructionStatus.Destructed);
  });

  it("keeps the view-model constructed between overlapping leases", () => {
    const vm = new ComponentVMOf({ name: "note", model: 1, ...services() });
    const activation = new Activation(vm);
    const statuses: ConstructionStatus[] = [];
    vm.propertyChanged.subscribe((name) => { if (name === "status") statuses.push(vm.status); });
    const a = activation.acquire();
    const b = activation.acquire();
    a();
    const c = activation.acquire();
    b();
    c();
    expect(statuses.filter((s) => s === ConstructionStatus.Constructed)).toHaveLength(1);
    expect(statuses.filter((s) => s === ConstructionStatus.Destructed)).toHaveLength(1);
  });

  it("never destructs a view-model that its owner constructed", () => {
    const { hub, dispatcher } = services();
    const parent = new CompositeVM<ComponentVMOf<number>>({ name: "parent", hub, dispatcher });
    const child = new ComponentVMOf({ name: "child", model: 1, hub, dispatcher });
    parent.add(child);
    parent.construct();
    const release = new Activation(child).acquire();
    release();
    expect(child.isConstructed).toBe(true);
  });

  it("surfaces a construct failure and takes no lease", () => {
    let fail = true;
    const onConstruct = () => {
      if (fail) throw new Error("no access");
    };
    const vm = new ComponentVMOf({ name: "bad", model: 1, ...services(), onConstruct });
    const activation = new Activation(vm);
    expect(() => activation.acquire()).toThrow("no access");
    fail = false;
    const release = activation.acquire();
    release();
    // Only the second acquire took a lease, so one release destructs.
    expect(vm.status).toBe(ConstructionStatus.Destructed);
  });

  it("refuses a disposed view-model", () => {
    const vm = new ComponentVMOf({ name: "gone", model: 1, ...services() });
    vm.dispose();
    expect(() => new Activation(vm).acquire()).toThrow();
  });

  it("keeps command eligibility across leases", () => {
    const vm = new ComponentVMOf({ name: "note", model: 1, ...services() });
    const activation = new Activation(vm);
    let changes = 0;
    vm.reconstructCommand.canExecuteChanged.subscribe(() => { changes += 1; });
    const release = activation.acquire();
    expect(vm.reconstructCommand.canExecute()).toBe(true);
    release();
    expect(vm.reconstructCommand.canExecute()).toBe(false);
    expect(changes).toBeGreaterThan(0);
  });
});
