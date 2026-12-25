// Trigger (f): a subscription to a hub helper activates the view-model that it names as the sender (R4.2), and the test
// recorder does the same for `filter.sender` (R4.5). No switch is needed. The prototype cases attack-r1-misc X6 and
// attack-r2-ordering OR1b are ported.
import { describe, expect, it } from "vitest";
import {
  AsyncResourceVM,
  ComponentVM,
  ConstructionStatus,
  ForwardingComponentVM,
  ComponentVMOf,
  FormVM,
  type IComponentVM,
  type IMessage,
  MessageHub,
  PropertyChangedMessage,
  propertyValueChangedMessagesFor,
  subscribeValue,
  whenPropertyChanged,
} from "../../../src/index.js";
import { viewModels } from "../../../src/reactive/activation.js";
import { computed, observable } from "../../../src/reactive/helpers.js";
import { setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { recordPropertyChanges } from "../../../src/testing/index.js";
import { tick } from "./support.js";
import { base, type Services, services, useNativeTracking, watch } from "./vmSupport.js";

useNativeTracking();

/** A store-like view-model: never constructed, and never observed locally. */
class Settings extends ComponentVM {
  declare unit: string;

  constructor(s: Services) {
    super(base(s, "settings"));
    observable(this, { unit: "s" });
    computed(this, "unitLabel");
  }
  get unitLabel(): string {
    return this.unit === "s" ? "seconds" : "milliseconds";
  }
}

function isActivated(vm: ComponentVM): boolean {
  return viewModels().isActivated(vm);
}

describe("trigger (f) (R4.2)", () => {
  it.each([true, false])("R4.2 f, X6 a view-model that is observed only through the hub announces its computed (native tracking %s)", (on) => {
    setNativeTrackingForTests(on);
    const s = services();
    const settings = new Settings(s);
    const seen: string[] = [];
    whenPropertyChanged(s.hub, settings, "unitLabel").subscribe(() => seen.push(settings.unitLabel));

    settings.unit = "ms";
    expect(settings.status).toBe(ConstructionStatus.Destructed);
    expect(seen).toEqual(["milliseconds"]);
  });

  it("R4.2 f whenPropertyChanged and propertyValueChangedMessagesFor activate at each subscription, not at the call", () => {
    const s = services();
    const values: unknown[] = [];
    const makers = [
      (vm: Settings) => whenPropertyChanged(s.hub, vm, "unitLabel"),
      (vm: Settings) => whenPropertyChanged(s.hub, vm, ["unit", "unitLabel"]),
      (vm: Settings) => propertyValueChangedMessagesFor(s.hub, vm, "unitLabel"),
    ];
    for (const make of makers) {
      const settings = new Settings(s);
      const stream = make(settings);
      expect(isActivated(settings)).toBe(false);
      stream.subscribe((value) => values.push(value));
      expect(isActivated(settings)).toBe(true);
    }
    expect(() => whenPropertyChanged(s.hub, new Settings(s), [])).toThrow(RangeError);
  });

  it("R4.2 f subscribeValue activates before its first read, so a later change of the computed reaches the callback", () => {
    const s = services();
    const settings = new Settings(s);
    const activated: boolean[] = [];
    const changes: string[] = [];
    subscribeValue(
      settings,
      (vm) => {
        activated.push(isActivated(vm));
        return vm.unitLabel;
      },
      (current, previous) => changes.push(`${previous} ${current}`),
    );

    settings.unit = "ms";
    expect(activated).toEqual([true, true, true]);
    expect(changes).toEqual(["seconds milliseconds"]);
  });

  it("R3.8 a decorator as the sender activates the view-model it wraps, also through a hub without the sender route", () => {
    const s = services();
    class Wrapped extends ComponentVMOf<number> {
      constructor() {
        super({ ...base(s, "wrapped"), model: 1 });
        computed(this, "twice");
      }
      get twice(): number {
        return this.model * 2;
      }
    }
    class Decorator extends ForwardingComponentVM<number> {
      readonly wrapped: Wrapped;
      constructor(wrapped: Wrapped) {
        super(wrapped);
        this.wrapped = wrapped;
      }
      get twice(): number {
        return this.wrapped.twice;
      }
    }
    for (const hub of [s.hub, { messages: s.hub.messages }]) {
      const decorator = new Decorator(new Wrapped());
      const seen: number[] = [];
      whenPropertyChanged(hub, decorator, "twice").subscribe(() => seen.push(decorator.twice));
      decorator.wrapped.model = 2;
      expect(seen).toEqual([4]);
    }
  });

  it("R4.2 f a sender that is no view-model activates nothing, and its messages arrive", () => {
    const s = services();
    const form = new FormVM<number>({ initial: 0, persister: () => Promise.resolve(), hub: s.hub });
    const seen: IMessage[] = [];
    whenPropertyChanged(s.hub, form, "model").subscribe((message) => seen.push(message));

    form.setModel(1);
    expect(seen).toHaveLength(1);
    const double = { hub: s.hub, name: "double" } as unknown as IComponentVM;
    expect(() => subscribeValue(double, (vm) => vm.name, () => undefined)).not.toThrow();
  });

  it.each<[string, unknown]>([
    ["a string", "legacy"],
    ["a number", 5],
    ["null", null],
    ["undefined", undefined],
  ])("R4.2 f a sender that is no object activates nothing, and its messages arrive: %s", (_, value) => {
    const s = services();
    const sender = value as object;
    const seen: unknown[] = [];
    const fail = (error: unknown): void => void seen.push(error);
    whenPropertyChanged(s.hub, sender, "size").subscribe({ next: (message) => seen.push(message.propertyName), error: fail });
    whenPropertyChanged(s.hub, sender, ["size"]).subscribe({ next: (message) => seen.push(message.propertyName), error: fail });
    // This helper reads the property of the sender, which null and undefined do not have.
    const readable = value !== null && value !== undefined;
    if (readable) {
      propertyValueChangedMessagesFor(s.hub, sender, "toString" as never)
        .subscribe({ next: (read) => seen.push(typeof read), error: fail });
    }

    s.hub.send(PropertyChangedMessage.create(sender, "legacy", "size"));
    if (readable) s.hub.send(PropertyChangedMessage.create(sender, "legacy", "toString"));
    expect(seen).toEqual(["size", "size", ...(readable ? ["function"] : [])]);
  });

  it("R4.2 f a subscription inside an evaluation frame activates, as trigger (b) does", () => {
    const s = services();
    const settings = new Settings(s);
    const reader = watch(s, () => {
      whenPropertyChanged(s.hub, settings, "unitLabel").subscribe().unsubscribe();
      return 1;
    });

    expect(reader.vm.value).toBe(1);
    expect(isActivated(settings)).toBe(true);
  });

  it("R15.2 OR1b an observer of a resource's state through whenPropertyChanged reads the owner's computed over it fresh", async () => {
    const s = services();
    const resolvers: ((value: string) => void)[] = [];
    const query = new AsyncResourceVM<string>({
      ...base(s, "query"),
      loader: () =>
        new Promise<string>((resolve) => {
          resolvers.push(resolve);
        }),
    });
    const seen: string[] = [];
    class Item extends ComponentVM {
      constructor() {
        super(base(s, "item"));
        computed(this, "statusText");
      }
      get statusText(): string {
        return query.state.status;
      }
    }
    const item = new Item();
    whenPropertyChanged(s.hub, query, "state").subscribe(() => {
      seen.push(`state=${query.state.status} statusText=${item.statusText}`);
    });

    item.construct();
    const load = query.load();
    resolvers[0]?.("data");
    await load;
    await tick();
    expect(seen).toEqual(["state=Loading statusText=Loading", "state=Ready statusText=Ready"]);
  });
});

describe("the recorder (R4.5)", () => {
  it("R4.5 recordPropertyChanges activates the view-model of filter.sender when it subscribes, and nothing without a sender", () => {
    const s = services();
    const settings = new Settings(s);
    recordPropertyChanges(s.hub);
    recordPropertyChanges(s.hub, { propertyName: "unitLabel" });
    expect(isActivated(settings)).toBe(false);

    const recorder = recordPropertyChanges(s.hub, { sender: settings });
    expect(isActivated(settings)).toBe(true);
    settings.unit = "ms";
    expect(recorder.propertyNames).toEqual(["unit", "unitLabel"]);
  });

  it("R4.5 a sender that is no object records as before", () => {
    const hub = new MessageHub();
    expect(() => recordPropertyChanges<unknown>(hub, { sender: "name" })).not.toThrow();
    expect(() => recordPropertyChanges<unknown>(hub, { sender: null })).not.toThrow();
  });
});
