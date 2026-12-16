#!/usr/bin/env node
// VMx TypeScript benchmark harness. Method and report format:
// docs/content/performance-methodology.md. Run after building the core:
//   npm --prefix langs/typescript run build
//   node --expose-gc benchmarks/typescript/run.mjs --out report.json
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { performance } from "node:perf_hooks";
import { fileURLToPath, pathToFileURL } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const DIST = path.join(ROOT, "langs/typescript/dist");
const core = await import(pathToFileURL(path.join(DIST, "index.js")).href);
const devtools = await import(pathToFileURL(path.join(DIST, "devtools.js")).href);
const {
  ComponentVMOf,
  CompositeVM,
  MessageHub,
  NullDispatcher,
  ObservableList,
  PropertyChangedMessage,
  fromOne,
  fromTwo,
  whenPropertyChanged,
} = core;
// The rxjs copy that dist/ loads, so the diamond's source is the same library.
const { BehaviorSubject, startWith } = createRequire(path.join(ROOT, "langs/typescript/package.json"))("rxjs");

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

// hub.filtered: one sender-scoped helper subscription per sender, on one hub. Each
// send is a property change of one fixed sender, so the sender-keyed route hands
// it to that sender's subscriber alone. Setup and teardown stay outside the timer.
function senderFilteredCase(senders, messages) {
  const id = `hub.filtered/senders=${senders}`;
  const target = 7;
  return {
    id,
    params: { senders, messages },
    ops: messages,
    setup() {
      const hub = new MessageHub();
      const keys = Array.from({ length: senders }, (_, index) => ({ name: `sender-${index}` }));
      const subscriptions = keys.map((key) => whenPropertyChanged(hub, key, "value").subscribe(() => {}));
      const message = PropertyChangedMessage.create(keys[target], "bench", "value");
      return { hub, message, subscriptions, spin: spinner(id) };
    },
    run({ hub, message, spin }) {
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

// With `idleComponents`, setup also creates that many view-models on the same
// hub, never constructed, so the case shows what idle view-models cost a send.
function propertyCase(assignments, seed, idleComponents = 0) {
  const id = idleComponents === 0 ? "property.set" : `property.set/idle_components=${idleComponents}`;
  return {
    id,
    params: {
      assignments,
      subscribers: 1,
      ...(idleComponents === 0 ? {} : { idle_components: idleComponents }),
    },
    ops: assignments,
    setup() {
      const hub = new MessageHub();
      const vm = ComponentVMOf.create({
        name: "bench",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        model: 0,
      });
      const idle = Array.from({ length: idleComponents }, (_, index) =>
        ComponentVMOf.create({
          name: `idle${index}`,
          hub,
          dispatcher: NullDispatcher.INSTANCE,
          model: 0,
        }),
      );
      const next = lcg(seed);
      const values = Array.from({ length: assignments }, (_, index) => index * 2 + (next() % 2) + 1);
      return { hub, vm, idle, values, subscriptions: subscribe(hub, 1), spin: spinner(id) };
    },
    run({ vm, values, spin }) {
      for (const value of values) {
        vm.model = value;
        spin();
      }
    },
    teardown({ hub, vm, idle, subscriptions }) {
      subscriptions.forEach((subscription) => subscription.unsubscribe());
      vm.dispose();
      idle.forEach((entry) => entry.dispose());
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

// A constructed composite "army" on a hub with one subscriber, and `children`
// constructed view-models with model i, each on its own hub. The composite
// cases time adding them in order, or making a seeded pick current.
function compositeSetup(children, withMembers) {
  const hub = new MessageHub();
  const subscriptions = subscribe(hub, 1);
  const army = CompositeVM.create({
    name: "army",
    hub,
    dispatcher: NullDispatcher.INSTANCE,
    children: () => [],
  });
  army.construct();
  const hubs = Array.from({ length: children }, () => new MessageHub());
  const members = hubs.map((childHub, index) => {
    const child = ComponentVMOf.create({
      name: `child${index}`,
      hub: childHub,
      dispatcher: NullDispatcher.INSTANCE,
      model: index,
    });
    child.construct();
    return child;
  });
  if (withMembers) members.forEach((child) => army.add(child));
  return { hub, subscriptions, army, hubs, members };
}

function compositeTeardown({ hub, subscriptions, army, hubs, members }) {
  army.dispose();
  members.forEach((child) => child.dispose());
  hubs.forEach((childHub) => childHub.dispose());
  subscriptions.forEach((subscription) => subscription.unsubscribe());
  hub.dispose();
}

function compositeAddCase(children) {
  const id = `composite.add/children=${children}`;
  return {
    id,
    params: { children, subscribers: 1 },
    ops: children,
    setup() {
      return { ...compositeSetup(children, false), spin: spinner(id) };
    },
    run({ army, members, spin }) {
      for (const child of members) {
        army.add(child);
        spin();
      }
    },
    teardown: compositeTeardown,
  };
}

function compositeSetCurrentCase(children, selections, seed) {
  const id = `composite.set_current/children=${children}`;
  return {
    id,
    params: { children, selections, subscribers: 1 },
    ops: selections,
    setup() {
      const state = compositeSetup(children, true);
      const next = lcg(seed);
      const picks = Array.from({ length: selections }, () => state.members[next() % children]);
      return { ...state, picks, spin: spinner(id) };
    },
    run({ army, picks, spin }) {
      for (const pick of picks) {
        army.current = pick;
        spin();
      }
    },
    teardown: compositeTeardown,
  };
}

// A diamond: B and C derive from A, and D from B and C. Each write to A
// reaches D through both B and C.
function diamond(combine = (b, c) => b + c) {
  const a = new BehaviorSubject(0);
  const b = fromOne(a, (x) => x * 2);
  const c = fromOne(a, (x) => x + 1);
  const d = fromTwo(
    b.valueChanged.pipe(startWith(b.value)),
    c.valueChanged.pipe(startWith(c.value)),
    combine,
  );
  return { a, b, c, d };
}

function disposeDiamond({ b, c, d }) {
  d.dispose();
  b.dispose();
  c.dispose();
}

function derivedDiamondCase(updates) {
  const id = "derived.diamond";
  return {
    id,
    params: { updates },
    ops: updates,
    setup() {
      return { ...diamond(), spin: spinner(id) };
    },
    run({ a, spin }) {
      for (let value = 1; value <= updates; value += 1) {
        a.next(value);
        spin();
      }
    },
    teardown: disposeDiamond,
  };
}

// How often D is evaluated per write to A: 1 when the diamond is glitch-free.
function diamondEvaluationsPerUpdate(updates) {
  let evaluations = 0;
  const graph = diamond((b, c) => {
    evaluations += 1;
    return b + c;
  });
  evaluations = 0;
  for (let value = 1; value <= updates; value += 1) graph.a.next(value);
  const perUpdate = evaluations / updates;
  disposeDiamond(graph);
  return perUpdate;
}

// The RTS world. Rows are frozen in spirit: a changed row is a new object and
// an unchanged row keeps its identity, because ComponentVMOf compares models
// with ===.
const RTS_STRUCTURES = 60;
const RTS_PRODUCING = 10;

function rtsWorld(units) {
  return {
    units: Array.from({ length: units }, (_, index) => ({
      x: (index % 128) * 32,
      y: Math.floor(index / 128) * 32,
      facing: 0,
      hp: 500,
    })),
    structures: Array.from({ length: RTS_STRUCTURES }, (_, index) => ({
      x: index * 64,
      y: 0,
      hp: 1000,
      progress: 0,
    })),
    player: { credits: 5000, power: 100 },
  };
}

function rtsStepUnit(unit, index, tick) {
  const delta = (index + tick) % 2 === 0 ? 1 : -1;
  return {
    x: unit.x + delta,
    y: unit.y - delta,
    facing: (unit.facing + 1) & 31,
    hp: (index + tick) % 10 === 0 ? unit.hp - 1 : unit.hp,
  };
}

function rtsStepStructure(structure) {
  return { x: structure.x, y: structure.y, hp: structure.hp, progress: structure.progress + 1 };
}

function rtsStepPlayer(player) {
  return { credits: player.credits + 7, power: player.power };
}

// One simulation tick: every unit moves and turns, one in ten loses a hit
// point, structures 0 to 9 advance, and the player earns 7 credits.
function rtsStep(world, tick) {
  const { units, structures } = world;
  for (let index = 0; index < units.length; index += 1) {
    units[index] = rtsStepUnit(units[index], index, tick);
  }
  for (let index = 0; index < RTS_PRODUCING; index += 1) {
    structures[index] = rtsStepStructure(structures[index]);
  }
  world.player = rtsStepPlayer(world.player);
}

// The renderer's sprite list: unit rows, structure rows and the credits.
function rtsView(world) {
  return { units: [...world.units], structures: [...world.structures], credits: world.player.credits };
}

// Control without VMx: step, then copy the changed rows into the view buffer.
function rtsPlainCopyCase(units, ticks) {
  const id = `rts.plain_copy/units=${units}`;
  return {
    id,
    params: { units, structures: RTS_STRUCTURES, ticks },
    ops: ticks,
    setup() {
      const world = rtsWorld(units);
      return { world, view: rtsView(world), spin: spinner(id) };
    },
    run({ world, view, spin }) {
      for (let tick = 1; tick <= ticks; tick += 1) {
        rtsStep(world, tick);
        for (let index = 0; index < units; index += 1) view.units[index] = world.units[index];
        for (let index = 0; index < RTS_PRODUCING; index += 1) {
          view.structures[index] = world.structures[index];
        }
        view.credits = world.player.credits;
        spin();
      }
    },
    teardown() {},
  };
}

// One ComponentVMOf per visible row on one hub. A hub subscriber copies each
// changed model into the view buffer; equal rows publish nothing. With every
// row visible this is design (a), with the first rows only design (b).
function rtsViewModelCase(family, units, ticks, visibleUnits, visibleStructures) {
  const id = `rts.${family}/units=${units}`;
  const unitViewModels = Math.min(units, visibleUnits);
  return {
    id,
    params: {
      units,
      structures: RTS_STRUCTURES,
      ticks,
      view_models: unitViewModels + visibleStructures + 1,
    },
    ops: ticks,
    setup() {
      const world = rtsWorld(units);
      const view = rtsView(world);
      const hub = new MessageHub();
      const make = (name, model) =>
        ComponentVMOf.create({ name, hub, dispatcher: NullDispatcher.INSTANCE, model });
      const unitVms = Array.from({ length: unitViewModels }, (_, index) =>
        make(`unit${index}`, world.units[index]),
      );
      const structureVms = Array.from({ length: visibleStructures }, (_, index) =>
        make(`structure${index}`, world.structures[index]),
      );
      const playerVm = make("player", world.player);
      const rows = new Map();
      unitVms.forEach((vm, index) => rows.set(vm, { kind: "unit", index }));
      structureVms.forEach((vm, index) => rows.set(vm, { kind: "structure", index }));
      rows.set(playerVm, { kind: "player", index: 0 });
      const vms = [...unitVms, ...structureVms, playerVm];
      vms.forEach((vm) => vm.construct());
      const subscription = hub.messages.subscribe({
        next: (message) => {
          if (!(message instanceof PropertyChangedMessage) || message.propertyName !== "model") return;
          const row = rows.get(message.sender);
          if (row === undefined) return;
          if (row.kind === "unit") view.units[row.index] = message.sender.model;
          else if (row.kind === "structure") view.structures[row.index] = message.sender.model;
          else view.credits = message.sender.model.credits;
        },
      });
      return { world, hub, unitVms, structureVms, playerVm, vms, subscription, spin: spinner(id) };
    },
    run({ world, unitVms, structureVms, playerVm, spin }) {
      for (let tick = 1; tick <= ticks; tick += 1) {
        rtsStep(world, tick);
        for (let index = 0; index < unitVms.length; index += 1) unitVms[index].model = world.units[index];
        for (let index = 0; index < structureVms.length; index += 1) {
          structureVms[index].model = world.structures[index];
        }
        playerVm.model = world.player;
        spin();
      }
    },
    teardown({ hub, vms, subscription }) {
      subscription.unsubscribe();
      vms.forEach((vm) => vm.dispose());
      hub.dispose();
    },
  };
}

// Design (c): one pass steps the world and records the changed rows in a
// plain change set, one hub message tells the subscriber to apply it, and only
// the credits have a view-model, on its own hub.
function rtsStoreChangeSetCase(units, ticks) {
  const id = `rts.store_change_set/units=${units}`;
  const tickMessage = PropertyChangedMessage.create({ name: "world" }, "world", "tick");
  return {
    id,
    params: { units, structures: RTS_STRUCTURES, ticks },
    ops: ticks,
    setup() {
      const world = rtsWorld(units);
      const view = rtsView(world);
      const changes = { units: [], structures: [] };
      const hub = new MessageHub();
      const subscription = hub.messages.subscribe({
        next: (message) => {
          if (!(message instanceof PropertyChangedMessage) || message.propertyName !== "tick") return;
          for (const [index, row] of changes.units) view.units[index] = row;
          for (const [index, row] of changes.structures) view.structures[index] = row;
        },
      });
      const creditsHub = new MessageHub();
      const credits = ComponentVMOf.create({
        name: "credits",
        hub: creditsHub,
        dispatcher: NullDispatcher.INSTANCE,
        model: world.player,
      });
      credits.construct();
      return { world, changes, hub, subscription, creditsHub, credits, spin: spinner(id) };
    },
    run({ world, changes, hub, credits, spin }) {
      const { units: unitRows, structures } = world;
      for (let tick = 1; tick <= ticks; tick += 1) {
        changes.units.length = 0;
        changes.structures.length = 0;
        for (let index = 0; index < unitRows.length; index += 1) {
          const row = rtsStepUnit(unitRows[index], index, tick);
          unitRows[index] = row;
          changes.units.push([index, row]);
        }
        for (let index = 0; index < RTS_PRODUCING; index += 1) {
          const row = rtsStepStructure(structures[index]);
          structures[index] = row;
          changes.structures.push([index, row]);
        }
        world.player = rtsStepPlayer(world.player);
        hub.send(tickMessage);
        credits.model = world.player;
        spin();
      }
    },
    teardown({ hub, subscription, creditsHub, credits }) {
      subscription.unsubscribe();
      credits.dispose();
      creditsHub.dispose();
      hub.dispose();
    },
  };
}

const allCases = [
  sendCase(0, size(150_000)),
  sendCase(1, size(150_000)),
  sendCase(100, size(15_000)),
  senderFilteredCase(1_000, size(15_000)),
  observerCase("plain", size(150_000)),
  observerCase("disconnected", size(150_000)),
  observerCase("active", size(150_000)),
  batchCase(100, size(100_000)),
  batchCase(1000, size(100_000)),
  propertyCase(size(100_000), options.seed),
  propertyCase(size(100_000), options.seed, 1_000),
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
  compositeAddCase(1_000),
  compositeAddCase(5_000),
  compositeSetCurrentCase(1_000, size(500), options.seed),
  compositeSetCurrentCase(5_000, size(500), options.seed),
  derivedDiamondCase(size(100_000)),
  rtsPlainCopyCase(2_000, size(100)),
  rtsPlainCopyCase(10_000, size(100)),
  rtsViewModelCase("vm_per_entity", 2_000, size(3), 2_000, RTS_STRUCTURES),
  rtsViewModelCase("vm_per_entity", 10_000, size(3), 10_000, RTS_STRUCTURES),
  rtsViewModelCase("visible_vms", 2_000, size(100), 200, 20),
  rtsViewModelCase("visible_vms", 10_000, size(100), 200, 20),
  rtsStoreChangeSetCase(2_000, size(100)),
  rtsStoreChangeSetCase(10_000, size(100)),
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
if (report.cases.some((entry) => entry.id === "derived.diamond")) {
  process.stderr.write(
    `derived.diamond: ${diamondEvaluationsPerUpdate(100).toFixed(2)} evaluations of D per update (glitch-free is 1)\n`,
  );
}
const probe = report.probes["lifecycle.memory"];
if (probe.bounded === false) {
  process.stderr.write("lifecycle.memory probe exceeded its bound\n");
  process.exitCode = 1;
}
if (sink < 0) process.stderr.write("");
