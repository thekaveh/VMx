/**
 * Class names of the built package. The name of a class is public: it is the default sender name of a collection's hub
 * messages (spec/21-collections.md) and the default name of a `HierarchicalVM`, whose messages carry it too.
 *
 * esbuild renames a class whose body refers to it (`var _FormVM = class _FormVM`), so only the built files show the
 * names that consumers see; the source tree always has the right ones. A library class refers to itself through the
 * alias `Self` instead (`src/reactive/library.ts`). The Vitest global setup builds the package before workers start.
 */
import { createRequire } from "node:module";
import { describe, expect, it } from "vitest";

const require = createRequire(import.meta.url);
const ROOT = "@thekaveh/vmx";
const NOTIFICATIONS = "@thekaveh/vmx/notifications";

type Root = typeof import("../../src/index.js");

const FORMATS: readonly (readonly [format: string, load: (entry: string) => Promise<unknown>])[] = [
  ["ESM", (entry) => import(entry)],
  ["CommonJS", (entry) => Promise.resolve(require(entry) as unknown)],
];

/** The classes that the bundler already renamed in the published 3.x builds. Remove a name here when its class keeps it. */
const RENAMED = [
  "AggregateChangeStream",
  "AggregateVM1Builder",
  "AggregateVM2Builder",
  "AggregateVM3Builder",
  "AggregateVM4Builder",
  "AggregateVM5Builder",
  "AggregateVM6Builder",
  "AsyncRelayCommandBuilder",
  "CollectionChangedMessage",
  "ComponentVMBase",
  "ComponentVMBuilder",
  "ComponentVMOfBuilder",
  "CompositeVMBuilder",
  "CompositeVMOfBuilder",
  "ConstructionStatusChangedMessage",
  "DerivedProperty",
  "FormVMBuilder",
  "GroupVMBuilder",
  "HierarchicalVMBuilder",
  "NullDialogService",
  "NullDispatcher",
  "NullLocalizer",
  "NullMessageHub",
  "NullNotificationHub",
  "PropertyChangedMessage",
  "ReadonlyComponentVMOfBuilder",
  "RelayCommandBuilder",
  "RelayCommandOfBuilder",
  "RxDispatcher",
];

function isClass(value: unknown): value is { readonly name: string } {
  return typeof value === "function" && /^class\b/.test(Function.prototype.toString.call(value));
}

describe.each(FORMATS)("class names in the built package: %s", (_, load) => {
  /** The sender names of the hub messages that `run` causes. */
  function senderNames(root: Root, run: (hub: InstanceType<Root["MessageHub"]>) => void): string[] {
    const hub = new root.MessageHub();
    const names: string[] = [];
    hub.messages.subscribe((message) => names.push(message.senderName));
    run(hub);
    return names;
  }

  it("each exported class has the name that it is exported under", async () => {
    const exported = [...Object.entries((await load(ROOT)) as object), ...Object.entries((await load(NOTIFICATIONS)) as object)];
    const classes = exported.filter((entry): entry is [string, { readonly name: string }] => isClass(entry[1]));

    expect(classes.length).toBeGreaterThan(RENAMED.length);
    expect(classes.filter(([name, type]) => type.name !== name).map(([name]) => name).sort()).toEqual(RENAMED);
  });

  it("spec 21: the messages of a collection carry its exported type name by default", async () => {
    const root = (await load(ROOT)) as Root;
    const list = senderNames(root, (hub) => {
      const items = new root.ServicedObservableCollection<string>(hub);
      items.push("a");
      items.push("b");
      items.replace(0, "c");
      items.move(0, 1);
      items.pop();
      items.clear();
    });
    const keyed = senderNames(root, (hub) => {
      const items = new root.KeyedServicedObservableCollection<string, string>({ keyOf: (item) => item, hub });
      items.push("a");
      items.upsert("b");
      items.replace(0, "c");
      items.move(0, 1);
      items.delete("b");
      items.clear();
    });
    const dictionary = senderNames(root, (hub) => {
      const entries = new root.ObservableDictionary<string, string, number>(hub);
      entries.add("a", "b", 1);
      entries.set("a", "b", 2);
      entries.delete("a", "b");
      entries.add("a", "b", 1);
      entries.clear();
    });

    expect(list).toEqual(Array(6).fill("ServicedObservableCollection"));
    expect(keyed).toEqual(Array(6).fill("KeyedServicedObservableCollection"));
    expect(dictionary).toEqual(Array(5).fill("ObservableDictionary"));
  });

  it("the messages of a form carry its exported type name", async () => {
    const root = (await load(ROOT)) as Root;
    const names = senderNames(root, (hub) => {
      const form = new root.FormVM<number>({ initial: 0, persister: () => Promise.resolve(), hub });
      form.setModel(1);
      form.denyCommand.execute();
    });

    expect(names.length).toBeGreaterThan(1);
    expect(new Set(names)).toEqual(new Set(["FormVM"]));
  });

  it("a hierarchical view-model without a name takes its type name, and its messages carry it", async () => {
    const root = (await load(ROOT)) as Root;
    class Folder extends root.HierarchicalVM<string, Folder> {}
    for (const [type, name] of [[root.HierarchicalVM as unknown as typeof Folder, "HierarchicalVM"], [Folder, "Folder"]] as const) {
      const names = senderNames(root, (hub) => {
        const vm = new type({ model: "m", childrenFactory: () => [], hub, dispatcher: root.RxDispatcher.immediate() });
        expect(vm.name).toBe(name);
        vm.construct();
      });
      expect(names.length).toBeGreaterThan(0);
      expect(new Set(names)).toEqual(new Set([name]));
    }
  });
});
