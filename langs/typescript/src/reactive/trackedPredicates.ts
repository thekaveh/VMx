/**
 * Tracked command predicates (phase 4, internal until #1580): the frame and the raise node of each command.
 *
 * Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3: R10.2 to R10.10, R6.6 b, R9.2, R15.1 (the
 * "every command" row), R15.2, R16.4 and R16.8; ADR-0235 §2.
 *
 * A command's frame keeps the reads of its predicate and its reason function. It is made at the first evaluation, or
 * by a helper of `helpers.ts`, which names the owner. The raise node is the native node `canExecute` of the command,
 * made at the first `canExecute()` or `blockedReason()` call inside a frame. Both go when the command is disposed.
 *
 * A wrapper command in TypeScript has no subscription to its inner commands: its change stream subscribes to theirs
 * for each subscriber. So a frame that calls a wrapper records the raise nodes of the commands that it wraps too. A
 * command of a type that VMx does not define has no raise node of its own. Its node follows its change stream instead.
 *
 * Tracking runs only while the internal switch is on: `setTrackedPredicatesForTests(true)` installs it into the slot
 * that the command classes read (`commandSwitch.ts`). The switch is off by default; #1580 turns it on.
 */
import { AsyncRelayCommand } from "../commands/asyncRelayCommand.js";
import { RelayCommand, RelayCommandOf } from "../commands/relayCommand.js";
import type { ICommand } from "../commands/types.js";
import { notePredicateFailure } from "./checks.js";
import { type CommandTracking, commandTracking, setCommandTracking } from "./commandSwitch.js";
import { reportStreamFed } from "./diagnostics.js";
import { ReactiveWriteError } from "./errors.js";
import {
  commitDeferredNatives,
  commitNativeNodes,
  forgetFrame,
  Frame,
  inEvaluation,
  isProbing,
  isTracking,
  libraryOperation,
  nextIndex,
  noteProbeRead,
  type NodeOwner,
  type QueueEntry,
  ReactiveNode,
  readSource,
  releaseConsumer,
  runFrame,
  setEvaluationReturned,
  untracked,
} from "./graph.js";
import { nativeTracking } from "./nativeSwitch.js";
import type { VMState } from "./vmState.js";

/** True while tracked predicates are on (proposal §7.1). */
export function isTrackedPredicatesEnabled(): boolean {
  return commandTracking !== null;
}

/** Turns tracked predicates on or off. Off by default; until #1580 only tests turn them on (`tests/setup.ts`). */
export function setTrackedPredicatesForTests(on: boolean): void {
  setCommandTracking(on ? TRACKING : null);
  setEvaluationReturned(on || nativeTracking !== null ? commitDeferredNatives : null);
}

// ── The frame of a predicate (R10.2, R10.3) ──────────────────────────────────────────────────────────────────

class CommandFrame extends Frame {
  readonly frameKind = "command";
  readonly index = nextIndex();

  constructor(
    private readonly label: string,
    /** The view-model that owns a helper's command; its raises are dropped once it published Disposed (R9.2). */
    readonly owner: VMState | null,
    private readonly raise: () => void,
  ) {
    super();
  }

  /** One raise entry, then the set is cleared (R6.6 b, R10.3). */
  affected(): QueueEntry {
    releaseConsumer(this);
    const label: string = (this.owner as NodeOwner | null)?.label ?? this.label;
    return {
      kind: "raise",
      owner: this.owner,
      key: `${label}:command#${String(this.index)}`,
      identity: this,
      run: this.raise,
    };
  }
}

/** The frame of each command that evaluated its predicate; null once the command is disposed (R10.9). */
const frames = new WeakMap<object, CommandFrame | null>();

function makeFrame(command: object, owner: VMState | null, raise?: () => void): CommandFrame {
  const frame = new CommandFrame(
    command.constructor.name,
    owner,
    raise ?? ((): void => (command as RelayCommand).raiseCanExecuteChanged()),
  );
  frames.set(command, frame);
  return frame;
}

/**
 * Makes the frame of `command`, which a helper has just built for the view-model of `owner` (R9.2, R10.1). The graph
 * release of the view-model forgets it (R10.9, R17.1).
 */
export function ownCommandFrame(command: object, owner: VMState): void {
  owner.framesToForget.add(makeFrame(command, owner));
}

/** The commands that VMx library classes built for themselves (R10.10). */
const libraryCommands = new WeakSet();

