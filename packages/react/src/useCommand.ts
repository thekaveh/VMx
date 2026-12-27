import { useCallback } from "react";
import type { ICommand } from "@thekaveh/vmx";

import { commandSnapshot, useCommandErrors, useCommandState } from "./internal/commandBinding.js";

export interface UseCommandResult {
  readonly canExecute: boolean;
  /** The command's blocked reason, or null; re-read on each `canExecuteChanged`. */
  readonly blockedReason: string | null;
  readonly execute: () => void;
}

export interface UseCommandOptions {
  /**
   * Called with each failure that the command sends on its `errors` channel
   * while the component is mounted. `AsyncRelayCommand.execute()` sends a
   * rejected task there, because no caller can receive it. A command with no
   * `errors` channel, such as `RelayCommand`, never calls it.
   */
  readonly onError?: (error: unknown) => void;
}

/** Bind a parameterless VMx command to React state and a stable callback. */
export function useCommand(command: ICommand, options?: UseCommandOptions): UseCommandResult {
  const read = useCallback(
    () => commandSnapshot(command.canExecute(), command.blockedReason?.()),
    [command],
  );
  const { canExecute, blockedReason } = useCommandState(command, read);
  const execute = useCallback(() => command.execute(), [command]);
  useCommandErrors(command, options?.onError);
  return { canExecute, blockedReason, execute };
}
