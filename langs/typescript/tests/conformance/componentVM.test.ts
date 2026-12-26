import { describe, it, expect } from "vitest";
import {
  ConstructionStatus,
  MessageHub,
  ComponentVM,
  ComponentVMOf,
  ReadonlyComponentVMOf,
  ConstructionStatusChangedMessage,
  PropertyChangedMessage,
  CompositeVM,
  ComponentVMBase,
  ForwardingComponentVM,
  ViewModelType,
  observeProperty,
} from "../../src/index.js";
import { makeDispatcher, makeHub } from "../support/helpers.js";

// ---------------------------------------------------------------------------
// CVM-001
// ---------------------------------------------------------------------------

describe("CVM-001", () => {
  it("Construct emits ConstructionStatusChangedMessage(Constructed)", () => {
    const hub = makeHub();
    const vm = ComponentVMOf.builder<string>()
      .name("v")
      .model("m")
      .services(hub, makeDispatcher())
      .build();

    const observed: ConstructionStatus[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof ConstructionStatusChangedMessage) observed.push(m.status);
    });

    vm.construct();

    expect(observed).toEqual([ConstructionStatus.Constructing, ConstructionStatus.Constructed]);
    expect(vm.isConstructed).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// CVM-002
// ---------------------------------------------------------------------------

describe("CVM-002", () => {
  it("Modeled component fires PropertyChanged('Model') on set", () => {
    const hub = makeHub();
    const vm = ComponentVMOf.builder<string>()
      .name("v")
      .model("m1")
      .services(hub, makeDispatcher())
      .build();

    const received: string[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) received.push(m.propertyName);
    });

    vm.model = "m2";

    // Exactly one PropertyChanged for "model" (catches duplicate emissions).
    expect(received.filter((p) => p === "model")).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// CVM-003
// ---------------------------------------------------------------------------

describe("CVM-003", () => {
  it("ReadonlyComponentVMOf has no Model setter", () => {
    const hub = makeHub();
    const m = "initial-model";
    const vm = ReadonlyComponentVMOf.builder<string>()
      .name("v")
      .model(m)
      .services(hub, makeDispatcher())
      .build();

    expect(vm.model).toBe(m);
    // TypeScript type system enforces no setter; verify at runtime by checking
    // there is no setter via property descriptor.
    const descriptor = Object.getOwnPropertyDescriptor(
      Object.getPrototypeOf(vm),
      "model",
    );
    expect(descriptor?.set).toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// CVM-004
// ---------------------------------------------------------------------------

describe("CVM-004", () => {
  it("ModeledHint recomputes when Model changes", () => {
    const hub = makeHub();
    const vm = ComponentVMOf.builder<{ id: number }>()
      .name("v")
      .model({ id: 7 })
      .modeledHinter((m) => `hint:${m.id}`)
      .services(hub, makeDispatcher())
      .build();

    const received: string[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) received.push(m.propertyName);
    });

    vm.model = { id: 8 };

    expect(vm.modeledHint).toBe("hint:8");
    // Exactly one PropertyChanged for "modeledHint" (catches duplicate emissions).
    expect(received.filter((p) => p === "modeledHint")).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// CVM-005
// ---------------------------------------------------------------------------

describe("CVM-005", () => {
  it("Name and Hint are immutable post-construction", () => {
    const hub = makeHub();
    const vm = ComponentVM.builder()
      .name("orig")
      .hint("h")
      .services(hub, makeDispatcher())
      .build();

    expect(vm.name).toBe("orig");
    expect(vm.hint).toBe("h");

    // Spec CVM-005: neither Name nor Hint exposes a public setter.
    const nameDesc = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(vm), "name");
    expect(nameDesc?.set).toBeUndefined();
    const hintDesc = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(vm), "hint");
    expect(hintDesc?.set).toBeUndefined();
  });
});

// ---------------------------------------------------------------------------
// CVM-006
// ---------------------------------------------------------------------------

describe("CVM-006", () => {
  it("SelectCommand can_execute reflects selection state", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm = ComponentVMOf.builder<string>()
      .name("v")
      .model("m")
      .services(hub, disp)
      .build();
    const parent = CompositeVM.builder<typeof vm>()
      .name("parent")
      .services(hub, disp)
      .children(() => [vm])
      .build();

    parent.construct();

    // vm is Constructed, parent.current is null → canSelect should be true
    expect(vm.selectCommand.canExecute()).toBe(true);

    vm.select();
    // Now vm is current → canSelect returns false
    expect(vm.selectCommand.canExecute()).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// CVM-011
// ---------------------------------------------------------------------------

describe("CVM-011", () => {
  it("select, the old child's deselect, add and remove re-raise the selection commands", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const a = ComponentVM.builder().name("a").services(hub, disp).build();
    const b = ComponentVM.builder().name("b").services(hub, disp).build();
    const parent = CompositeVM.builder<ComponentVM>()
      .name("p")
      .services(hub, disp)
      .children(() => [a, b])
      .build();
    parent.construct();

    const selectSeen: boolean[] = [];
    const deselectSeen: boolean[] = [];
    a.selectCommand.canExecuteChanged.subscribe(() => selectSeen.push(a.selectCommand.canExecute()));
    a.deselectCommand.canExecuteChanged.subscribe(() => deselectSeen.push(a.deselectCommand.canExecute()));

    a.select();
    expect(selectSeen).toEqual([false]);
    expect(deselectSeen).toEqual([true]);
    selectSeen.length = 0;
    deselectSeen.length = 0;

    b.select();
    expect(deselectSeen).toEqual([false]);
    expect(selectSeen).toEqual([true]);

    const c = ComponentVM.builder().name("c").services(hub, disp).build();
    c.construct();
    const addedSeen: boolean[] = [];
    const nestedAddOk: boolean[] = [];
    const extra = ComponentVM.builder().name("extra").services(hub, disp).build();
    extra.construct();
    c.selectCommand.canExecuteChanged.subscribe(() => {
      addedSeen.push(c.selectCommand.canExecute());
      if (nestedAddOk.length === 0) {
        // The notification runs after the membership change (ADR-0242), so no
        // transaction is open and a subscriber may start another change.
        try {
          parent.add(extra);
          nestedAddOk.push(true);
        } catch {
          nestedAddOk.push(false);
        }
      }
    });

    parent.add(c);
    expect(addedSeen).toEqual([true]);
    expect(nestedAddOk).toEqual([true]);
    addedSeen.length = 0;

    parent.remove(c);
    expect(addedSeen).toEqual([false]);
  });
});

class NotificationProbeVM extends ComponentVMBase {
  #value = 0;

  constructor(hub: MessageHub) {
    super({ name: "probe", hint: "", hub, dispatcher: makeDispatcher() });
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get value(): number {
    return this.#value;
  }

  set value(value: number) {
    if (this.#value === value) return;
    this.#value = value;
    this._notifyPropertyChanged("value");
  }

  emitValueNotification(): void {
    this._notifyPropertyChanged("value");
  }

  raiseLocalValueNotification(): void {
    this._raisePropertyChanged("value");
  }
}

describe("CVM-007", () => {
  it("emits one hub notification before one local notification", () => {
    const hub = makeHub();
    const vm = new NotificationProbeVM(hub);
    const trace: string[] = [];
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "value") {
        trace.push(`hub:${String(vm.value)}`);
      }
    });
    vm.propertyChanged.subscribe((name) => trace.push(`local:${name}:${String(vm.value)}`));

    vm.value = 7;

    expect(trace).toEqual(["hub:7", "local:value:7"]);
  });

  it("documents deferred delivery and completes an admitted pair across disposal", () => {
    const batchedHub = makeHub();
    const batchedVm = new NotificationProbeVM(batchedHub);
    const batchedTrace: string[] = [];
    batchedHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "value") {
        batchedTrace.push("hub");
      }
    });
    batchedVm.propertyChanged.subscribe((name) => {
      if (name === "value") batchedTrace.push("local");
    });

    batchedHub.batch(() => {
      batchedVm.value = 7;
    });

    expect(batchedTrace).toEqual(["local", "hub"]);

    const disposingHub = makeHub();
    const disposingVm = new NotificationProbeVM(disposingHub);
    const disposingTrace: string[] = [];
    disposingHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "value") {
        disposingTrace.push("hub");
        disposingVm.dispose();
      }
    });
    disposingVm.propertyChanged.subscribe((name) => {
      if (name === "value") disposingTrace.push("local");
    });

    disposingVm.value = 7;

    expect(disposingTrace).toEqual(["hub", "local"]);
  });
});

describe("CVM-008", () => {
  it("leaves equality suppression to the setter", () => {
    const hub = makeHub();
    const vm = new NotificationProbeVM(hub);
    const hubNames: string[] = [];
    const localNames: string[] = [];
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) hubNames.push(message.propertyName);
    });
    vm.propertyChanged.subscribe((name) => localNames.push(name));

    vm.value = 7;
    vm.value = 7;

    expect(hubNames).toEqual(["value"]);
    expect(localNames).toEqual(["value"]);
  });
});

