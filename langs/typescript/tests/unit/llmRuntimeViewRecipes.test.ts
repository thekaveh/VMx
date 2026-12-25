// The model runtime view recipes of state-reactive-helpers.md (#1710). No conformance ID.
import { describe, expect, it } from "vitest";
import {
  AsyncResourceRetention,
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  ConstructionStatus,
  DiscriminatorVM,
  ExpandableState,
  MessageHub,
  NullDispatcher,
  ViewModelType,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start attention-slices
/** One slice of the attention tensor: a layer and a head. */
interface SliceKey {
  readonly layer: number;
  readonly head: number;
}

/** A loaded slice. `release` frees its buffer. */
interface AttentionSlice {
  readonly key: SliceKey;
  readonly weights: Float32Array;
  release(): void;
}

interface AttentionApi {
  slice(key: SliceKey, signal: AbortSignal): Promise<AttentionSlice>;
}

/** One resource for the shown slice; the newest key wins. */
class AttentionVM extends ComponentVMBase {
  readonly slice: AsyncResourceVM<AttentionSlice>;
  #key: SliceKey;

  constructor(api: AttentionApi, first: SliceKey, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: "attention", hub, dispatcher });
    this.#key = first;
    this.slice = this.ownMember(
      new AsyncResourceVM<AttentionSlice>({
        name: "attention.slice",
        hub,
        dispatcher,
        // The loader reads the key when the load starts.
        loader: (signal) => api.slice(this.#key, signal),
        // The last slice stays on screen while the next one loads.
        retention: AsyncResourceRetention.RetainPrevious,
        // Each slice the resource drops, stale ones included, is released once.
        cleanupValue: (slice) => slice.release(),
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  show(key: SliceKey): void {
    this.#key = key;
    // Loads from Idle; otherwise a reload supersedes the running load (ADR-0302).
    void this.slice.refresh();
  }
}
// docs-snippet:end attention-slices

// docs-snippet:start lazy-layers
type Stage = "attention" | "mlp" | "residual";

/** One layer's activations for one run, with one array per stage. */
type LayerActivations = Readonly<Record<Stage, Float32Array>>;

interface ActivationsApi {
  layer(run: string, layer: number, signal: AbortSignal): Promise<LayerActivations>;
}

/** A layer row that loads its activations the first time it expands. */
class LayerVM extends ComponentVMBase {
  readonly expansion = this.own(new ExpandableState());
  readonly activations: AsyncResourceVM<LayerActivations>;

  constructor(api: ActivationsApi, run: string, layer: number, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: `layer-${layer}`, hub, dispatcher });
    this.activations = this.ownMember(
      new AsyncResourceVM<LayerActivations>({
        name: `layer-${layer}.activations`,
        hub,
        dispatcher,
        loader: (signal) => api.layer(run, layer, signal),
      }),
    );
    // ensureLoaded() starts nothing in Loading or Ready, so a later expansion
    // loads nothing; after an Error it retries.
    this.own(
      this.expansion.isExpandedChanged.subscribe((expanded) => {
        if (expanded) void this.activations.ensureLoaded();
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}

/** One run: its layers and the stage the view draws. A new run is a new view-model. */
class RunActivationsVM extends ComponentVMBase {
  readonly stage = this.own(new DiscriminatorVM<Stage>("residual"));
  readonly layers: readonly LayerVM[];

  constructor(api: ActivationsApi, run: string, layerCount: number, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name: `run-${run}`, hub, dispatcher });
    this.layers = Array.from({ length: layerCount }, (_, layer) =>
      this.ownMember(new LayerVM(api, run, layer, hub, dispatcher)),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }
}
// docs-snippet:end lazy-layers

/** A fake API whose calls the test settles one by one. */
function deferred<K, T>() {
  const calls: {
    key: K;
    signal: AbortSignal;
    resolve: (value: T) => void;
    reject: (error: Error) => void;
  }[] = [];
  const call = (key: K, signal: AbortSignal) =>
    new Promise<T>((resolve, reject) => calls.push({ key, signal, resolve, reject }));
  return { calls, call };
}

const settle = async (): Promise<void> => {
  for (let i = 0; i < 10; i += 1) await Promise.resolve();
};

describe("model runtime view recipes", () => {
  it("shows only the newest slice and releases every other slice once", async () => {
    const { calls, call } = deferred<SliceKey, AttentionSlice>();
    const released: string[] = [];
    const make = (key: SliceKey): AttentionSlice => ({
      key,
      weights: new Float32Array(4),
      release: () => released.push(`${key.layer}.${key.head}`),
    });
    const vm = new AttentionVM({ slice: call }, { layer: 0, head: 0 }, new MessageHub(), NullDispatcher.INSTANCE);

    vm.show({ layer: 0, head: 0 });
    vm.show({ layer: 0, head: 1 });
    vm.show({ layer: 0, head: 2 }); // A scrub: three keys in a row.
    expect(calls.map((c) => c.key.head)).toEqual([0, 1, 2]);
    expect(calls.map((c) => c.signal.aborted)).toEqual([true, true, false]);
    for (const c of calls) c.resolve(make(c.key));
    await settle();
    expect(vm.slice.state).toMatchObject({ status: AsyncResourceStatus.Ready, value: { key: { head: 2 } } });
    expect(released).toEqual(["0.0", "0.1"]);

    vm.show({ layer: 1, head: 0 });
    expect(vm.slice.state).toMatchObject({ status: AsyncResourceStatus.Loading, value: { key: { head: 2 } } });
    calls[3]!.resolve(make(calls[3]!.key));
    await settle();
    vm.dispose();
    expect(released).toEqual(["0.0", "0.1", "0.2", "1.0"]);
  });

  it("loads a layer on its first expansion only, and the stage needs no load", async () => {
    const { calls, call } = deferred<number, LayerActivations>();
    const api: ActivationsApi = { layer: (_run, layer, signal) => call(layer, signal) };
    const run = new RunActivationsVM(api, "run-7", 12, new MessageHub(), NullDispatcher.INSTANCE);
    const layer3 = run.layers[3]!;

    layer3.expansion.expand();
    expect(layer3.activations.state.status).toBe(AsyncResourceStatus.Loading);
    calls[0]!.resolve({ attention: new Float32Array(1), mlp: new Float32Array(2), residual: new Float32Array(3) });
    await settle();
    layer3.expansion.collapse();
    layer3.expansion.expand();
    run.stage.setActiveKey("mlp");
    expect(calls.map((c) => c.key)).toEqual([3]);
    const state = layer3.activations.state;
    expect(state.status === AsyncResourceStatus.Ready && state.value[run.stage.activeKey].length).toBe(2);
    expect(run.layers.filter((l) => l.activations.state.status === AsyncResourceStatus.Idle)).toHaveLength(11);

    const layer5 = run.layers[5]!;
    layer5.expansion.expand();
    calls[1]!.reject(new Error("offline"));
    await settle();
    expect(layer5.activations.state.status).toBe(AsyncResourceStatus.Error);
    layer5.expansion.collapse();
    layer5.expansion.expand(); // A new expansion retries after an error.
    expect(calls.map((c) => c.key)).toEqual([3, 5, 5]);

    run.dispose();
    expect(calls[2]!.signal.aborted).toBe(true);
    expect(layer3.activations.status).toBe(ConstructionStatus.Disposed);
  });
});
