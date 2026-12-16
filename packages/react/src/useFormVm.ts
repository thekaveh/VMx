import { useCallback, useRef } from "react";
import type { FormVM } from "@thekaveh/vmx";

import { useVersionedSelector } from "./internal/useVersionedSelector.js";
import { shallowEqual } from "./shallowEqual.js";
import type { VmxStore } from "./store.js";

/** The bindable state of a FormVM. */
export interface FormVmState<TM> {
  readonly model: TM;
  readonly snapshot: TM;
  readonly isDirty: boolean;
  readonly isValid: boolean;
  readonly errors: Readonly<Record<string, string>>;
  /** The last `approveErrors` value; cleared by a successful approve. */
  readonly approveError: unknown;
}

function sameState<TM>(a: FormVmState<TM> | null, b: FormVmState<TM> | null): boolean {
  if (a === null || b === null) return Object.is(a, b);
  return (
    Object.is(a.model, b.model) &&
    Object.is(a.snapshot, b.snapshot) &&
    a.isDirty === b.isDirty &&
    a.isValid === b.isValid &&
    Object.is(a.approveError, b.approveError) &&
    shallowEqual(a.errors, b.errors)
  );
}

/**
 * Bind a FormVM. `store` must wrap the hub the form was built with: a form
 * built without `hub` uses the null hub, and its edits and denies are not seen.
 * `approveError` covers the command path only; a failed `approveAsync()`
 * rejects to its caller. A `null` form returns `null` and subscribes to nothing.
 */
export function useFormVm<TM>(form: FormVM<TM>, store: VmxStore): FormVmState<TM>;
export function useFormVm<TM>(form: FormVM<TM> | null, store: VmxStore): FormVmState<TM> | null;
export function useFormVm<TM>(form: FormVM<TM> | null, store: VmxStore): FormVmState<TM> | null {
  const approveError = useRef<{ form: FormVM<TM> | null; error: unknown }>({ form, error: undefined });
  if (approveError.current.form !== form) approveError.current = { form, error: undefined };

  const sourceSubscribe = useCallback(
    (invalidate: () => void): (() => void) => {
      if (form === null) return () => {};
      const unsubscribeStore = store.subscribe(invalidate);
      const approved = form.onApproved.subscribe(() => {
        if (approveError.current.form === form) approveError.current.error = undefined;
        invalidate();
      });
      const failed = form.approveErrors.subscribe((error) => {
        if (approveError.current.form === form) approveError.current.error = error;
        invalidate();
      });
      const validated = form.errorsChanged.subscribe(() => invalidate());
      return () => {
        unsubscribeStore();
        approved.unsubscribe();
        failed.unsubscribe();
        validated.unsubscribe();
      };
    },
    [form, store],
  );

  return useVersionedSelector<FormVmState<TM> | null>(
    sourceSubscribe,
    () =>
      form === null
        ? null
        : {
            model: form.model,
            snapshot: form.snapshot,
            isDirty: form.isDirty,
            isValid: form.isValid,
            errors: form.errors,
            approveError: approveError.current.error,
          },
    sameState,
  );
}
