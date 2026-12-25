import { filter, from, type Observable } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  CollectionChangedMessage,
  type CollectionMutationAction,
  type ICollectionChangedMessage,
  ComponentVMOf,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  type IMessage,
  isCollectionChanged,
  isConstructionStatusChanged,
  isPropertyChanged,
  isTreeStructureChanged,
  MessageHub,
  PropertyChangedMessage,
  propertyValueChangedMessagesFor,
  RxDispatcher,
  ServicedObservableCollection,
  subscribeValue,
  TreeStructureChangedMessage,
  type TreeStructureChange,
  whenPropertyChanged,
} from "../../../src/index.js";
import {
  isPropertyChanged as isPropertyChangedFromMessages,
  isTreeStructureChanged as isTreeStructureChangedFromMessages,
} from "../../../src/messages/index.js";
import { CollectionChangeRecorder, PropertyChangeRecorder } from "../../../src/testing/index.js";

type IsAny<T> = 0 extends 1 & T ? true : false;

type IsExact<TActual, TExpected> = IsAny<TActual> extends true
  ? false
  : IsAny<TExpected> extends true
    ? false
    : (<T>() => T extends TActual ? 1 : 2) extends <T>() =>
          T extends TExpected ? 1 : 2
      ? (<T>() => T extends TExpected ? 1 : 2) extends <T>() =>
          T extends TActual ? 1 : 2
        ? true
        : false
      : false;

function expectExactType<_T extends true>(_value: unknown): void {}

const sender = { name: "sender" };
const other = { name: "sender" };
const property = PropertyChangedMessage.create(sender, "sender", "model");
const collectionSource = new ServicedObservableCollection<string>();
const otherCollectionSource = new ServicedObservableCollection<string>();
const opaqueCollectionSource: object = collectionSource;
const collection = CollectionChangedMessage.forAdd(
  collectionSource,
  "item",
  0,
);
const movedCollection = CollectionChangedMessage.forMove(
  collectionSource,
  "item",
  0,
  1,
);
const status = ConstructionStatusChangedMessage.create(
  sender,
  "sender",
  ConstructionStatus.Constructed,
);
const messages: IMessage[] = [property, collection, status];

// @ts-expect-error A property generic requires a checked sender constraint.
isPropertyChanged<typeof sender>(property, { propertyName: "model" });
// @ts-expect-error Collection predicates never accept an item generic.
isCollectionChanged<string>(collection, { action: "add" });

function _assertForgedCollectionPayloadRemainsUnknown(): void {
  const typedSource = new ServicedObservableCollection<string>();
  const forgedMessage: IMessage = CollectionChangedMessage.forAdd(
    typedSource,
    42,
    0,
  );

  if (
    isCollectionChanged(forgedMessage, { source: typedSource }) &&
    forgedMessage.newItems[0] !== undefined
  ) {
    /* eslint-disable @typescript-eslint/no-unsafe-call -- the intentionally unknown payload must reject this string method */
    // @ts-expect-error Source identity cannot prove the public message payload type.
    forgedMessage.newItems[0].toUpperCase();
    /* eslint-enable @typescript-eslint/no-unsafe-call */
  }
}

