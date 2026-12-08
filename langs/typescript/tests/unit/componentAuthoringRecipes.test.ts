/**
 * Executable form of the authoring recipes in
 * docs/content/primitives/viewmodel-families/component-family.md and the
 * owned-child order in docs/content/primitives/disposal-contract.md. The
 * docs-snippet regions are shown there verbatim, dedented, and
 * `make docs-check` keeps them equal. No conformance ID (recipes; #658).
 * The own-property-trigger, disposed-status and version-pin-smoke regions back
 * docs/content/primitives/patterns-and-anti-patterns.md.
 */
import { Subject, type Subscription } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  ComponentVMOf,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  HierarchicalVM,
  MessageHub,
  RelayCommand,
  RxDispatcher,
  ViewModelType,
  __minSpecVersion__,
  __version__,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

interface Metric {
  value: number;
}

interface MetricApi {
  fetch(signal: AbortSignal): Promise<Metric[]>;
  readonly ticks: Subject<number>;
}

// docs-snippet:start component-authoring
class MetricVM extends ComponentVMBase {
  readonly #api: MetricApi;
  readonly resource: AsyncResourceVM<Metric[]>;
  readonly refreshCommand: RelayCommand;
  #tickSubscription: Subscription | null = null;

  constructor(api: MetricApi, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "metric", hub, dispatcher });
    this.#api = api;
    // The loader runs after construction, so it can read #private state.
    this.resource = this.own(
      new AsyncResourceVM({
        name: "metric-data",
        hub,
        dispatcher,
        loader: (signal) => this.#api.fetch(signal),
      }),
    );
    // Disposal does not run _onDestruct, so also release the subscription then.
    this.own(() => this.#tickSubscription?.unsubscribe());
    // Owned: disposing MetricVM disposes the command, which is then inert.
    this.refreshCommand = this.own(
      RelayCommand.builder()
        .task(() => void this.resource.load())
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // A per-construct subscription starts on construct and ends on destruct.
  protected override _onConstruct(): void {
    super._onConstruct();
    this.#tickSubscription = this.#api.ticks.subscribe(() => {
      void this.resource.load();
    });
  }

  protected override _onDestruct(): void {
    this.#tickSubscription?.unsubscribe();
    this.#tickSubscription = null;
    super._onDestruct();
  }
}
// docs-snippet:end component-authoring

// docs-snippet:start callback-capture
class ListNodeVM extends HierarchicalVM<string, ListNodeVM> {
  readonly #items: readonly string[];

  constructor(name: string, items: readonly string[]) {
    super({
      model: name,
      name,
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      // Runs on the first read of `children`, after this constructor returns,
      // so it can read #items. No holder is needed.
      childrenFactory: () => this.#items.map((item) => new ListNodeVM(item, [])),
    });
    this.#items = items;
  }

  override get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
// docs-snippet:end callback-capture

// docs-snippet:start model-change
interface SearchIndex {
  search(query: string): void;
}

class QueryVM extends ComponentVMOf<string> {
  readonly #index: SearchIndex;

  constructor(index: SearchIndex, hub: IMessageHub, dispatcher: IDispatcher) {
    super({
      name: "query",
      initialModel: "",
      hub,
      dispatcher,
      // Runs after each accepted assignment, with the new query only. It runs
      // after construction, so it can read #private state.
      onModelChanged: (query) => this.#index.search(query),
    });
    this.#index = index;
  }
}
// docs-snippet:end model-change

// docs-snippet:start own-property-trigger
class SaveVM extends ComponentVMBase {
  #dirty = false;
  readonly saveCommand: RelayCommand;

