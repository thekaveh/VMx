import { ConstructionStatus } from "../lifecycle/status.js";
import {
  CollectionChangedMessage,
  type CollectionMutationAction,
} from "./collectionChanged.js";
import { ConstructionStatusChangedMessage } from "./constructionStatusChanged.js";
import { PropertyChangedMessage } from "./propertyChanged.js";
import {
  TreeStructureChangedMessage,
  type TreeStructureChange,
} from "./treeStructureChanged.js";
import type { IMessage } from "./types.js";

function hasOwn(value: object, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(value, key);
}

/**
 * True when `message` is an object whose own enumerable keys are exactly
 * `keys`. A message from a second copy of the package has the same own fields
 * as the local class; an application message with extra fields does not match
 * (ADR-0342). Untyped callers and the hub can pass null.
 */
function hasExactKeys(message: IMessage, keys: readonly string[]): boolean {
  const value: unknown = message;
  if (typeof value !== "object" || value === null) return false;
  const own = Object.keys(value);
  return own.length === keys.length && keys.every((key) => hasOwn(value, key));
}

/** Property-changed by class, then by shape (ADR-0342). */
function hasPropertyChangedShape(message: IMessage): message is PropertyChangedMessage<unknown> {
  if (message instanceof PropertyChangedMessage) return true;
  const candidate = message as { readonly senderName?: unknown; readonly propertyName?: unknown };
  return (
    hasExactKeys(message, ["sender", "senderName", "propertyName"]) &&
    typeof candidate.senderName === "string" &&
    typeof candidate.propertyName === "string"
  );
}

const collectionActions: ReadonlySet<unknown> = new Set<CollectionMutationAction>([
  "add",
  "remove",
  "replace",
  "move",
  "reset",
]);

/** Collection-changed by class, then by shape (ADR-0342). */
function hasCollectionChangedShape(message: IMessage): message is CollectionChangedMessage<unknown> {
  if (message instanceof CollectionChangedMessage) return true;
  const candidate = message as {
    readonly senderName?: unknown;
    readonly action?: unknown;
    readonly newItems?: unknown;
    readonly oldItems?: unknown;
    readonly index?: unknown;
    readonly oldIndex?: unknown;
    readonly newIndex?: unknown;
  };
  return (
    hasExactKeys(message, [
      "sender",
      "senderName",
      "action",
      "newItems",
      "oldItems",
      "index",
      "oldIndex",
      "newIndex",
    ]) &&
    typeof candidate.senderName === "string" &&
    collectionActions.has(candidate.action) &&
    Array.isArray(candidate.newItems) &&
    Array.isArray(candidate.oldItems) &&
    Number.isInteger(candidate.index) &&
    Number.isInteger(candidate.oldIndex) &&
    Number.isInteger(candidate.newIndex)
  );
}

const constructionStatuses: ReadonlySet<unknown> = new Set<ConstructionStatus>([
  ConstructionStatus.Disposed,
  ConstructionStatus.Destructing,
  ConstructionStatus.Destructed,
  ConstructionStatus.Constructing,
  ConstructionStatus.Constructed,
]);

/** Construction-status-changed by class, then by shape (ADR-0342). */
function hasConstructionStatusChangedShape(
  message: IMessage,
): message is ConstructionStatusChangedMessage {
  if (message instanceof ConstructionStatusChangedMessage) return true;
  const candidate = message as { readonly senderName?: unknown; readonly status?: unknown };
  return (
    hasExactKeys(message, ["sender", "senderName", "status"]) &&
    typeof candidate.senderName === "string" &&
    constructionStatuses.has(candidate.status)
  );
}

export function isPropertyChanged(
  message: IMessage,
): message is PropertyChangedMessage<unknown>;
export function isPropertyChanged<TSender extends object>(
  message: IMessage,
  constraints: {
    readonly sender: TSender;
    readonly propertyName: keyof TSender & string;
  },
): message is PropertyChangedMessage<TSender>;
export function isPropertyChanged<TSender>(
  message: IMessage,
  constraints: {
    readonly sender: TSender;
    readonly propertyName?: string | undefined;
  },
): message is PropertyChangedMessage<TSender>;
/* eslint-disable @typescript-eslint/unified-signatures -- the unary overload prevents filter indices from becoming constraints */
export function isPropertyChanged(
  message: IMessage,
  constraints: {
    readonly propertyName?: string | undefined;
  },
): message is PropertyChangedMessage<unknown>;
/* eslint-enable @typescript-eslint/unified-signatures */
export function isPropertyChanged(
  message: IMessage,
  constraints?: {
    readonly sender?: unknown;
    readonly propertyName?: string | undefined;
  } | number | null,
): message is PropertyChangedMessage<unknown> {
  const match =
    typeof constraints === "object" && constraints !== null
      ? constraints
      : undefined;
  return (
    hasPropertyChangedShape(message) &&
    (match === undefined ||
      !hasOwn(match, "sender") ||
      message.sender === match.sender) &&
    (match === undefined ||
      !hasOwn(match, "propertyName") ||
      message.propertyName === match.propertyName)
  );
}

