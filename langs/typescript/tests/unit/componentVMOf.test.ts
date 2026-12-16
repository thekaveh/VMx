// Unit tests for ComponentVMOf builder optional setters — paths that no
// conformance test, example, or doc exercised (spec/10 §2 optional setters) —
// and the model equality option on the constructor, create() and builder paths.

import { describe, expect, it } from "vitest";
import {
  ComponentVMOf,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

interface Tab {
  title: string;
}

interface Row {
  id: number;
  title: string;
}

function services() {
  return { hub: new MessageHub(), disp: RxDispatcher.immediate() };
}

function sameId(a: Row, b: Row): boolean {
  return a.id === b.id;
}

/** Records each PropertyChanged notification of `vm` on both channels, in order. */
function traceChannels(hub: MessageHub, vm: ComponentVMOf<Row>): string[] {
  const trace: string[] = [];
  hub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage && message.sender === vm) {
      trace.push(`hub:${message.propertyName}`);
    }
  });
  vm.propertyChanged.subscribe((name) => trace.push(`local:${name}`));
  return trace;
}

describe("ComponentVMOfBuilder – optional setters", () => {
  it("vmType overrides the reported type", () => {
    const { hub, disp } = services();
    const vm = ComponentVMOf.builder<Tab>()
      .name("typed")
      .model({ title: "home" })
      .vmType(ViewModelType.Aggregate)
      .services(hub, disp)
      .build();

    expect(vm.type).toBe(ViewModelType.Aggregate);
  });

  it("onModelChanged callback fires on model set", () => {
    const { hub, disp } = services();
    const seen: Tab[] = [];
    const vm = ComponentVMOf.builder<Tab>()
      .name("watched")
      .model({ title: "home" })
      .onModelChanged((m) => seen.push(m))
      .services(hub, disp)
      .build();

    vm.model = { title: "settings" };

    expect(seen.map((m) => m.title)).toEqual(["settings"]);
  });
});

describe("ComponentVMOf modelEquals – constructor, create and builder paths", () => {
  const current: Row = { id: 1, title: "one" };
  const sameIdCandidate: Row = { id: 1, title: "renamed" };
  const otherCandidate: Row = { id: 2, title: "two" };

  it("the constructor option makes an equal candidate silent and receives (current, candidate)", () => {
    const { hub, disp } = services();
    const calls: Array<[Row, Row]> = [];
    let callbacks = 0;
    const vm = new ComponentVMOf<Row>({
      name: "row",
      model: current,
      hub,
      dispatcher: disp,
      onModelChanged: () => {
        callbacks += 1;
      },
      modelEquals: (a, b) => {
        calls.push([a, b]);
        return sameId(a, b);
      },
    });
    const trace = traceChannels(hub, vm);

    vm.model = sameIdCandidate;

    expect(calls).toHaveLength(1);
    expect(calls[0]?.[0]).toBe(current);
    expect(calls[0]?.[1]).toBe(sameIdCandidate);
    expect(vm.model).toBe(current);
    expect(trace).toEqual([]);
    expect(callbacks).toBe(0);
  });

  it("the constructor option lets a different model through with one notification per channel", () => {
    const { hub, disp } = services();
    let callbacks = 0;
    const vm = new ComponentVMOf<Row>({
      name: "row",
      model: current,
      hub,
      dispatcher: disp,
      onModelChanged: () => {
        callbacks += 1;
      },
      modelEquals: sameId,
    });
    const trace = traceChannels(hub, vm);

    vm.model = otherCandidate;

    expect(vm.model).toBe(otherCandidate);
    expect(trace).toEqual(["hub:model", "local:model"]);
    expect(callbacks).toBe(1);
  });

  it("create() passes the option to the setter, so an equal candidate is silent", () => {
    const { hub, disp } = services();
    const vm = ComponentVMOf.create<Row>({
      name: "row",
      model: current,
      hub,
      dispatcher: disp,
      modelEquals: sameId,
    });
    const trace = traceChannels(hub, vm);

    vm.model = sameIdCandidate;
    expect(vm.model).toBe(current);
    expect(trace).toEqual([]);

    vm.model = otherCandidate;
    expect(vm.model).toBe(otherCandidate);
    expect(trace).toEqual(["hub:model", "local:model"]);
  });

  it("the builder option makes an equal candidate silent and receives (current, candidate)", () => {
    const { hub, disp } = services();
    const calls: Array<[Row, Row]> = [];
    const vm = ComponentVMOf.builder<Row>()
      .name("row")
      .model(current)
      .modelEquals((a, b) => {
        calls.push([a, b]);
        return sameId(a, b);
      })
      .services(hub, disp)
      .build();
    const trace = traceChannels(hub, vm);

    vm.model = sameIdCandidate;

    expect(calls).toHaveLength(1);
    expect(calls[0]?.[0]).toBe(current);
    expect(calls[0]?.[1]).toBe(sameIdCandidate);
    expect(vm.model).toBe(current);
    expect(trace).toEqual([]);
  });

  it("without the option the setter keeps === and announces an equal-content new object", () => {
    const { hub, disp } = services();
    const vm = ComponentVMOf.create<Row>({
      name: "row",
      model: current,
      hub,
      dispatcher: disp,
    });
    const trace = traceChannels(hub, vm);

    vm.model = { ...current };

    expect(trace).toEqual(["hub:model", "local:model"]);
  });

  it("a throwing equality leaves the model and hint unchanged, announces nothing and reaches the caller", () => {
    const { hub, disp } = services();
    let callbacks = 0;
    const failure = new Error("equality failed");
    const vm = ComponentVMOf.builder<Row>()
      .name("row")
      .model(current)
      .modeledHinter((m) => `hint:${m.title}`)
      .onModelChanged(() => {
        callbacks += 1;
      })
      .modelEquals(() => {
        throw failure;
      })
      .services(hub, disp)
      .build();
    const trace = traceChannels(hub, vm);
    const hint = vm.modeledHint;

    expect(() => {
      vm.model = otherCandidate;
    }).toThrow(failure);

    expect(vm.model).toBe(current);
    expect(vm.modeledHint).toBe(hint);
    expect(trace).toEqual([]);
    expect(callbacks).toBe(0);
  });
});