describe("CVM-009", () => {
  it("is inert after disposal", () => {
    const hub = makeHub();
    const vm = new NotificationProbeVM(hub);
    const hubNames: string[] = [];
    const localNames: string[] = [];
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) hubNames.push(message.propertyName);
    });
    vm.propertyChanged.subscribe((name) => localNames.push(name));
    vm.dispose();
    hubNames.length = 0;
    localNames.length = 0;

    vm.emitValueNotification();
    // The local-only primitive is inert after disposal too (ADR-0223).
    vm.raiseLocalValueNotification();

    expect(hubNames).toEqual([]);
    expect(localNames).toEqual([]);
  });
});

describe("CVM-010", () => {
  it("explicitly republishes the retained model across modeled component variants", () => {
    const model = { value: 7 };
    let hinterCalls = 0;
    let callbackCalls = 0;
    const hub = makeHub();
    const vm = ComponentVMOf.builder<typeof model>()
      .name("writable")
      .model(model)
      .modeledHinter((value) => {
        hinterCalls += 1;
        return `hint:${String(value.value)}`;
      })
      .onModelChanged(() => {
        callbackCalls += 1;
      })
      .services(hub, makeDispatcher())
      .build();
    const hint = vm.modeledHint;
    const hinterCallsAfterBuild = hinterCalls;
    const trace: string[] = [];
    hub.messages.subscribe((message) => {
      if (
        message instanceof PropertyChangedMessage &&
        message.propertyName === "model" &&
        message.sender === vm
      ) {
        trace.push("hub:model");
      }
    });
    vm.propertyChanged.subscribe((name) => {
      if (name === "model") trace.push("local:model");
    });

    vm.republishModel();

    expect(vm.model).toBe(model);
    expect(vm.modeledHint).toBe(hint);
    expect(hinterCalls).toBe(hinterCallsAfterBuild);
    expect(callbackCalls).toBe(0);
    expect(trace).toEqual(["hub:model", "local:model"]);

    trace.length = 0;
    vm.model = model;
    expect(trace).toEqual([]);

    const replacement = { value: 8 };
    trace.length = 0;
    vm.model = replacement;

    expect(vm.model).toBe(replacement);
    expect(vm.modeledHint).toBe("hint:8");
    expect(hinterCalls).toBe(hinterCallsAfterBuild + 1);
    expect(callbackCalls).toBe(1);
    expect(trace).toEqual(["hub:model", "local:model"]);

    const readonlyHub = makeHub();
    const readonlyVm = ReadonlyComponentVMOf.builder<typeof model>()
      .name("readonly")
      .model(model)
      .services(readonlyHub, makeDispatcher())
      .build();
    const readonlyTrace: string[] = [];
    readonlyHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "model") {
        readonlyTrace.push("hub:model");
      }
    });
    readonlyVm.propertyChanged.subscribe((name) => {
      if (name === "model") readonlyTrace.push("local:model");
    });

    readonlyVm.republishModel();

    expect(readonlyVm.model).toBe(model);
    expect(readonlyTrace).toEqual(["hub:model", "local:model"]);

    const wrappedHub = makeHub();
    const wrapped = ComponentVMOf.builder<typeof model>()
      .name("wrapped")
      .model(model)
      .services(wrappedHub, makeDispatcher())
      .build();
    const forwarding = new ForwardingComponentVM(wrapped);
    const forwardedSenders: unknown[] = [];
    const forwardedLocal: string[] = [];
    wrappedHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "model") {
        forwardedSenders.push(message.sender);
      }
    });
    forwarding.propertyChanged.subscribe((name) => forwardedLocal.push(name));

    forwarding.republishModel();

    expect(forwardedSenders).toEqual([wrapped]);
    expect(forwardedLocal).toEqual(["model"]);

    const nullVm = ComponentVMOf.builder<typeof model>()
      .name("null")
      .model(model)
      .withNullServices()
      .build();
    const nullLocal: string[] = [];
    nullVm.propertyChanged.subscribe((name) => nullLocal.push(name));

    nullVm.republishModel();

    expect(nullLocal).toEqual(["model"]);

    const disposedHub = makeHub();
    const disposedVm = ComponentVMOf.builder<typeof model>()
      .name("disposed")
      .model(model)
      .services(disposedHub, makeDispatcher())
      .build();
    const disposedHubNames: string[] = [];
    const disposedLocal: string[] = [];
    disposedHub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) {
        disposedHubNames.push(message.propertyName);
      }
    });
    disposedVm.propertyChanged.subscribe((name) => disposedLocal.push(name));
    disposedVm.dispose();
    disposedHubNames.length = 0;
    disposedLocal.length = 0;

    disposedVm.republishModel();

    expect(disposedHubNames).toEqual([]);
    expect(disposedLocal).toEqual([]);

    const reentrantHub = makeHub();
    const reentrantVm = ComponentVMOf.builder<typeof model>()
      .name("reentrant")
      .model(model)
      .services(reentrantHub, makeDispatcher())
      .build();
    let reentered = false;
    const reentrantTrace: string[] = [];
    reentrantHub.messages.subscribe((message) => {
      if (!(message instanceof PropertyChangedMessage) || message.propertyName !== "model") return;
      reentrantTrace.push("hub:model");
      if (reentered) return;
      reentered = true;
      reentrantVm.republishModel();
    });
    reentrantVm.propertyChanged.subscribe((name) => {
      if (name === "model") reentrantTrace.push("local:model");
    });

    reentrantVm.republishModel();

    expect(reentrantTrace).toEqual(["hub:model", "local:model", "hub:model", "local:model"]);
  });
});

