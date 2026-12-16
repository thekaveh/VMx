import { useCallback, useEffect, useLayoutEffect, useRef } from "react";
import type { IMessageHub } from "@thekaveh/vmx";

import { useVersionedSelector } from "./internal/useVersionedSelector.js";

function sameItems<T>(current: readonly T[], next: readonly T[]): boolean {
  return current.length === next.length &&
    current.every((item, index) => Object.is(item, next[index]));
}

// React 18 warns when a layout effect renders on the server. A server render
// runs no effects, so a plain effect records the children there.
const useClientLayoutEffect = typeof window === "undefined" ? useEffect : useLayoutEffect;

/**
 * Return a cached snapshot of a hierarchical node's children (`HierarchicalVM`
 * or any node with a `hub` and a `children` list). The snapshot refreshes on:
 *
 * - add and reparent into the node: the node publishes `TreeStructureChanged`;
 * - remove: the node publishes `TreeStructureChanged`, and the removed child
 *   publishes its `Parent` change;
 * - reparent away: the new parent publishes `Reparented`, which this node does
 *   not see. The moved child publishes its `Parent` change, and the child
 *   belonged to the last snapshot, so the hook refreshes;
 * - invalidation: `invalidateChildren` publishes a `children` property change
 *   from the node.
 *
 * The reparent-away and remove cases need the children to publish on the same
 * hub as the node, which is the normal setup when nodes share one hub.
 */
export function useVmChildren<TVm extends object>(
  node: { readonly hub: IMessageHub; readonly children: readonly TVm[] },
): readonly TVm[] {
  // The children in the last committed render, as a set. A message from one
  // of them can be its `Parent` change after it has left the node's list.
  const lastChildrenRef = useRef<ReadonlySet<TVm>>(new Set());

  const sourceSubscribe = useCallback(
    (invalidate: () => void): (() => void) => {
      const subscription = node.hub.messages.subscribe({
        next: (message) => {
          const fromNode = message.sender === node;
          const fromPreviousChild = lastChildrenRef.current.has(message.sender as TVm);
          if (fromNode || fromPreviousChild) invalidate();
        },
      });
      return () => subscription.unsubscribe();
    },
    [node],
  );

  // `node.children` is the core's cached array, which the core mutates in
  // place. Copy it so each snapshot is a new array, and keep the previous
  // array when the items are unchanged. The selector has no side effects:
  // React may run it for a render that it discards.
  const children = useVersionedSelector(
    sourceSubscribe,
    () => Array.from(node.children),
    sameItems,
  );

  // Record the committed children after commit, so a discarded render cannot
  // change which children the subscriber treats as previous children.
  useClientLayoutEffect(() => {
    lastChildrenRef.current = new Set(children);
  }, [children]);

  return children;
}