describe("raw message predicates", () => {
  it("keeps legacy structural collection-message implementations assignable", () => {
    const legacyMessage = {
      sender: collectionSource,
      senderName: "legacy",
      action: "reset" as const,
      newItems: [] as readonly string[],
      oldItems: [] as readonly string[],
      index: -1,
    } satisfies ICollectionChangedMessage<string>;

    expect(legacyMessage.index).toBe(-1);
  });

  it("classifies property changes and narrows their sender type", () => {
    expect(isPropertyChanged(property)).toBe(true);
    expect(isPropertyChangedFromMessages(property)).toBe(true);
    expect(
      isPropertyChanged(property, { sender, propertyName: "model" }),
    ).toBe(true);
    expect(isPropertyChanged(collection)).toBe(false);
    expect(isPropertyChanged(property, { sender: other })).toBe(false);
    expect(
      isPropertyChanged(property, { sender, propertyName: "Model" }),
    ).toBe(false);
    expect(isPropertyChanged(property, { sender: undefined })).toBe(false);
    expect(
      isPropertyChanged(property, { propertyName: undefined }),
    ).toBe(false);

    const allProperties = messages.filter(isPropertyChanged);
    expect(allProperties).toEqual([property]);
    expectExactType<
      IsExact<typeof allProperties, PropertyChangedMessage<unknown>[]>
    >(allProperties);

    const allPropertyStream = from(messages).pipe(filter(isPropertyChanged));
    const streamedProperties: PropertyChangedMessage<unknown>[] = [];
    allPropertyStream.subscribe((message) => {
      streamedProperties.push(message);
    });
    expect(streamedProperties).toEqual([property]);
    expectExactType<
      IsExact<
        typeof allPropertyStream,
        Observable<PropertyChangedMessage<unknown>>
      >
    >(allPropertyStream);

    const namedProperties = messages.filter((message) =>
      isPropertyChanged(message, { propertyName: "model" }),
    );
    expect(namedProperties).toEqual([property]);
    expectExactType<
      IsExact<typeof namedProperties, PropertyChangedMessage<unknown>[]>
    >(namedProperties);

    const emptyConstraintProperties = messages.filter((message) =>
      isPropertyChanged(message, {}),
    );
    expect(emptyConstraintProperties).toEqual([property]);
    expectExactType<
      IsExact<
        typeof emptyConstraintProperties,
        PropertyChangedMessage<unknown>[]
      >
    >(emptyConstraintProperties);

    const senderProperties = messages.filter((message) =>
      isPropertyChanged(message, { sender, propertyName: "model" }),
    );
    expect(senderProperties).toEqual([property]);
    expectExactType<
      IsExact<
        typeof senderProperties,
        PropertyChangedMessage<typeof sender>[]
      >
    >(senderProperties);

    const senderPropertyStream = from(messages).pipe(
      filter((message) =>
        isPropertyChanged(message, { sender, propertyName: "model" }),
      ),
    );
    expectExactType<
      IsExact<
        typeof senderPropertyStream,
        Observable<PropertyChangedMessage<typeof sender>>
      >
    >(senderPropertyStream);
  });

  it("classifies collection changes without inferring their item type", () => {
    const wrongAction: CollectionMutationAction = "remove";

    expect(isCollectionChanged(collection)).toBe(true);
    expect(
      isCollectionChanged(collection, {
        source: collectionSource,
        action: "add",
      }),
    ).toBe(true);
    expect(isCollectionChanged(property)).toBe(false);
    expect(
      isCollectionChanged(collection, { source: otherCollectionSource }),
    ).toBe(false);
    expect(
      isCollectionChanged(collection, {
        source: collectionSource,
        action: wrongAction,
      }),
    ).toBe(false);
    expect(isCollectionChanged(collection, { source: undefined })).toBe(false);
    expect(isCollectionChanged(collection, { action: undefined })).toBe(false);

    const allCollections = messages.filter(isCollectionChanged);
    expect(allCollections).toEqual([collection]);
    expectExactType<
      IsExact<typeof allCollections, CollectionChangedMessage<unknown>[]>
    >(allCollections);

    const allCollectionStream = from(messages).pipe(
      filter(isCollectionChanged),
    );
    const streamedCollections: CollectionChangedMessage<unknown>[] = [];
    allCollectionStream.subscribe((message) => {
      streamedCollections.push(message);
    });
    expect(streamedCollections).toEqual([collection]);
    expectExactType<
      IsExact<
        typeof allCollectionStream,
        Observable<CollectionChangedMessage<unknown>>
      >
    >(allCollectionStream);

    const additions = messages.filter((message) =>
      isCollectionChanged(message, {
        source: collectionSource,
        action: "add",
      }),
    );
    expect(additions).toEqual([collection]);
    expectExactType<
      IsExact<typeof additions, CollectionChangedMessage<unknown>[]>
    >(additions);

    const additionsByAction = messages.filter((message) =>
      isCollectionChanged(message, { action: "add" }),
    );
    expect(additionsByAction).toEqual([collection]);
    expectExactType<
      IsExact<
        typeof additionsByAction,
        CollectionChangedMessage<unknown>[]
      >
    >(additionsByAction);

    const additionsByOpaqueSource = messages.filter((message) =>
      isCollectionChanged(message, { source: opaqueCollectionSource }),
    );
    expect(additionsByOpaqueSource).toEqual([collection]);
    expectExactType<
      IsExact<
        typeof additionsByOpaqueSource,
        CollectionChangedMessage<unknown>[]
      >
    >(additionsByOpaqueSource);
  });

  it("classifies move collection changes through the public action union", () => {
    const moveAction: CollectionMutationAction = "move";

    expect(
      isCollectionChanged(movedCollection, {
        source: collectionSource,
        action: moveAction,
      }),
    ).toBe(true);
    expect(
      isCollectionChanged(movedCollection, { action: "replace" }),
    ).toBe(false);
  });

  it("classifies construction status changes and narrows the stream", () => {
    expect(isConstructionStatusChanged(status)).toBe(true);
    expect(
      isConstructionStatusChanged(status, {
        sender,
        status: ConstructionStatus.Constructed,
      }),
    ).toBe(true);
    expect(isConstructionStatusChanged(property)).toBe(false);
    expect(
      isConstructionStatusChanged(status, { sender: other }),
    ).toBe(false);
    expect(
      isConstructionStatusChanged(status, {
        sender,
        status: ConstructionStatus.Destructed,
      }),
    ).toBe(false);
    expect(
      isConstructionStatusChanged(status, { sender: undefined }),
    ).toBe(false);
    expect(
      isConstructionStatusChanged(status, { status: undefined }),
    ).toBe(false);

    const allStatuses = messages.filter(isConstructionStatusChanged);
    expect(allStatuses).toEqual([status]);
    expectExactType<
      IsExact<typeof allStatuses, ConstructionStatusChangedMessage[]>
    >(allStatuses);

    const allStatusStream = from(messages).pipe(
      filter(isConstructionStatusChanged),
    );
    const streamedStatuses: ConstructionStatusChangedMessage[] = [];
    allStatusStream.subscribe((message) => {
      streamedStatuses.push(message);
    });
    expect(streamedStatuses).toEqual([status]);
    expectExactType<
      IsExact<
        typeof allStatusStream,
        Observable<ConstructionStatusChangedMessage>
      >
    >(allStatusStream);

    const isConstructed = (message: IMessage) =>
      isConstructionStatusChanged(message, {
        sender,
        status: ConstructionStatus.Constructed,
      });
    const constructedMessages = messages.filter(isConstructed);
    expect(constructedMessages).toEqual([status]);

    const constructed = from(messages).pipe(
      filter(isConstructed),
    );
    expectExactType<
      IsExact<typeof constructed, Observable<ConstructionStatusChangedMessage>>
    >(constructed);
  });
});

