import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import type { ICommand } from "@thekaveh/vmx";

interface ErrorChannel {
  subscribe(observer: { next: (error: unknown) => void }): { unsubscribe(): void };
}

function errorChannelOf(command: object): ErrorChannel | null {
  // ICommand declares no `errors` member, so detect the channel at run time.
  const errors = (command as { readonly errors?: unknown }).errors;
  return typeof errors === "object" && errors !== null &&
    typeof (errors as Partial<ErrorChannel>).subscribe === "function"
    ? errors as ErrorChannel
    : null;
}

/**
 * The two values that a command hook renders, as one string: "1" or "0" for
 * `canExecute`, then NUL and the reason when there is one. React compares a
 * string by value, so the snapshot needs no cache.
 */
export function commandSnapshot(canExecute: boolean, reason: string | null | undefined): string {
  return `${canExecute ? "1" : "0"}${reason == null ? "" : `\u0000${reason}`}`;
}

/**
 * Re-read `read`, which returns a `commandSnapshot`, on every
 * `canExecuteChanged` notification, through one subscription. Shared by
 * `useCommand` and `useParameterizedCommand`.
 */
export function useCommandState(
  command: Pick<ICommand, "canExecuteChanged">,
  read: () => string,
): { readonly canExecute: boolean; readonly blockedReason: string | null } {
  const subscribe = useCallback(
    (notify: () => void): (() => void) => {
      // Disposal must re-render the binding, so a disposed command renders
      // as disabled. RelayCommand and the wrappers (DecoratorCommand,
      // CompositeCommand, ConfirmationDecoratorCommand) emit once when
      // disposed. AsyncRelayCommand only completes this stream, so re-read
      // canExecute on complete too.
      const subscription = command.canExecuteChanged.subscribe({
        next: notify,
        complete: notify,
      });
      return () => subscription.unsubscribe();
    },
    [command],
  );
  const snapshot = useSyncExternalStore(subscribe, read, read);
  return {
    canExecute: snapshot.startsWith("1"),
    blockedReason: snapshot.length > 1 ? snapshot.slice(2) : null,
  };
}

/**
 * Forward each failure on the command's `errors` channel to the latest
 * `onError` while the component is mounted. A command without an `errors`
 * channel, such as `RelayCommand`, never calls `onError`.
 */
export function useCommandErrors(
  command: object,
  onError: ((error: unknown) => void) | undefined,
): void {
  // Keep the latest handler without resubscribing on every render.
  const onErrorRef = useRef(onError);
  useEffect(() => {
    onErrorRef.current = onError;
  });
  const observesErrors = onError !== undefined;
  useEffect(() => {
    if (!observesErrors) return undefined;
    const errors = errorChannelOf(command);
    if (errors === null) return undefined;
    const subscription = errors.subscribe({
      next: (error) => onErrorRef.current?.(error),
    });
    return () => subscription.unsubscribe();
  }, [command, observesErrors]);
}