  constructor(hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "save", hub, dispatcher });
    // The trigger is this VM's own property stream. CanExecute re-checks on each change.
    this.saveCommand = this.own(
      RelayCommand.builder()
        .task(() => this.#markSaved())
        .predicate(() => this.#dirty)
        .triggers(this.propertyChanged)
        .build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  edit(): void {
    this.#dirty = true;
    this._notifyPropertyChanged("dirty");
  }

  #markSaved(): void {
    this.#dirty = false;
    this._notifyPropertyChanged("dirty");
  }
}
// docs-snippet:end own-property-trigger

// docs-snippet:start disposed-status
// Read disposal from the base status. A second dispose() is a no-op, so no flag is needed.
function isLive(vm: ComponentVMBase): boolean {
  return vm.status !== ConstructionStatus.Disposed;
}
// docs-snippet:end disposed-status

// docs-snippet:start upgrade-own
class EditorVM extends ComponentVMBase {
  readonly closeCommand: RelayCommand;
  readonly saveCommand: RelayCommand;

  constructor(hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "editor", hub, dispatcher });
    // Each command is registered where it is created. Disposal releases each
    // registration once, so no _onDispose override is needed.
    this.closeCommand = this.own(
      RelayCommand.builder().task(() => undefined).build(),
    );
    this.saveCommand = this.own(
      RelayCommand.builder().task(() => undefined).build(),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
// docs-snippet:end upgrade-own

function api(): MetricApi & { calls: number } {
  const ticks = new Subject<number>();
  const fake = {
    calls: 0,
    ticks,
    fetch: (_signal: AbortSignal): Promise<Metric[]> => {
      fake.calls += 1;
      return Promise.resolve([{ value: fake.calls }]);
    },
  };
  return fake;
}

const services = () => ({ hub: new MessageHub(), dispatcher: RxDispatcher.immediate() });

function searchIndex(): SearchIndex & { queries: string[] } {
  const queries: string[] = [];
  return {
    queries,
    search: (query) => {
      queries.push(query);
    },
  };
}

describe("component authoring recipes", () => {
  it("lets the loader read #private state after construction", async () => {
    const fake = api();
    const { hub, dispatcher } = services();
    const vm = new MetricVM(fake, hub, dispatcher);

    await vm.resource.load();

    expect(fake.calls).toBe(1);
    expect(vm.resource.state.status).toBe(AsyncResourceStatus.Ready);
  });

  it("subscribes per construct and releases on destruct", () => {
    const fake = api();
    const { hub, dispatcher } = services();
    const vm = new MetricVM(fake, hub, dispatcher);

    vm.construct();
    expect(fake.ticks.observed).toBe(true);
    vm.destruct();
    expect(fake.ticks.observed).toBe(false);
    vm.construct();
    expect(fake.ticks.observed).toBe(true);
    vm.dispose();
  });

  it("releases the per-construct subscription when disposed while constructed", () => {
    const fake = api();
    const { hub, dispatcher } = services();
    const vm = new MetricVM(fake, hub, dispatcher);

    vm.construct();
    expect(fake.ticks.observed).toBe(true);
    vm.dispose();

    expect(fake.ticks.observed).toBe(false);
  });

  it("makes an owned command inert at disposal, while an unowned one stays live", () => {
    const fake = api();
    const { hub, dispatcher } = services();
    const vm = new MetricVM(fake, hub, dispatcher);
    let unownedRuns = 0;
    const unowned = RelayCommand.builder()
      .task(() => (unownedRuns += 1))
      .build();

    vm.dispose();
    vm.refreshCommand.execute();
    unowned.execute();

    expect(vm.refreshCommand.canExecute()).toBe(false);
    expect(fake.calls).toBe(0);
    expect(unownedRuns).toBe(1);
  });

  it("keeps an external trigger subscribed until the command itself is disposed", () => {
    const { hub, dispatcher } = services();
    class HolderVM extends ComponentVMBase {
      readonly command: RelayCommand;

      constructor(trigger: Subject<void>) {
        super({ name: "holder", hub, dispatcher });
        this.command = this.own(
          RelayCommand.builder()
            .task(() => undefined)
            .triggers(trigger)
            .build(),
        );
      }

      get type(): ViewModelType {
        return ViewModelType.Component;
      }
    }
    const ownedTrigger = new Subject<void>();
    const unownedTrigger = new Subject<void>();
    const holder = new HolderVM(ownedTrigger);
    const unowned = RelayCommand.builder()
      .task(() => undefined)
      .triggers(unownedTrigger)
      .triggers(holder.propertyChanged)
      .build();
    let ownerStreamCompleted = false;
    holder.propertyChanged.subscribe({ complete: () => (ownerStreamCompleted = true) });

    holder.dispose();

    expect(ownedTrigger.observed).toBe(false);
    // The owner's propertyChanged completes, so a trigger on it is released,
    expect(ownerStreamCompleted).toBe(true);
    // but the unowned command still holds its external subscription.
    expect(unownedTrigger.observed).toBe(true);
    unowned.dispose();
    expect(unownedTrigger.observed).toBe(false);
  });

  it("disposes an owned child after the parent publishes Disposed", () => {
    const { hub, dispatcher } = services();
    const order: string[] = [];
    hub.messages.subscribe((message) => {
      if (
        message instanceof ConstructionStatusChangedMessage &&
        message.status === ConstructionStatus.Disposed
      ) {
        order.push((message.sender as MetricVM | AsyncResourceVM<Metric[]>).name);
      }
    });
    const vm = new MetricVM(api(), hub, dispatcher);

    vm.dispose();

    expect(order).toEqual(["metric", "metric-data"]);
  });

  it("triggers the save command from its own property stream", () => {
    const { hub, dispatcher } = services();
    const vm = new SaveVM(hub, dispatcher);

    expect(vm.saveCommand.canExecute()).toBe(false);
    vm.edit();
    expect(vm.saveCommand.canExecute()).toBe(true);
    vm.saveCommand.execute();
    expect(vm.saveCommand.canExecute()).toBe(false);
    vm.dispose();
  });

  it("reads disposal from the base status", () => {
    const { hub, dispatcher } = services();
    const vm = new MetricVM(api(), hub, dispatcher);

    expect(isLive(vm)).toBe(true);
    vm.dispose();
    expect(isLive(vm)).toBe(false);
    vm.dispose(); // a second dispose is a no-op (spec 02 §4)
    expect(vm.status).toBe(ConstructionStatus.Disposed);
  });

  it("releases each owned command when the VM is disposed", () => {
    const { hub, dispatcher } = services();
    const vm = new EditorVM(hub, dispatcher);

    vm.dispose();

    expect(vm.closeCommand.canExecute()).toBe(false);
    expect(vm.saveCommand.canExecute()).toBe(false);
  });

  it("the consumer smoke test loads the public surface at the pinned version", () => {
    // docs-snippet:start version-pin-smoke
    expect(__version__).toMatch(/^\d+\.\d+\.\d+$/);
    expect(__minSpecVersion__).toMatch(/^\d+\.\d+\.\d+$/);
    expect(ComponentVMBase).toBeTypeOf("function");
    // docs-snippet:end version-pin-smoke
  });

  it("reserves base member names such as status", () => {
    class PanelVM extends ComponentVMBase {
      // @ts-expect-error -- `status` is a base accessor; name a derived status differently.
      status = "loading";

      get type(): ViewModelType {
        return ViewModelType.Component;
      }
    }

    expect(PanelVM).toBeDefined();
  });
});

describe("callbacks and construction order (component-family §6.2.3.8)", () => {
  it("runs the children factory on the first children read and reads its #private field", () => {
    const node = new ListNodeVM("root", ["a", "b"]);

    const children = node.children;

    expect(children.map((child) => child.model)).toEqual(["a", "b"]);
    expect(node.children).toBe(children);
  });

  it("throws ReferenceError when a modeledHinter passed to super() captures this", () => {
    class HintedVM extends ComponentVMOf<string> {
      readonly prefix = "item-";

      constructor() {
        super({
          name: "hinted",
          initialModel: "a",
          hub: new MessageHub(),
          dispatcher: RxDispatcher.immediate(),
          modeledHinter: (m) => this.prefix + m,
        });
      }
    }

    expect(() => new HintedVM()).toThrow(ReferenceError);
  });
});

describe("model change callback (component-family §6.2.3.10)", () => {
  it("runs onModelChanged once after the model and modeledHint notifications", () => {
    const { hub, dispatcher } = services();
    const events: string[] = [];
    let received: string | undefined;
    const vm = new ComponentVMOf<string>({
      name: "word",
      initialModel: "a",
      modeledHinter: (m) => `length ${m.length}`,
      onModelChanged: (m) => {
        received = m;
        events.push("callback");
      },
      hub,
      dispatcher,
    });
    vm.propertyChanged.subscribe((name) => {
      events.push(name);
    });

    vm.model = "bb";

    expect(events).toEqual(["model", "modeledHint", "callback"]);
    expect(received).toBe("bb");
  });

  it("passes the new model to onModelChanged, which reads #private state", () => {
    const index = searchIndex();
    const { hub, dispatcher } = services();
    const vm = new QueryVM(index, hub, dispatcher);

    vm.model = "cats";

    expect(index.queries).toEqual(["cats"]);
  });

  it("does not run onModelChanged for the initial model", () => {
    const index = searchIndex();
    const { hub, dispatcher } = services();
    const vm = new QueryVM(index, hub, dispatcher);

    expect(vm.model).toBe("");
    expect(index.queries).toEqual([]);
  });

  it("does not run onModelChanged for an equal assignment", () => {
    const index = searchIndex();
    const { hub, dispatcher } = services();
    const vm = new QueryVM(index, hub, dispatcher);

    vm.model = "";

    expect(index.queries).toEqual([]);
  });

  it("does not run onModelChanged for republishModel", () => {
    const index = searchIndex();
    const { hub, dispatcher } = services();
    const vm = new QueryVM(index, hub, dispatcher);

    vm.republishModel();

    expect(index.queries).toEqual([]);
  });

  it("does not run onModelChanged after dispose", () => {
    const index = searchIndex();
    const { hub, dispatcher } = services();
    const vm = new QueryVM(index, hub, dispatcher);
    vm.dispose();

    vm.model = "late";

    expect(vm.model).toBe("");
    expect(index.queries).toEqual([]);
  });
});
