import { useCallback } from "react";
import type { ICommandOf } from "@thekaveh/vmx";

import { useCanExecuteChanged, useCommandErrors, useCommandSnapshot } from "./internal/commandBinding.js";
import type { UseCommandOptions, UseCommandResult } from "./useCommand.js";

/**
 * Bind a VMx command that takes a parameter, such as `ICommandOf<T>`, to React
 * state and a callback. `canExecute` re-reads `canExecute(parameter)` on
 * `canExecuteChanged` and whenever `parameter` changes. `blockedReason` does
 * the same with `blockedReason(parameter)`. `execute` runs the command with the
 * bound parameter. `options.onError` behaves as in
 * `useCommand`. Core `RelayCommandOf` has no `errors` channel: its `execute`
 * throws, so handle that error at the call site. `onError` applies only to a
 * custom command that exposes `errors`.
 *
 * The parameter is a separate argument, so `useCommand` keeps its signature.
 * A new parameter reference also gives a new `execute` callback.
 */
export function useParameterizedCommand<T>(
  command: ICommandOf<T>,
  parameter: T,
  options?: UseCommandOptions,
): UseCommandResult {
  const getSnapshot = useCallback(() => command.canExecute(parameter), [command, parameter]);
  const canExecute = useCanExecuteChanged(command, getSnapshot);
  const readReason = useCallback(() => command.blockedReason?.(parameter) ?? null, [command, parameter]);
  const blockedReason = useCommandSnapshot(command, readReason);
  const execute = useCallback(() => command.execute(parameter), [command, parameter]);
  useCommandErrors(command, options?.onError);
  return { canExecute, blockedReason, execute };
}
