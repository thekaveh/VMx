#!/usr/bin/env node
// VMx TypeScript benchmark harness. Method and report format:
// docs/content/performance-methodology.md. Run after building the core:
//   npm --prefix langs/typescript run build
//   node --expose-gc benchmarks/typescript/run.mjs --out report.json
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const DIST = path.join(ROOT, "langs/typescript/dist");
const core = await import(pathToFileURL(path.join(DIST, "index.js")).href);
const devtools = await import(pathToFileURL(path.join(DIST, "devtools.js")).href);
const { ComponentVMOf, MessageHub, NullDispatcher, ObservableList, PropertyChangedMessage } = core;

function parseArgs(argv) {
  const options = { out: null, rounds: 9, warmup: 2, quick: false, seed: 1, only: null };
  for (let index = 0; index < argv.length; index += 1) {
    const flag = argv[index];
    const value = () => argv[++index];
    if (flag === "--out") options.out = value();
    else if (flag === "--rounds") options.rounds = Number(value());
    else if (flag === "--warmup") options.warmup = Number(value());
    else if (flag === "--seed") options.seed = Number(value());
    else if (flag === "--only") options.only = value();
    else if (flag === "--quick") options.quick = true;
    else throw new Error(`unknown argument ${flag}`);
  }
  if (options.quick) Object.assign(options, { rounds: 3, warmup: 1 });
  return options;
}

const options = parseArgs(process.argv.slice(2));
const scale = options.quick ? 0.05 : 1;
const size = (count) => Math.max(1, Math.round(count * scale));

// VMX_BENCH_SLOWDOWN="case-id=iterations" adds a fixed spin per operation to
// one case, to show that the comparison flags a known regression. Case ids
// contain "=" themselves, so the count follows the last one.
const slowdown = new Map(
  (process.env.VMX_BENCH_SLOWDOWN ?? "")
    .split(",")
    .filter(Boolean)
    .map((entry) => {
      const split = entry.lastIndexOf("=");
      const iterations = Number(entry.slice(split + 1));
      if (split <= 0 || !Number.isInteger(iterations) || iterations < 0) {
        throw new Error(`VMX_BENCH_SLOWDOWN entry ${entry} is not case-id=iterations`);
      }
      return [entry.slice(0, split), iterations];
    }),
);
let sink = 0;
function spinner(id) {
  const iterations = slowdown.get(id) ?? 0;
  if (iterations === 0) return () => {};
  return () => {
    for (let index = 0; index < iterations; index += 1) sink = (sink + index) % 1_000_003;
  };
}

function lcg(seed) {
  let state = seed >>> 0;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state;
  };
}

const sender = { name: "bench" };
const message = PropertyChangedMessage.create(sender, "bench", "value");

function subscribe(hub, count, onNext = () => {}) {
  return Array.from({ length: count }, () => hub.messages.subscribe({ next: onNext }));
}

