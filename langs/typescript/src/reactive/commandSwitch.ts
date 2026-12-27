/**
 * The internal switch of tracked command predicates (proposal §7.1, phase 4; internal until #1580 turns it on).
 *
 * While the switch is off, `commandTracking` is null and the command classes run as before: each instrumented query,
 * raise and disposal reads the slot, and nothing is kept for a command. `setTrackedPredicatesForTests(true)` in
 * `trackedPredicates.ts` installs the implementation. The command classes and the library classes that build commands
 * reach it only through this module, which imports nothing at run time, so a bundle with the switch off carries no graph code for it.
 */
import type { Subject } from "rxjs";
import type { ICommand } from "../commands/types.js";

/** What the command classes call while tracked predicates are on (`trackedPredicates.ts`). */
export interface CommandTracking {
  /** R10.10: `command` is a library command, which tracks no predicate. */
  mark(command: object): void;
  /** R10.8: `wrapper` forwards the raises of `inner`. */
  wrap(wrapper: object, inner: readonly ICommand[]): void;
  /**
   * R10.7: a `canExecute()` or `blockedReason()` call of `command`, which is not disposed, records its raise node in the
   * running frame, so the frame follows every raise of the command.
   */
  track(command: object): void;
  /**
   * R10.2, R10.7, R19.6: tracks `command` and runs `check`, its predicate and its reason function, in its own frame. A
   * settle that changes a node that the check read raises the command once (R10.3): it calls `raise`, or
   * `raiseCanExecuteChanged()` when there is none. With `union` the reads add up until then. The check of a library
   * command runs untracked and keeps nothing (R10.10). A check that raises reads as false, and development reports a
   * reactive error (R16.7, R16.8).
   */
  run(command: object, check: () => boolean, union?: boolean, raise?: () => void): boolean;
  /**
   * R15.1, R15.2: sends one notification on `changes`, the change stream of `command`, after the commit of its raise
   * node. The one of a disposal, with `finish`, ends the tracking of the command, completes the stream and then calls
   * `finish` (R10.9).
   */
  send(command: object, changes: Subject<void>, finish?: () => void): void;
  /** Runs `fn` untracked (R5.5). */
  untracked<T>(fn: () => T): T;
}

/** The installed implementation while the switch is on; null while it is off (the default). */
export let commandTracking: CommandTracking | null = null;

/** Installs or removes the implementation; `setTrackedPredicatesForTests` in `trackedPredicates.ts` calls it. */
export function setCommandTracking(value: CommandTracking | null): void {
  commandTracking = value;
}

/** Marks `command`, which a VMx library class has just built for itself, as a library command (R10.10). Returns it. */
export function markLibraryCommand<C extends object>(command: C): C {
  commandTracking?.mark(command);
  return command;
}

/**
 * Sends one notification on `changes`, the change stream of `command` (R10.7). The one of a disposal, with `finish`,
 * also completes the stream, then calls `finish`, the rest of the disposal.
 */
export function sendRaise(command: object, changes: Subject<void>, finish?: () => void): void {
  if (commandTracking !== null) {
    commandTracking.send(command, changes, finish);
    return;
  }
  changes.next();
  if (finish !== undefined) {
    changes.complete();
    finish();
  }
}