// ---------------------------------------------------------------------------
// CVM-012 — a failed reconstruct is reported once on the command's channel
// ---------------------------------------------------------------------------

describe("CVM-012", () => {
  // TypeScript has no separate error channel: the hook's error leaves Execute.
  // Returns the error that `fn` throws, or undefined when it does not throw.
  function errorThrownBy(fn: () => void): unknown {
    try {
      fn();
    } catch (error) {
      return error;
    }
    return undefined;
  }

  it("a component whose onConstruct throws on its second call throws that error from reconstruct and ends Destructed", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const boom = new Error("onConstruct failed on reconstruct");
    let constructCalls = 0;
    const vm = ComponentVM.builder()
      .name("v")
      .services(hub, disp)
      .onConstruct(() => {
        constructCalls += 1;
        if (constructCalls === 2) throw boom;
      })
      .build();
    vm.construct();

    expect(errorThrownBy(() => vm.reconstructCommand.execute())).toBe(boom);
    expect(vm.status).toBe(ConstructionStatus.Destructed);
  });

  it("a composite whose child's onConstruct throws on its second call throws that error from the composite's reconstruct and ends Destructed", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const boom = new Error("child onConstruct failed on reconstruct");
    let childConstructCalls = 0;
    const child = ComponentVM.builder()
      .name("a")
      .services(hub, disp)
      .onConstruct(() => {
        childConstructCalls += 1;
        if (childConstructCalls === 2) throw boom;
      })
      .build();
    const parent = CompositeVM.builder<ComponentVM>()
      .name("p")
      .services(hub, disp)
      .children(() => [child])
      .build();
    parent.construct();

    expect(errorThrownBy(() => parent.reconstructCommand.execute())).toBe(boom);
    expect(parent.status).toBe(ConstructionStatus.Destructed);
  });

  it("a successful reconstruct lets the command's execute return without throwing", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm = ComponentVM.builder()
      .name("w")
      .services(hub, disp)
      .onConstruct(() => {})
      .onDestruct(() => {})
      .build();
    vm.construct();

    expect(errorThrownBy(() => vm.reconstructCommand.execute())).toBeUndefined();
    expect(vm.status).toBe(ConstructionStatus.Constructed);
  });
});

