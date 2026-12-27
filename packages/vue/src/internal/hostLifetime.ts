import { getCurrentInstance, getCurrentScope, onBeforeMount, onScopeDispose } from "vue";

/**
 * Run `start` for the lifetime of the calling component or effect scope, and
 * run the release it returns when the scope ends. A component starts just
 * before its first render, so a server render starts nothing. `hook` names
 * the caller in the error thrown outside a scope.
 */
export function bindToHostLifetime(hook: string, start: () => () => void): void {
  const scope = getCurrentScope();
  if (!scope) {
    throw new TypeError(`${hook} must be called inside setup() or an effect scope`);
  }
  let release: (() => void) | undefined;
  const begin = (): void => {
    if (scope.active) release = start();
  };
  const instance = getCurrentInstance();
  if (instance && !instance.isMounted) onBeforeMount(begin);
  else begin();
  onScopeDispose(() => release?.());
}