/** The number of nodes in the dependency set of `command` (R10.2); null when it has no frame. */
export function dependencyCountForTests(command: object): number | null {
  return frames.get(command)?.sources.length ?? null;
}

// ── The raise node (R10.7, R15.1) ────────────────────────────────────────────────────────────────────────────

/** The raise node of each live command that a frame asked. */
const raiseNodes = new WeakMap<object, ReactiveNode>();
/** The commands that each wrapper forwards (R10.8). */
const wrapped = new WeakMap<object, readonly ICommand[]>();
const NO_COMMANDS: readonly ICommand[] = [];

function addRaiseNode(command: object): ReactiveNode {
  const node = new ReactiveNode("native", null, "canExecute", 0, Object.is);
  raiseNodes.set(command, node);
  return node;
}

/**
 * Makes the raise node of `command`, whose type is not VMx's: each emission of its change stream commits the node. The
 * subscription ends when the stream does, or at the first emission that no frame follows any more.
 */
function followStream(command: ICommand): ReactiveNode {
  const node = addRaiseNode(command);
  // An emission during the subscription (a replaying stream) reports no change.
  let live = false;
  const subscription = untracked(() =>
    command.canExecuteChanged.subscribe({
      next: () => {
        if (!live) return;
        if (node.observers.size > 0) {
          libraryOperation("mutation", () => commitNativeNodes([node], true));
          return;
        }
        raiseNodes.delete(command);
        subscription.unsubscribe();
      },
      error: () => undefined,
    }),
  );
  live = true;
  return node;
}

/** Records the raise node of `command` in the running frame, and those of the commands that it forwards. */
function recordRaises(command: object): void {
  // A disposed command records nothing (R10.9).
  if (frames.get(command) === null) return;
  const inner = wrapped.get(command);
  const node = raiseNodes.get(command);
  if (node !== undefined) readSource(node);
  else if (inner !== undefined || isRelay(command)) readSource(addRaiseNode(command));
  else readSource(followStream(command as ICommand));
  for (const child of inner ?? NO_COMMANDS) recordRaises(child);
}

/** True for a command whose own raises commit its raise node before they are delivered. */
function isRelay(command: object): boolean {
  return (
    command instanceof RelayCommand || command instanceof RelayCommandOf || command instanceof AsyncRelayCommand
  );
}

/** Ends the tracking of `command` (R10.9). The raise node keeps its edges: its last commit can settle later. */
function release(command: object): void {
  const frame = frames.get(command);
  frames.set(command, null);
  raiseNodes.delete(command);
  if (frame === undefined || frame === null) return;
  forgetFrame(frame);
  frame.owner?.framesToForget.delete(frame);
}

function track(command: object): void {
  // A development check makes no raise node and subscribes to nothing (R19.1).
  if (isProbing()) noteProbeRead();
  else if (isTracking()) recordRaises(command);
}

const TRACKING: CommandTracking = {
  mark(command) {
    libraryCommands.add(command);
  },

  wrap(wrapper, inner) {
    wrapped.set(wrapper, inner);
  },

  track,

  run(command, check, union = false, raise?) {
    track(command);
    let frame = frames.get(command);
    try {
      if (frame === null || libraryCommands.has(command)) return untracked(check);
      // In a development check the reads count for the probed function, and the command keeps its dependency set (R19.1).
      if (isProbing()) return check();
      frame ??= makeFrame(command, null, raise);
      return runFrame(frame, check, { evaluation: true, passThrough: true, union });
    } catch (error) {
      notePredicateFailure(command, frame?.owner ?? null, error);
      return false;
    }
  },

  send(command, changes, finish) {
    const final = finish !== undefined;
    const node = raiseNodes.get(command);
    if (final) release(command);
    libraryOperation("publication", () => {
      if (node !== undefined) {
        // R16.7: a raise inside an evaluation frame commits nothing. The commit of a disposal waits for the outermost
        // evaluation to return (R10.9).
        if (!final && inEvaluation()) {
          reportStreamFed(
            new ReactiveWriteError(
              `A raise of ${command.constructor.name}.canExecuteChanged inside an evaluation frame commits no node`,
            ),
          );
        }
        commitNativeNodes([node], !final);
      }
      changes.next();
      if (final) {
        changes.complete();
        finish();
      }
    });
  },

  untracked,
};