/**
 * Stands in for TreeStructureChangedMessage from a second installed copy of
 * the package: the same shape, but a different class.
 */
class ForeignTreeStructureChangedMessage implements IMessage {
  constructor(
    readonly sender: unknown,
    readonly senderName: string,
    readonly change: TreeStructureChange,
    readonly affected: unknown,
    readonly index: number,
  ) {}
}

/** Stand-ins for the three ADR-0094 message classes from a second package copy. */
class ForeignPropertyChangedMessage implements IMessage {
  constructor(
    readonly sender: unknown,
    readonly senderName: string,
    readonly propertyName: string,
  ) {}
}

class ForeignCollectionChangedMessage implements IMessage {
  constructor(
    readonly sender: unknown,
    readonly senderName: string,
    readonly action: CollectionMutationAction,
    readonly newItems: readonly unknown[],
    readonly oldItems: readonly unknown[],
    readonly index: number,
    readonly oldIndex: number,
    readonly newIndex: number,
  ) {}
}

class ForeignConstructionStatusChangedMessage implements IMessage {
  constructor(
    readonly sender: unknown,
    readonly senderName: string,
    readonly status: ConstructionStatus,
  ) {}
}

describe("isTreeStructureChanged", () => {
  const root = { name: "root" };
  const otherRoot = { name: "root" };
  const child = { name: "child" };
  const added = new TreeStructureChangedMessage(root, "root", "added", child, 0);
  const reparented = new TreeStructureChangedMessage(
    root,
    "root",
    "reparented",
    child,
    -1,
  );
  const elsewhere = new TreeStructureChangedMessage(
    otherRoot,
    "root",
    "removed",
    child,
    0,
  );
  const treeMessages: IMessage[] = [property, added, collection, reparented, status, elsewhere];

  it("classifies tree-structure changes and is exported from both entry points", () => {
    expect(isTreeStructureChangedFromMessages).toBe(isTreeStructureChanged);
    expect(treeMessages.filter(isTreeStructureChanged)).toEqual([added, reparented, elsewhere]);
    for (const message of [property, collection, movedCollection, status]) {
      expect(isTreeStructureChanged(message)).toBe(false);
    }

    const allTree = treeMessages.filter(isTreeStructureChanged);
    expectExactType<
      IsExact<typeof allTree, TreeStructureChangedMessage<unknown, unknown>[]>
    >(allTree);
    const treeStream = from(treeMessages).pipe(filter(isTreeStructureChanged));
    const streamed: IMessage[] = [];
    treeStream.subscribe((message) => streamed.push(message));
    expect(streamed).toEqual([added, reparented, elsewhere]);
    expectExactType<
      IsExact<typeof treeStream, Observable<TreeStructureChangedMessage<unknown, unknown>>>
    >(treeStream);
  });

  it("filters by sender identity and narrows the sender type", () => {
    const fromRoot = treeMessages.filter((message) =>
      isTreeStructureChanged(message, { sender: root }),
    );
    expect(fromRoot).toEqual([added, reparented]);

    const message: IMessage = added;
    if (isTreeStructureChanged(message, { sender: root })) {
      expectExactType<
        IsExact<typeof message, TreeStructureChangedMessage<typeof root, unknown>>
      >(message);
      expect(message.sender.name).toBe("root");
    }
    expect(isTreeStructureChanged(added, { sender: otherRoot })).toBe(false);
    expect(isTreeStructureChanged(added, { sender: undefined })).toBe(false);
  });

  it("filters by change and combines change with sender", () => {
    expect(
      treeMessages.filter((message) => isTreeStructureChanged(message, { change: "reparented" })),
    ).toEqual([reparented]);
    expect(
      treeMessages.filter((message) =>
        isTreeStructureChanged(message, { sender: root, change: "added" }),
      ),
    ).toEqual([added]);
    expect(isTreeStructureChanged(elsewhere, { sender: root, change: "removed" })).toBe(false);
    expect(isTreeStructureChanged(added, { change: undefined })).toBe(false);
    expect(isTreeStructureChanged(added, {})).toBe(true);
  });

  it("matches a tree-structure message from a second package copy", () => {
    const foreign = new ForeignTreeStructureChangedMessage(root, "root", "reparented", child, 2);
    expect(foreign instanceof TreeStructureChangedMessage).toBe(false);
    expect(isTreeStructureChanged(foreign)).toBe(true);
    expect(isTreeStructureChanged(foreign, { sender: root, change: "reparented" })).toBe(true);
    expect(isTreeStructureChanged(foreign, { change: "added" })).toBe(false);
  });

  it("rejects look-alike messages that lack the tree-structure shape", () => {
    const base = { sender: root, senderName: "root", change: "added", affected: child, index: 0 };
    const lookAlikes: IMessage[] = [
      { ...base, change: "moved" } as IMessage,
      { ...base, senderName: 1 } as unknown as IMessage,
      { ...base, index: 1.5 } as IMessage,
      { ...base, index: "0" } as unknown as IMessage,
      { sender: root, senderName: "root", change: "added", index: 0 } as IMessage,
      { senderName: "root", change: "added", affected: child, index: 0 } as unknown as IMessage,
    ];
    for (const lookAlike of lookAlikes) {
      expect(isTreeStructureChanged(lookAlike)).toBe(false);
    }
    expect(isTreeStructureChanged(base as IMessage)).toBe(true);
  });

  it("returns false for null and undefined from untyped callers", () => {
    expect(isTreeStructureChanged(null as unknown as IMessage)).toBe(false);
    expect(isTreeStructureChanged(undefined as unknown as IMessage)).toBe(false);
    expect(isPropertyChanged(null as unknown as IMessage)).toBe(false);
  });
});

