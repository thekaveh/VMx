/**
 * What the VMx library classes declare for registered reactive state (internal): their member names (R3.3), the reader
 * of a container's materialized children (R4.1 step 2) and the reader of a hierarchical node's parent (R11.3).
 *
 * Each library class marks its prototype once, from its constructor: a module flag skips the call after the first
 * instance. A `static {}` block would do it at class definition, but bundlers then keep every library class in every
 * bundle, as they cannot drop a class whose definition has a side effect. `ComponentVM`, which declares no constructor,
 * and `ComponentVMBase`, which every view-model needs, mark theirs from a static block. The module imports no VMx
 * class, so the library classes import it without a cycle, and it adds no class member.
 *
 * A library class refers to itself in its body only through `Self`, an alias that its module declares after the class.
 * The bundler renames a class whose body names it (`var _FormVM = class _FormVM`), and the name of a class is public:
 * it is the default name of a `HierarchicalVM` and the default sender name of a collection's messages.
 */

/** Marks the prototype of a VMx library class (R3.3). */
const LIBRARY_CLASS = Symbol("vmx.libraryClass");
/** The reader of a container's materialized children, on the container's prototype (R4.1 step 2). */
const CHILDREN = Symbol("vmx.containerChildren");
/** The reader of a hierarchical node's parent, on the prototype of `HierarchicalVM`. */
const TREE_PARENT = Symbol("vmx.hierarchicalParent");

const NO_NAMES: ReadonlySet<string> = new Set();
/** The members that `ComponentVMBase` declares abstract; no prototype of the chain holds them. */
const ABSTRACT_NAMES = ["type"];
const NO_CHILDREN: readonly object[] = [];

type ChildrenReader = (container: object) => Iterable<object> | null;

/**
 * Marks `prototype` as the prototype of a VMx library class. A container also passes the reader of its materialized
 * children, in container order, for the activation cascade; null stands for none. The reader must not materialize
 * anything: a hierarchical node reads its child cache and never its children factory. `HierarchicalVM` also passes the
 * reader of a node's parent, which is no container link. Returns true, so a constructor marks its class once with
 * `libraryClassMarked ||= markLibraryClass(Self.prototype)`.
 */
export function markLibraryClass(
  prototype: object,
  children?: (container: never) => Iterable<object> | null,
  parent?: (node: never) => object | null,
): true {
  Object.defineProperty(prototype, LIBRARY_CLASS, { value: true });
  if (children !== undefined) Object.defineProperty(prototype, CHILDREN, { value: children });
  if (parent !== undefined) Object.defineProperty(prototype, TREE_PARENT, { value: parent });
  return true;
}

/** True for the prototype of a VMx library class, where the consumer's own classes end (R3.3, R19.2). */
export function isLibraryPrototype(prototype: object): boolean {
  return Object.hasOwn(prototype, LIBRARY_CLASS);
}

const namesByPrototype = new WeakMap<object, ReadonlySet<string>>();

/**
 * R3.3: the names that a VMx library class in the prototype chain of `vm` declares. They are every property name on
 * the chain from the first marked prototype up to `ComponentVMBase.prototype`, so an unmarked library base between two
 * marked ones counts too, and the abstract `type`. Computed once per class.
 */
export function libraryNames(vm: object): ReadonlySet<string> {
  const start = Object.getPrototypeOf(vm) as object | null;
  if (start === null) return NO_NAMES;
  let names = namesByPrototype.get(start);
  if (names === undefined) {
    let proto: object | null = start;
    while (proto !== null && !Object.hasOwn(proto, LIBRARY_CLASS)) {
      proto = Object.getPrototypeOf(proto) as object | null;
    }
    const found = new Set<string>(proto === null ? [] : ABSTRACT_NAMES);
    while (proto !== null && proto !== Object.prototype) {
      for (const name of Object.getOwnPropertyNames(proto)) found.add(name);
      proto = Object.getPrototypeOf(proto) as object | null;
    }
    names = found;
    namesByPrototype.set(start, names);
  }
  return names;
}

/** The materialized children of a container in container order, or none for a view-model that is no container. */
export function containerChildren(vm: object): Iterable<object> {
  const reader = (vm as { readonly [CHILDREN]?: ChildrenReader })[CHILDREN];
  return (reader === undefined ? null : reader(vm)) ?? NO_CHILDREN;
}

/** The parent of a hierarchical node, or null for a root and for any other view-model. It records no read. */
export function hierarchicalParent<VM extends object>(vm: VM): VM | null {
  const reader = (vm as { readonly [TREE_PARENT]?: (node: object) => VM | null })[TREE_PARENT];
  return reader === undefined ? null : reader(vm);
}