function sendCase(subscribers, messages) {
  const id = `hub.send/subscribers=${subscribers}`;
  return {
    id,
    params: { subscribers, messages },
    ops: messages,
    setup() {
      const hub = new MessageHub();
      return { hub, subscriptions: subscribe(hub, subscribers), spin: spinner(id) };
    },
    run({ hub, spin }) {
      for (let index = 0; index < messages; index += 1) {
        hub.send(message);
        spin();
      }
    },
    teardown({ hub, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      hub.dispose();
    },
  };
}

function observerCase(mode, messages) {
  const id = `hub.observer/${mode}`;
  return {
    id,
    params: { mode, messages },
    ops: messages,
    setup() {
      const hub = new MessageHub();
      let connection = null;
      if (mode === "disconnected") connection = devtools.connectReduxDevtools(hub, { extension: null });
      if (mode === "active") connection = devtools.observeHub(hub, () => {});
      return { hub, connection, spin: spinner(id) };
    },
    run({ hub, spin }) {
      for (let index = 0; index < messages; index += 1) {
        hub.send(message);
        spin();
      }
    },
    teardown({ hub, connection }) {
      connection?.dispose();
      hub.dispose();
    },
  };
}

function batchCase(batchSize, messages) {
  const id = `hub.batch/size=${batchSize}`;
  const batches = Math.max(1, Math.round(messages / batchSize));
  return {
    id,
    params: { batch_size: batchSize, batches, subscribers: 1 },
    ops: batches * batchSize,
    setup() {
      const hub = new MessageHub();
      return { hub, subscriptions: subscribe(hub, 1), spin: spinner(id) };
    },
    run({ hub, spin }) {
      for (let batch = 0; batch < batches; batch += 1) {
        hub.batch(() => {
          for (let index = 0; index < batchSize; index += 1) {
            hub.send(message);
            spin();
          }
        });
      }
    },
    teardown({ hub, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      hub.dispose();
    },
  };
}

function propertyCase(assignments, seed) {
  const id = "property.set";
  return {
    id,
    params: { assignments, subscribers: 1 },
    ops: assignments,
    setup() {
      const hub = new MessageHub();
      const vm = ComponentVMOf.create({
        name: "bench",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        model: 0,
      });
      const next = lcg(seed);
      const values = Array.from({ length: assignments }, (_, index) => index * 2 + (next() % 2) + 1);
      return { hub, vm, values, subscriptions: subscribe(hub, 1), spin: spinner(id) };
    },
    run({ vm, values, spin }) {
      for (const value of values) {
        vm.model = value;
        spin();
      }
    },
    teardown({ hub, vm, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      vm.dispose();
      hub.dispose();
    },
  };
}

function collectionCase(operation, length, totalOps) {
  const id = `collection.${operation}/size=${length}`;
  const repetitions = Math.max(1, Math.round(totalOps / length));
  return {
    id,
    params: { operation, size: length, repetitions },
    ops: repetitions * length,
    setup() {
      return { spin: spinner(id) };
    },
    run({ spin }) {
      for (let repetition = 0; repetition < repetitions; repetition += 1) {
        const list = new ObservableList();
        for (let index = 0; index < length; index += 1) {
          if (operation === "push") list.push(index);
          else list.insert(0, index);
          spin();
        }
      }
    },
    teardown() {},
  };
}

function lifecycleCase(cycles) {
  const id = "lifecycle.construct_dispose";
  return {
    id,
    params: { cycles },
    ops: cycles,
    setup() {
      const hub = new MessageHub();
      return { hub, subscriptions: subscribe(hub, 1), spin: spinner(id) };
    },
    run({ hub, spin }) {
      for (let cycle = 0; cycle < cycles; cycle += 1) {
        const vm = ComponentVMOf.create({
          name: "cycle",
          hub,
          dispatcher: NullDispatcher.INSTANCE,
          model: cycle,
        });
        vm.construct();
        vm.dispose();
        spin();
      }
    },
    teardown({ hub, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      hub.dispose();
    },
  };
}

// A HierarchicalVM whose children come from a factory. The class is a plain
// subclass, because HierarchicalVM is abstract in the TypeScript source only.
class ChainNode extends core.HierarchicalVM {}

// One full walk of a materialized chain of `levels` nodes (spec/13 §2). The
// chain is built and walked once, before the first sample, and reused: a walk
// does not change the tree. `ops` is 1, so the median is the time of one full
// walk.
function treeWalkChainCase(levels) {
  const id = `tree.walk-chain/depth=${levels}`;
  let built = null;
  const chainNode = (depth, hub) =>
    new ChainNode({
      model: depth,
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      name: `n${depth}`,
      childrenFactory: () => (depth + 1 === levels ? [] : [chainNode(depth + 1, hub)]),
    });
  return {
    id,
    params: { levels },
    ops: 1,
    setup() {
      if (built === null) {
        built = chainNode(0, new MessageHub());
        let count = 0;
        for (const _node of core.walk(built)) count += 1;
        if (count !== levels) throw new Error(`the chain does not have ${levels} levels`);
      }
      return { root: built };
    },
    run({ root }) {
      for (const _node of core.walk(root)) {
        // The walk itself is the measured work.
      }
    },
    teardown() {},
  };
}

// The chain is built inside each sample, so the cost of attaching every child is
// measured with the walk and the depth (ADR-0247 D7). The stderr summary reports
// the ratio of the two levels; a linear build gives about 2, a quadratic one
// about 4. The ratio is reported, never gated.
function treeBuildWalkDepthCase(levels) {
  const id = `tree.build-walk-depth/depth=${levels}`;
  return {
    id,
    params: { levels },
    ops: 1,
    setup() {
      return { hub: new MessageHub() };
    },
    run({ hub }) {
      const chainNode = (depth) =>
        new ChainNode({
          model: depth,
          hub,
          dispatcher: NullDispatcher.INSTANCE,
          name: `n${depth}`,
          childrenFactory: () => (depth + 1 === levels ? [] : [chainNode(depth + 1)]),
        });
      const root = chainNode(0);
      let last = root;
      let count = 0;
      for (const node of core.walk(root)) {
        count += 1;
        last = node;
      }
      if (count !== levels || last.depth !== levels - 1) {
        throw new Error(`the chain does not have ${levels} levels`);
      }
    },
    teardown() {},
  };
}

// A burst of model assignments. Each batch assigns a new model to every one of
// 1,000 view-models inside one hub.batch, so the hub publishes when the
// transaction ends. Values come from a running counter, so each assignment
// changes the model. Setup builds the view-models outside the timer.
function viewModelBatchCase(subscribers, batches) {
  const viewModels = 1_000;
  const id = `vm.batch_set/subscribers=${subscribers}`;
  return {
    id,
    params: { view_models: viewModels, batches, subscribers },
    ops: viewModels * batches,
    setup() {
      const hub = new MessageHub();
      const vms = Array.from({ length: viewModels }, (_, index) =>
        ComponentVMOf.create({
          name: `vm${index}`,
          hub,
          dispatcher: NullDispatcher.INSTANCE,
          model: 0,
        }),
      );
      return { hub, vms, subscriptions: subscribe(hub, subscribers), spin: spinner(id) };
    },
    run({ hub, vms, spin }) {
      for (let batch = 0; batch < batches; batch += 1) {
        hub.batch(() => {
          for (let index = 0; index < viewModels; index += 1) {
            vms[index].model = batch * viewModels + index + 1;
            spin();
          }
        });
      }
    },
    teardown({ hub, vms, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      vms.forEach((vm) => vm.dispose());
      hub.dispose();
    },
  };
}

// The hierarchy cases use `chains` chains of `depth` nodes each, so node key k
// has key k - 1 as its parent, except the first key of each chain, whose parent
// is null: a direct child of the root (the root's model is -1).
function chainParentKey(key, depth) {
  return key % depth === 0 ? null : key - 1;
}

// Builds `nodes` lazy HierarchicalVM nodes beneath a root, linking each to its
// parent with addChild. Then it constructs every node in build order and
// disposes every node in reverse. Construct on a lazy node builds no child and
// dispose does not cascade (spec/18 section 3), so each node costs its own work.
// The root is built, constructed and disposed too; ops counts the nodes beneath it.
function hierarchicalBuildCase(nodes, chains) {
  const depth = nodes / chains;
  const id = `hierarchical.build/nodes=${nodes}`;
  return {
    id,
    params: { nodes, chains, depth },
    ops: nodes,
    setup() {
      return { hub: new MessageHub(), spin: spinner(id) };
    },
    run({ hub, spin }) {
      const make = (model, name) =>
        new ChainNode({
          model,
          hub,
          dispatcher: NullDispatcher.INSTANCE,
          name,
          childrenFactory: () => [],
        });
      const root = make(-1, "root");
      const built = [root];
      for (let key = 0; key < nodes; key += 1) {
        const parentKey = chainParentKey(key, depth);
        const parent = parentKey === null ? root : built[parentKey + 1];
        const child = make(key, `n${key}`);
        parent.addChild(child);
        built.push(child);
        spin();
      }
      built.forEach((node) => node.construct());
      for (let index = built.length - 1; index >= 0; index -= 1) built[index].dispose();
    },
    teardown({ hub }) {
      hub.dispose();
    },
  };
}

// One batch attach (spec/18 section 6) of `nodes` detached nodes beneath a root.
// "parents_first" lists each parent before its children; "children_first"
// reverses that list. Setup builds the nodes, and the timed run is one attachMany.
function hierarchicalAttachManyCase(order, nodes, chains) {
  const depth = nodes / chains;
  const id = `hierarchical.attach_many/order=${order}`;
  return {
    id,
    params: { nodes, chains, depth, order },
    ops: nodes,
    setup() {
      const hub = new MessageHub();
      const root = new ChainNode({
        model: -1,
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        name: "root",
        childrenFactory: () => [],
      });
      const detached = Array.from(
        { length: nodes },
        (_, key) =>
          new ChainNode({
            model: key,
            hub,
            dispatcher: NullDispatcher.INSTANCE,
            name: `n${key}`,
            childrenFactory: () => [],
          }),
      );
      const items = order === "parents_first" ? detached : [...detached].reverse();
      return { hub, root, detached, items, spin: spinner(id) };
    },
    run({ root, items, spin }) {
      const result = root.attachMany(items, {
        keyOf: (node) => node.model,
        parentKeyOf: (node) => chainParentKey(node.model, depth),
      });
      if (result.added.length !== nodes || result.rejections.length !== 0) {
        throw new Error(`the batch attach did not attach ${nodes} nodes cleanly`);
      }
      for (let index = 0; index < nodes; index += 1) spin();
    },
    teardown({ hub, root, detached }) {
      detached.forEach((node) => node.dispose());
      root.dispose();
      hub.dispose();
    },
  };
}

const allCases = [
  sendCase(0, size(150_000)),
  sendCase(1, size(150_000)),
  sendCase(100, size(15_000)),
  observerCase("plain", size(150_000)),
  observerCase("disconnected", size(150_000)),
  observerCase("active", size(150_000)),
  batchCase(100, size(100_000)),
  batchCase(1000, size(100_000)),
  propertyCase(size(100_000), options.seed),
  collectionCase("push", 1_000, size(100_000)),
  collectionCase("push", 10_000, size(100_000)),
  collectionCase("push", 100_000, size(100_000)),
  collectionCase("insert0", 1_000, size(20_000)),
  collectionCase("insert0", 10_000, size(20_000)),
  lifecycleCase(size(20_000)),
  treeWalkChainCase(5_000),
  treeWalkChainCase(10_000),
  treeBuildWalkDepthCase(5_000),
  treeBuildWalkDepthCase(10_000),
  viewModelBatchCase(1, size(10)),
  viewModelBatchCase(100, size(10)),
  hierarchicalBuildCase(10_000, 100),
  hierarchicalAttachManyCase("parents_first", 10_000, 100),
  hierarchicalAttachManyCase("children_first", 10_000, 100),
];
const unknownSlowdown = [...slowdown.keys()].filter(
  (id) => !allCases.some((entry) => entry.id === id),
);
if (unknownSlowdown.length > 0) {
  throw new Error(`VMX_BENCH_SLOWDOWN names unknown cases: ${unknownSlowdown.join(", ")}`);
}
const cases = allCases.filter(
  (entry) => options.only === null || entry.id.startsWith(options.only),
);

function collectGarbage() {
  if (typeof globalThis.gc === "function") globalThis.gc();
}

function measure(entry) {
  const state = entry.setup();
  collectGarbage();
  const start = performance.now();
  entry.run(state);
  const elapsed = performance.now() - start;
  entry.teardown(state);
  return (elapsed * 1e6) / entry.ops;
}

function stats(samples) {
  const sorted = [...samples].sort((left, right) => left - right);
  const middle = (values) => {
    const half = Math.floor(values.length / 2);
    return values.length % 2 ? values[half] : (values[half - 1] + values[half]) / 2;
  };
  const median = middle(sorted);
  const mad = middle(sorted.map((value) => Math.abs(value - median)).sort((left, right) => left - right));
  return {
    median,
    mad,
    rel_mad: median === 0 ? 0 : mad / median,
    min: sorted[0],
    max: sorted[sorted.length - 1],
  };
}

const samples = new Map(cases.map((entry) => [entry.id, []]));
for (let round = 0; round < options.warmup + options.rounds; round += 1) {
  for (let offset = 0; offset < cases.length; offset += 1) {
    const entry = cases[(round + offset) % cases.length];
    const value = measure(entry);
    if (round >= options.warmup) samples.get(entry.id).push(value);
  }
}

// Bounded memory and queue depth over repeated construct/dispose cycles.
function lifecycleMemoryProbe(batches, cyclesPerBatch) {
  if (typeof globalThis.gc !== "function") {
    return { skipped: "run node with --expose-gc to measure retained memory" };
  }
  const hub = new MessageHub();
  let delivered = 0;
  const subscription = hub.messages.subscribe({ next: () => { delivered += 1; } });
  const heap = [];
  let maxQueueDepth = 0;
  collectGarbage();
  heap.push(process.memoryUsage().heapUsed);
  for (let batch = 0; batch < batches; batch += 1) {
    for (let cycle = 0; cycle < cyclesPerBatch; cycle += 1) {
      const vm = ComponentVMOf.create({ name: "probe", hub, dispatcher: NullDispatcher.INSTANCE, model: cycle });
      vm.construct();
      vm.dispose();
    }
    const before = delivered;
    hub.send(message);
    maxQueueDepth = Math.max(maxQueueDepth, 1 - (delivered - before));
    collectGarbage();
    heap.push(process.memoryUsage().heapUsed);
  }
  subscription.unsubscribe();
  hub.dispose();
  // The first batch is warm-up (JIT and runtime caches); growth is measured
  // across the remaining batches, where a per-cycle leak would accumulate.
  const growth = heap[heap.length - 1] - heap[1];
  const limit = 4 * 1024 * 1024;
  return {
    cycles: batches * cyclesPerBatch,
    warmup_batches: 1,
    retained_bytes_samples: heap,
    retained_growth_bytes: growth,
    retained_growth_limit_bytes: limit,
    bounded: growth < limit && maxQueueDepth === 0,
    max_queue_depth: maxQueueDepth,
  };
}

// Heap retained per live view-model: the instances are held at once, and the heap is read after a collection on
// each side of their creation.
const COMPONENT_RETAINED_INSTANCES = 10_000;
function componentRetainedProbe() {
  if (typeof globalThis.gc !== "function") {
    return { skipped: "run node with --expose-gc to measure retained memory" };
  }
  const hub = new MessageHub();
  collectGarbage();
  const before = process.memoryUsage().heapUsed;
  const live = [];
  for (let index = 0; index < COMPONENT_RETAINED_INSTANCES; index += 1) {
    live.push(ComponentVMOf.create({ name: "probe", hub, dispatcher: NullDispatcher.INSTANCE, model: index }));
  }
  collectGarbage();
  const retained = process.memoryUsage().heapUsed - before;
  // `live` is read here, so the instances stay reachable until the second collection has run.
  const held = live.length;
  for (const vm of live) vm.dispose();
  live.length = 0;
  hub.dispose();
  return {
    instances: held,
    retained_bytes: retained,
    retained_bytes_per_instance: retained / held,
  };
}

function git(...args) {
  try {
    return execFileSync("git", args, { cwd: ROOT, encoding: "utf8" }).trim();
  } catch {
    return null;
  }
}

const cpus = os.cpus();
const report = {
  schema: "vmx-bench/1",
  flavor: "typescript",
  timestamp: new Date().toISOString(),
  commit: git("rev-parse", "HEAD"),
  dirty: (git("status", "--porcelain") ?? "") !== "",
  package_version: JSON.parse(readFileSync(path.join(ROOT, "langs/typescript/package.json"), "utf8")).version,
  runtime: { name: "node", version: process.version, v8: process.versions.v8 },
  hardware: {
    cpu_model: cpus[0]?.model ?? "unknown",
    logical_cores: cpus.length,
    arch: os.arch(),
    platform: os.platform(),
    os_release: os.release(),
    total_memory_bytes: os.totalmem(),
  },
  workload: {
    seed: options.seed,
    warmup_rounds: options.warmup,
    measured_rounds: options.rounds,
    order: "rotated: round r starts at case r mod n",
    quick: options.quick,
    gc_between_cases: typeof globalThis.gc === "function",
    slowdown: Object.fromEntries(slowdown),
  },
  cases: cases.map((entry) => ({
    id: entry.id,
    unit: "ns/op",
    params: entry.params,
    ops: entry.ops,
    ...stats(samples.get(entry.id)),
    samples: samples.get(entry.id),
  })),
  probes: {
    "lifecycle.memory": options.only === null
      ? lifecycleMemoryProbe(6, options.quick ? 1_000 : 20_000)
      : { skipped: "--only" },
    "component.retained": options.only === null ? componentRetainedProbe() : { skipped: "--only" },
  },
};

const text = `${JSON.stringify(report, null, 2)}\n`;
if (options.out) writeFileSync(options.out, text);
else process.stdout.write(text);
for (const entry of report.cases) {
  process.stderr.write(
    `${entry.id.padEnd(36)} ${entry.median.toFixed(1).padStart(10)} ns/op  ±${(entry.rel_mad * 100).toFixed(1)}%\n`,
  );
}
const linearity = report.cases
  .filter((entry) => entry.id.startsWith("tree.build-walk-depth/"))
  .sort((left, right) => left.params.levels - right.params.levels);
if (linearity.length === 2) {
  const [small, large] = linearity;
  process.stderr.write(
    `${large.id} / ${small.id} median ratio ${(large.median / small.median).toFixed(2)} (linear is about 2)\n`,
  );
}
const probe = report.probes["lifecycle.memory"];
if (probe.bounded === false) {
  process.stderr.write("lifecycle.memory probe exceeded its bound\n");
  process.exitCode = 1;
}
if (sink < 0) process.stderr.write("");
