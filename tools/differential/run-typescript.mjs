#!/usr/bin/env node
// Replay pilot traces on the TypeScript library and write each step's raw outcome.
// Usage: node tools/differential/run-typescript.mjs <traces.json> <out.json>
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const lib = await import(join(here, "../../langs/typescript/dist/index.js"));
const {
  ComponentVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  MessageHub,
  RxDispatcher,
  ServicedObservableCollection,
  StatusTransitionError,
} = lib;

class HookFailure extends Error {}

function errorName(err) {
  if (err instanceof StatusTransitionError) return "StatusTransitionError";
  if (err instanceof HookFailure) return "HookFailure";
  if (err instanceof RangeError) return "RangeError";
  return err?.constructor?.name ?? "Error";
}

function lifecycleTrace(trace) {
  const hub = new MessageHub();
  let pending = null;
  let innerRaw = null;
  let vm = null;
  // One-shot slot: the first hook call of a step takes the pending action.
  const hook = () => {
    const action = pending;
    pending = null;
    if (action === null) return;
    if (action.kind === "throw") throw new HookFailure("hook failure");
    try {
      vm[action.op]();
      innerRaw = "ok";
    } catch (err) {
      innerRaw = errorName(err);
    }
  };
  vm = ComponentVM.builder()
    .name("diff-vm")
    .services(hub, RxDispatcher.immediate())
    .onConstruct(hook)
    .onDestruct(hook)
    .build();
  const seen = [];
  const sub = hub.messages.subscribe((m) => {
    if (m instanceof ConstructionStatusChangedMessage && m.sender === vm) {
      seen.push(ConstructionStatus[m.status]);
    }
  });
  const results = [];
  for (const step of trace.steps) {
    seen.length = 0;
    if ("hook" in step) pending = { kind: "throw" };
    else if ("inner" in step) pending = { kind: "inner", op: step.inner };
    else pending = null;
    innerRaw = null;
    let raw = "ok";
    try {
      vm[step.op]();
    } catch (err) {
      raw = errorName(err);
    }
    pending = null;
    const out = { raw_error: raw, state: ConstructionStatus[vm.status], messages: [...seen] };
    if ("inner" in step) out.raw_inner = innerRaw ?? "not_run";
    results.push(out);
  }
  sub.unsubscribe();
  vm.dispose();
  return { id: trace.id, steps: results };
}

function collectionTrace(trace) {
  const coll = new ServicedObservableCollection();
  const seen = [];
  const sub = coll.collectionChanged.subscribe((m) => {
    seen.push({
      action: m.action,
      index: m.index,
      old_index: m.oldIndex ?? -1,
      new_index: m.newIndex ?? -1,
      old_items: [...m.oldItems],
      new_items: [...m.newItems],
    });
  });
  const results = [];
  for (const step of trace.steps) {
    seen.length = 0;
    let raw = "ok";
    try {
      switch (step.op) {
        case "add":
          coll.push(step.item);
          break;
        case "remove":
          raw = coll.remove(step.item) ? "ok" : "return:false";
          break;
        case "remove_at":
          coll.removeAt(step.index);
          break;
        case "replace":
          coll.replace(step.index, step.item);
          break;
        case "replace_all":
          coll.replaceAll(step.items);
          break;
        case "move":
          coll.move(step.from, step.to);
          break;
        case "clear":
          coll.clear();
          break;
        default:
          throw new Error(`unknown collection op ${step.op}`);
      }
    } catch (err) {
      raw = errorName(err);
    }
    results.push({ raw_error: raw, state: [...coll.toArray()], messages: [...seen] });
  }
  sub.unsubscribe();
  return { id: trace.id, steps: results };
}

const [, , tracesPath, outPath] = process.argv;
const traces = JSON.parse(readFileSync(tracesPath, "utf8"));
const results = traces.traces.map((t) => (t.domain === "lifecycle" ? lifecycleTrace(t) : collectionTrace(t)));
writeFileSync(outPath, JSON.stringify({ flavor: "typescript", results }, null, 1));