// ---------------------------------------------------------------------------
// VMX-006 — post-dispose isCurrent change is a silent no-op
// ---------------------------------------------------------------------------

describe("VMX-006", () => {
  it("setting isCurrent after dispose leaks no PropertyChangedMessage", () => {
    const hub = makeHub();
    const disp = makeDispatcher();
    const vm = ComponentVMOf.builder<string>()
      .name("v")
      .model("m")
      .services(hub, disp)
      .build();
    vm.construct();
    vm.dispose();

    const propNames: string[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) propNames.push(m.propertyName);
    });

    // The two steps a composite runs for a selection change: commit, then publish.
    if (vm._commitIsCurrent(true)) vm._publishIsCurrent();

    // spec/02 invariant 3 — Disposed is terminal: no PropertyChangedMessage leaks.
    expect(propNames).not.toContain("isCurrent");
    expect(vm.isCurrent).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// CVM-014 to CVM-016 — the typed stream of one property (spec/05 §2.4)
// ---------------------------------------------------------------------------

class PropertyStreamVM extends ComponentVMBase {
  #count = 0;
  #label = "";
  /** How many times `count` was read. */
  countReads = 0;

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get count(): number {
    this.countReads += 1;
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

  // Notify without a change, as a property whose value did not move.
  notify(name: "count" | "label"): void {
    this._notifyPropertyChanged(name);
  }
}

function makePropertyStreamVM(): PropertyStreamVM {
  return new PropertyStreamVM({ name: "v", hub: makeHub(), dispatcher: makeDispatcher() });
}

describe("CVM-014", () => {
  it("the current value is emitted during the subscribe call, a change emits the new value, and another name emits nothing", () => {
    const vm = makePropertyStreamVM();
    vm.count = 2;
    const events: string[] = [];
    let subscribing = true;

    const subscription = observeProperty(vm, "count").subscribe((value) => {
      events.push(`${subscribing ? "during" : "after"}:${value}`);
    });
    subscribing = false;
    vm.count = 3;
    const readsBefore = vm.countReads;
    vm.label = "changed";

    expect(events).toEqual(["during:2", "after:3"]);
    expect(vm.countReads).toBe(readsBefore);
    subscription.unsubscribe();
  });
});

describe("CVM-015", () => {
  it("an unchanged value emits nothing, and a custom equality suppresses a custom-equal value", () => {
    const vm = makePropertyStreamVM();
    const counts: number[] = [];
    const countSubscription = observeProperty(vm, "count").subscribe((value) => counts.push(value));
    vm.notify("count");

    const labels: string[] = [];
    const labelSubscription = observeProperty(vm, "label", {
      equality: (a, b) => a.trim() === b.trim(),
    }).subscribe((value) => labels.push(value));
    vm.label = "a";
    vm.label = " a ";

    expect(counts).toEqual([0]);
    expect(labels).toEqual(["", "a"]);
    countSubscription.unsubscribe();
    labelSubscription.unsubscribe();
  });

  it("a second subscriber starts from its own current value", () => {
    const vm = makePropertyStreamVM();
    const first: number[] = [];
    const firstSubscription = observeProperty(vm, "count").subscribe((value) => first.push(value));
    vm.count = 5;

    const second: number[] = [];
    const secondSubscription = observeProperty(vm, "count").subscribe((value) => second.push(value));
    vm.count = 6;

    expect(first).toEqual([0, 5, 6]);
    expect(second).toEqual([5, 6]);
    firstSubscription.unsubscribe();
    secondSubscription.unsubscribe();
  });
});

describe("CVM-016", () => {
  it("disposal completes the stream, and an IsConstructed stream receives false before completion", () => {
    const vm = makePropertyStreamVM();
    vm.construct();
    const events: string[] = [];
    observeProperty(vm, "isConstructed").subscribe({
      next: (value) => events.push(`value:${value}`),
      complete: () => events.push("complete"),
    });

    vm.dispose();

    expect(events).toEqual(["value:true", "value:false", "complete"]);
  });

  it("a subscription after disposal emits nothing and completes, and a disposed subscription receives nothing more", () => {
    const vm = makePropertyStreamVM();
    const seen: number[] = [];
    const subscription = observeProperty(vm, "count").subscribe((value) => seen.push(value));
    subscription.unsubscribe();
    vm.count = 4;

    vm.dispose();
    const late: number[] = [];
    let lateCompleted = false;
    observeProperty(vm, "count").subscribe({
      next: (value) => late.push(value),
      complete: () => {
        lateCompleted = true;
      },
    });

    expect(seen).toEqual([0]);
    expect(late).toEqual([]);
    expect(lateCompleted).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// CVM-017 — the optional model equality decides whether an assignment is silent
// ---------------------------------------------------------------------------

interface IdentifiedModel {
  id: number;
  title: string;
}

describe("CVM-017", () => {
  it("an equality that compares only id keeps a same-id assignment silent, and a different id announces once per channel", () => {
    const current: IdentifiedModel = { id: 1, title: "one" };
    const hub = makeHub();
    const calls: Array<[IdentifiedModel, IdentifiedModel]> = [];
    let callbacks = 0;
    const vm = ComponentVMOf.builder<IdentifiedModel>()
      .name("writable")
      .model(current)
      .modeledHinter((m) => `hint:${m.title}`)
      .onModelChanged(() => {
        callbacks += 1;
      })
      .modelEquals((a, b) => {
        calls.push([a, b]);
        return a.id === b.id;
      })
      .services(hub, makeDispatcher())
      .build();
    const trace: string[] = [];
    hub.messages.subscribe((message) => {
      if (
        message instanceof PropertyChangedMessage &&
        message.propertyName === "model" &&
        message.sender === vm
      ) {
        trace.push("hub:model");
      }
    });
    vm.propertyChanged.subscribe((name) => {
      if (name === "model") trace.push("local:model");
    });

    // Given a writable modeled component whose equality compares only id.
    // When a new object with the same id and changed content is assigned.
    const sameId: IdentifiedModel = { id: 1, title: "renamed" };
    vm.model = sameId;

    // Then neither channel emits, and the model, hint and callback stay unchanged.
    expect(trace).toEqual([]);
    expect(vm.model).toBe(current);
    expect(vm.modeledHint).toBe("hint:one");
    expect(callbacks).toBe(0);
    // And the function receives (current, candidate).
    expect(calls).toHaveLength(1);
    expect(calls[0]?.[0]).toBe(current);
    expect(calls[0]?.[1]).toBe(sameId);

    // When a model with a different id is assigned.
    const other: IdentifiedModel = { id: 2, title: "two" };
    vm.model = other;

    // Then one model notification per channel and one callback run occur.
    expect(trace).toEqual(["hub:model", "local:model"]);
    expect(callbacks).toBe(1);
    expect(vm.model).toBe(other);
    expect(vm.modeledHint).toBe("hint:two");
  });
});
