/**
 * The reports of the development diagnostics and their later tasks (phase 8, internal until #2169): the sink, the
 * "once" memory and the diagnostics scheduler (R19.12). The checks are in `checks.ts`, and the switch of each view-model
 * and its override in `diagnostics.ts` (R19.11, R19.13).
 *
 * With the switch of a view-model off, nothing is reported or scheduled for it. A diagnostic changes no value, version,
 * edge or announcement, and its own errors are ignored.
 */
import type { SchedulerLike } from "rxjs";
import { developmentDiagnosticsFor } from "./diagnostics.js";
import { inEvaluation, type NodeOwner, untracked } from "./graph.js";

// ── Reports ──────────────────────────────────────────────────────────────────────────────────────────────────

/** Receives each development report. */
export type ReportSink = (message: string) => void;

const TO_CONSOLE: ReportSink = (message) => {
  console.warn(message);
};

let sink = TO_CONSOLE;
/** The keys of the reports that were made: the kind, the class and the name. */
const reported = new Set<string>();

/** Replaces the sink of the reports (R19.12); `null` restores `console.warn`. */
export function setReactiveReportSink(value: ReportSink | null): void {
  sink = value ?? TO_CONSOLE;
}

/** Forgets which reports were made, so that each can be made again (R19.12). */
export function resetReactiveReports(): void {
  reported.clear();
}

/** The class in the label of `owner`, `<Class>(<name>)`. */
export function classOf(owner: NodeOwner): string {
  return owner.label.slice(0, owner.label.indexOf("("));
}

export function isReported(key: string): boolean {
  return reported.has(key);
}

/**
 * Makes the report `key` about `owner` once in the process, while the switch of `owner` is on (R19.11). A null owner
 * takes the Node default. Inside an evaluation frame a later task calls the sink, so that the sink may write.
 */
export function reportOnce(owner: NodeOwner | null, key: string, message: string): void {
  if (!developmentDiagnosticsFor(owner) || reported.has(key)) return;
  reported.add(key);
  if (!inEvaluation()) {
    send(message);
    return;
  }
  held.push({ owner, message });
  schedule();
}

function send(message: string): void {
  isolated(() => {
    sink(message);
  });
}

/** Runs `fn` untracked and ignores its error. */
function isolated(fn: () => void): void {
  try {
    untracked(fn);
  } catch {
    // R19.12: a failing sink, check or scheduler changes nothing.
  }
}

// ── Later tasks ──────────────────────────────────────────────────────────────────────────────────────────────

let scheduler: SchedulerLike | null = null;
let scheduled = false;

/** A check of the next later task. It holds its target weakly, so it keeps no view-model alive (R17.2). */
interface Check {
  readonly target: WeakRef<object>;
  readonly run: (target: object) => void;
}

/** The checks of the next later task by the index of what each is about. */
const waiting = new Map<number, Check>();
/** The reports that were made inside an evaluation frame. */
const held: { readonly owner: NodeOwner | null; readonly message: string }[] = [];
/** When this many checks wait, those of collected targets are dropped. */
const PRUNE_FLOOR = 64;
let pruneAt = PRUNE_FLOOR;

/**
 * Runs the later tasks as zero-delay actions of `value`, a virtual-time scheduler in a test (R19.12); `null` restores
 * the default, one macrotask. What waits stays for the next task.
 */
export function setReactiveDiagnosticsScheduler(value: SchedulerLike | null): void {
  scheduler = value;
  scheduled = false;
}

/** The number of checks that wait for the later task. */
export function waitingChecksForTests(): number {
  return waiting.size;
}

/**
 * Runs `run` with `target` on the later task. A check of the same `index` that waits already is the same check. The
 * caller reads the switch of the view-model before it calls this, and `run` reads it again.
 */
export function later<T extends object>(index: number, target: T, run: (target: T) => void): void {
  if (waiting.size >= pruneAt) {
    for (const [key, check] of waiting) if (check.target.deref() === undefined) waiting.delete(key);
    pruneAt = Math.max(PRUNE_FLOOR, 2 * waiting.size);
  }
  waiting.set(index, { target: new WeakRef(target), run: run as (target: object) => void });
  schedule();
}

function schedule(): void {
  if (scheduled) return;
  scheduled = true;
  isolated(() => {
    if (scheduler !== null) {
      scheduler.schedule(runWaiting);
      return;
    }
    const timer: unknown = setTimeout(runWaiting, 0);
    // A Node process does not stay alive for a check.
    (timer as { readonly unref?: () => void }).unref?.();
  });
}

function runWaiting(): void {
  scheduled = false;
  // A host scheduler that runs the task inside an evaluation: what waits stays for the next task.
  if (inEvaluation()) return;
  for (const { owner, message } of held.splice(0)) if (developmentDiagnosticsFor(owner)) send(message);
  const checks = [...waiting.values()];
  waiting.clear();
  pruneAt = PRUNE_FLOOR;
  for (const { target, run } of checks) {
    const live = target.deref();
    if (live !== undefined) isolated(() => { run(live); });
  }
}
