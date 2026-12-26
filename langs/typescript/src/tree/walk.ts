/**
 * walk / find / walkExpanded — depth-first pre-order tree traversal, and
 * childrenOf, the child rule they share.
 *
 * See spec/13-tree-utilities.md, the UTIL IDs and EXP-005 in spec/12-conformance.md.
 */
import type { IExpandable } from "../capabilities/expansion.js";
import { hasCapability } from "../capabilities/registry.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import { sequences } from "../reactive/sequenceSwitch.js";

export function* walk(root: ComponentVMBase): Iterable<ComponentVMBase> {
  yield* _preOrder(root, () => true);
}

export function find<T extends ComponentVMBase>(
  root: ComponentVMBase,
  predicate: (vm: ComponentVMBase) => vm is T,
): T | null;
export function find(
  root: ComponentVMBase,
  predicate: (vm: ComponentVMBase) => boolean,
): ComponentVMBase | null;
export function find(
  root: ComponentVMBase,
  predicate: (vm: ComponentVMBase) => boolean,
): ComponentVMBase | null {
  for (const node of walk(root)) {
    if (predicate(node)) return node;
  }
  return null;
}

export function* walkExpanded(
  root: ComponentVMBase,
): Iterable<ComponentVMBase> {
  yield* _preOrder(root, (node) => !_isCollapsed(node));
}

function _isCollapsed(node: ComponentVMBase): boolean {
  if (!hasCapability(node, "IExpandable")) return false;
  const expandable = node as unknown as IExpandable;
  return !expandable.isExpanded;
}

/**
 * Pre-order walk with an explicit stack of child iterators. Each node is
 * yielded before its children are read, and a node's children are read only
 * when the walk descends into it, so the factory and error timing matches a
 * recursive walk (spec/13 §6.1, ADR-0170). The stack keeps the walk iterative,
 * so tree depth is not limited by the call stack. When the walk stops early,
 * or a child iterator throws, the iterators still on the stack are closed, so
 * a recursive walk's `yield*` cleanup is kept.
 */
function* _preOrder(
  root: ComponentVMBase,
  shouldDescend: (node: ComponentVMBase) => boolean,
): Iterable<ComponentVMBase> {
  yield root;
  if (!shouldDescend(root)) return;
  const stack: Iterator<ComponentVMBase>[] = [
    childrenOf(root)[Symbol.iterator](),
  ];
  let raised = false;
  try {
    while (stack.length > 0) {
      const step = (stack[stack.length - 1] as Iterator<ComponentVMBase>).next();
      if (step.done) {
        stack.pop();
        continue;
      }
      const child = step.value;
      yield child;
      if (shouldDescend(child)) {
        stack.push(childrenOf(child)[Symbol.iterator]());
      }
    }
  } catch (error) {
    raised = true;
    throw error;
  } finally {
    _closeIterators(stack, raised);
  }
}

/**
 * Closes each child iterator still on the stack, top to bottom, so the nearest
 * open iterator closes first, as a recursive walk unwinds. A close that fails
 * does not stop the rest. When the walk ended with a thrown error, that error
 * stays the one reported, as `for...of` does. Otherwise, such as a `break`, the
 * first close failure is thrown.
 */
function _closeIterators(stack: Iterator<ComponentVMBase>[], raised: boolean): void {
  let failure: { error: unknown } | undefined;
  while (stack.length > 0) {
    const iterator = stack.pop() as Iterator<ComponentVMBase>;
    try {
      iterator.return?.();
    } catch (error) {
      if (failure === undefined) failure = { error };
    }
  }
  if (failure !== undefined && !raised) throw failure.error;
}

/**
 * The typed accessor an aggregate VM exposes for tree traversal — its component
 * slots in declaration order. Walking via this method (instead of
 * reflecting over `component${i}` name strings bounded at 6) keeps traversal
 * correct for any arity, including a future AggregateVM7+.
 */
interface IAggregateComponents {
  components(): readonly ComponentVMBase[];
}

function _hasComponents(node: object): node is IAggregateComponents {
  return (
    typeof (node as Partial<IAggregateComponents>).components === "function"
  );
}

/**
 * Yields the children that the walks visit below `node`, in walk order: the
 * children of a `CompositeVM`, `GroupVM` or `HierarchicalVM`, the non-null
 * slots of an aggregate in slot order, or the view-models that another node's
 * `[Symbol.iterator]`, its tree-children hook, yields. A leaf yields nothing.
 * `walk`, `walkExpanded` and `find` read children only through this function
 * (spec/13 §2.1).
 *
 * The generator covers one level and reads `node` when it is first advanced.
 * An error from that read propagates (spec/13 §6.1). Copy the result before a
 * change to the children of `node`: `[...childrenOf(node)]`.
 */
export function* childrenOf(node: ComponentVMBase): Iterable<ComponentVMBase> {
  const yielded = sequences === null ? null : new Set<ComponentVMBase>();
  if (Symbol.iterator in node) {
    // Composites and groups expose Symbol.iterator yielding child VMs.
    for (const child of node as unknown as Iterable<ComponentVMBase>) {
      if (!(child instanceof ComponentVMBase)) continue;
      yielded?.add(child);
      yield child;
    }
  } else if (_hasComponents(node)) {
    // Aggregates expose a typed components() accessor (VMX-023) — no per-arity
    // slot-name reflection, so AggregateVM7+ is traversed automatically.
    for (const slot of node.components()) {
      if (!(slot instanceof ComponentVMBase)) continue;
      yielded?.add(slot);
      yield slot;
    }
  }
  // The registered members follow (R11.6, internal until #669). One that the children yielded is not visited twice.
  if (sequences !== null) {
    for (const member of sequences.membersOf(node)) if (yielded?.has(member) !== true) yield member;
  }
}
