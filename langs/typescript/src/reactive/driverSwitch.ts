/**
 * The slot through which the keyed driver reaches `AsyncRelayCommand` (R14.7, internal until #366).
 *
 * The slot is null except during `routeFaults`, so a bundle without the driver carries none of it. It has its own
 * module because the bundler folds a constant slot only inside one chunk, and the chunk of `commandSwitch.ts` is shared.
 */
import type { AsyncRelayCommand } from "../commands/asyncRelayCommand.js";

/** The run that `AsyncRelayCommand.execute()` takes instead of starting one. */
export let driverRun: Promise<void> | null = null;

/**
 * Routes a rejection of `run`, an intent that a keyed driver started, to the `errors` channel of `command`, as a fault of
 * its fire-and-forget path (spec 04 §10.4): a cancellation, and a fault after the disposal, are dropped.
 */
export function routeFaults(command: AsyncRelayCommand, run: Promise<void>): void {
  driverRun = run;
  try {
    command.execute();
  } finally {
    driverRun = null;
  }
}