export function isCollectionChanged(
  message: IMessage,
): message is CollectionChangedMessage<unknown>;
/* eslint-disable @typescript-eslint/unified-signatures -- the unary overload prevents filter indices from becoming constraints */
export function isCollectionChanged(
  message: IMessage,
  constraints: {
    readonly source?: object | undefined;
    readonly action?: CollectionMutationAction | undefined;
  },
): message is CollectionChangedMessage<unknown>;
/* eslint-enable @typescript-eslint/unified-signatures */
export function isCollectionChanged(
  message: IMessage,
  constraints?: {
    readonly source?: object | undefined;
    readonly action?: CollectionMutationAction | undefined;
  } | number | null,
): message is CollectionChangedMessage<unknown> {
  const match =
    typeof constraints === "object" && constraints !== null
      ? constraints
      : undefined;
  return (
    hasCollectionChangedShape(message) &&
    (match === undefined ||
      !hasOwn(match, "source") ||
      message.sender === match.source) &&
    (match === undefined ||
      !hasOwn(match, "action") ||
      message.action === match.action)
  );
}

export function isConstructionStatusChanged(
  message: IMessage,
): message is ConstructionStatusChangedMessage;
/* eslint-disable @typescript-eslint/unified-signatures -- the unary overload prevents filter indices from becoming constraints */
export function isConstructionStatusChanged(
  message: IMessage,
  constraints: {
    readonly sender?: object | undefined;
    readonly status?: ConstructionStatus | undefined;
  },
): message is ConstructionStatusChangedMessage;
/* eslint-enable @typescript-eslint/unified-signatures */
export function isConstructionStatusChanged(
  message: IMessage,
  constraints?: {
    readonly sender?: object | undefined;
    readonly status?: ConstructionStatus | undefined;
  } | number | null,
): message is ConstructionStatusChangedMessage {
  const match =
    typeof constraints === "object" && constraints !== null
      ? constraints
      : undefined;
  return (
    hasConstructionStatusChangedShape(message) &&
    (match === undefined ||
      !hasOwn(match, "sender") ||
      message.sender === match.sender) &&
    (match === undefined ||
      !hasOwn(match, "status") ||
      message.status === match.status)
  );
}

const treeStructureChanges: ReadonlySet<unknown> = new Set<TreeStructureChange>([
  "added",
  "removed",
  "reparented",
]);

/**
 * Classifies a tree-structure message by class, then by shape, so a message
 * from a second copy of the package still matches (ADR-0163). The shape check
 * is type-safe only while TreeStructureChangedMessage has no methods or
 * private fields; adding either needs a new classification rule.
 */
function hasTreeStructureShape(message: IMessage): boolean {
  if (message instanceof TreeStructureChangedMessage) {
    return true;
  }
  // Untyped callers and the hub can pass null; return false, as the other
  // predicates do, instead of throwing in hasOwn.
  const value: unknown = message;
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = message as {
    readonly senderName?: unknown;
    readonly change?: unknown;
    readonly index?: unknown;
  };
  return (
    hasOwn(candidate, "sender") &&
    typeof candidate.senderName === "string" &&
    treeStructureChanges.has(candidate.change) &&
    hasOwn(candidate, "affected") &&
    Number.isInteger(candidate.index)
  );
}

export function isTreeStructureChanged(
  message: IMessage,
): message is TreeStructureChangedMessage<unknown, unknown>;
export function isTreeStructureChanged<TSender>(
  message: IMessage,
  constraints: {
    readonly sender: TSender;
    readonly change?: TreeStructureChange | undefined;
  },
): message is TreeStructureChangedMessage<TSender, unknown>;
/* eslint-disable @typescript-eslint/unified-signatures -- the unary overload prevents filter indices from becoming constraints */
export function isTreeStructureChanged(
  message: IMessage,
  constraints: {
    readonly change?: TreeStructureChange | undefined;
  },
): message is TreeStructureChangedMessage<unknown, unknown>;
/* eslint-enable @typescript-eslint/unified-signatures */
export function isTreeStructureChanged(
  message: IMessage,
  constraints?: {
    readonly sender?: unknown;
    readonly change?: TreeStructureChange | undefined;
  } | number | null,
): message is TreeStructureChangedMessage<unknown, unknown> {
  const match =
    typeof constraints === "object" && constraints !== null
      ? constraints
      : undefined;
  if (!hasTreeStructureShape(message)) {
    return false;
  }
  // eslint-disable-next-line @typescript-eslint/no-unsafe-class-instance-assignment -- hasTreeStructureShape checked the shape; the predicate narrows by shape, not by constructor
  const tree = message as TreeStructureChangedMessage<unknown, unknown>;
  return (
    (match === undefined ||
      !hasOwn(match, "sender") ||
      tree.sender === match.sender) &&
    (match === undefined ||
      !hasOwn(match, "change") ||
      tree.change === match.change)
  );
}
