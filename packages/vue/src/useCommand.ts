import { shallowRef, toRaw, type ShallowRef } from "vue";
import type { ICommand, ICommandOf } from "@thekaveh/vmx";

import { bindToHostLifetime } from "./internal/hostLifetime.js";

export interface UseCommandResult {
  /** Follows `canExecute`, re-read on each `canExecuteChanged` and on completion. */
  readonly canExecute: Readonly<ShallowRef<boolean>>;
  /** Runs the command, with the bound parameter for an `ICommandOf<T>`. */
  readonly execute: () => void;
}

/**
 * Bind a VMx command for the lifetime of the calling component or effect
 * scope. Pass a parameter to bind an `ICommandOf<T>`. `command` and
 * `parameter` are fixed inputs: give the component a `:key` to rebind them.
 */
export function useCommand(command: ICommand): UseCommandResult;
export function useCommand<T>(command: ICommandOf<T>, parameter: T): UseCommandResult;
export function useCommand(
  command: ICommand | ICommandOf<unknown>,
  ...parameter: [] | [unknown]
): UseCommandResult {
  const raw = toRaw(command);
  const read = (): boolean =>
    parameter.length === 0
      ? (raw as ICommand).canExecute()
      : (raw as ICommandOf<unknown>).canExecute(parameter[0]);
  const canExecute = shallowRef(read());
  const refresh = (): void => {
    canExecute.value = read();
  };
  bindToHostLifetime("useCommand", () => {
    refresh();
    // The AsyncRelayCommand of @thekaveh/vmx 3.30.0 only completes this stream
    // when it is disposed, so re-read on completion too: the button then
    // renders as disabled.
    const subscription = raw.canExecuteChanged.subscribe({ next: refresh, complete: refresh });
    return () => subscription.unsubscribe();
  });
  const execute = (): void => {
    if (parameter.length === 0) (raw as ICommand).execute();
    else (raw as ICommandOf<unknown>).execute(parameter[0]);
  };
  return { canExecute, execute };
}