describe("second package copy", () => {
  const source = { name: "source" };
  const foreignProperty = new ForeignPropertyChangedMessage(source, "source", "title");
  const foreignCollection = new ForeignCollectionChangedMessage(
    source,
    "source",
    "add",
    ["a"],
    [],
    0,
    -1,
    0,
  );
  const foreignStatus = new ForeignConstructionStatusChangedMessage(
    source,
    "source",
    ConstructionStatus.Constructed,
  );

  it("matches each foreign message by shape, with and without constraints", () => {
    expect(foreignProperty instanceof PropertyChangedMessage).toBe(false);
    expect(foreignCollection instanceof CollectionChangedMessage).toBe(false);
    expect(foreignStatus instanceof ConstructionStatusChangedMessage).toBe(false);

    expect(isPropertyChanged(foreignProperty)).toBe(true);
    expect(isPropertyChanged(foreignProperty, { sender: source, propertyName: "title" })).toBe(true);
    expect(isPropertyChanged(foreignProperty, { propertyName: "other" })).toBe(false);

    expect(isCollectionChanged(foreignCollection)).toBe(true);
    expect(isCollectionChanged(foreignCollection, { source, action: "add" })).toBe(true);
    expect(isCollectionChanged(foreignCollection, { action: "remove" })).toBe(false);

    expect(isConstructionStatusChanged(foreignStatus)).toBe(true);
    expect(
      isConstructionStatusChanged(foreignStatus, {
        sender: source,
        status: ConstructionStatus.Constructed,
      }),
    ).toBe(true);
    expect(isConstructionStatusChanged(foreignStatus, { status: ConstructionStatus.Disposed })).toBe(
      false,
    );
  });

  it("rejects look-alikes that do not have the exact own fields", () => {
    const lookAlikes: unknown[] = [
      { ...foreignProperty, error: "x" },
      { ...foreignProperty, propertyName: 1 },
      { sender: source, senderName: "source" },
      { ...foreignCollection, action: "moved" },
      { ...foreignCollection, index: 0.5 },
      { ...foreignStatus, status: 9 },
      null,
    ];
    for (const lookAlike of lookAlikes) {
      const message = lookAlike as IMessage;
      expect(isPropertyChanged(message)).toBe(false);
      expect(isCollectionChanged(message)).toBe(false);
      expect(isConstructionStatusChanged(message)).toBe(false);
    }
  });

  it("reaches the helpers and recorders through a hub", () => {
    const hub = new MessageHub();
    const vm = ComponentVMOf.create<{ title: string }>({
      name: "s",
      hub,
      dispatcher: RxDispatcher.immediate(),
      model: { title: "a" },
    });
    let external = "a";
    const seen: unknown[] = [];
    const values: string[] = [];
    const whenSub = whenPropertyChanged(hub, vm, "model").subscribe((message) => {
      seen.push(message);
    });
    const valueSub = subscribeValue(vm, () => external, (current) => {
      values.push(current);
    });
    const recorder = new PropertyChangeRecorder(hub, { sender: vm });

    const foreign = new ForeignPropertyChangedMessage(vm, "s", "model");
    external = "b";
    hub.send(foreign);

    expect(seen).toHaveLength(1);
    expect(seen[0]).toBe(foreign);
    expect(values).toEqual(["b"]);
    expect(recorder.records).toHaveLength(1);
    expect(recorder.records[0]).toBe(foreign);

    whenSub.unsubscribe();
    valueSub.unsubscribe();
    recorder.dispose();
  });

  it("reaches the other helpers through a hub", () => {
    const hub = new MessageHub();
    const vm = ComponentVMOf.create<{ title: string }>({
      name: "s",
      hub,
      dispatcher: RxDispatcher.immediate(),
      model: { title: "a" },
    });
    const seen: unknown[] = [];
    const values: unknown[] = [];
    const whenSub = whenPropertyChanged(hub, vm, ["model", "isValid"]).subscribe((message) => {
      seen.push(message);
    });
    const valueSub = propertyValueChangedMessagesFor(hub, vm, "model").subscribe((value) => {
      values.push(value);
    });
    const recorder = new CollectionChangeRecorder(hub, { sender: vm });

    const foreignModel = new ForeignPropertyChangedMessage(vm, "s", "model");
    const foreignAdd = new ForeignCollectionChangedMessage(vm, "s", "add", ["a"], [], 0, -1, 0);
    hub.send(foreignModel);
    hub.send(foreignAdd);

    expect(seen).toHaveLength(1);
    expect(seen[0]).toBe(foreignModel);
    expect(values).toHaveLength(1);
    expect(values[0]).toBe(vm.model);
    expect(recorder.records).toHaveLength(1);
    expect(recorder.records[0]).toBe(foreignAdd);

    whenSub.unsubscribe();
    valueSub.unsubscribe();
    recorder.dispose();
  });
});
