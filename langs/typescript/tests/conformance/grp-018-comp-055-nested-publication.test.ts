/**
 * A nested structural call during publication is refused and changes nothing,
 * the hub carries the outer change only, and a batch Reset waits for an open
 * membership transaction (spec/07-group-vm.md §1.1 and §5, spec/06-composite-vm.md
 * §4.1 and §4.2, ADR-0264, ADR-0266, #1915).
 *
 * TypeScript runs on one thread, so the nested call comes from the container's
 * own collectionChanged subscriber, which runs inside the outer publication.
 */
import { describe, expect, it } from "vitest";
import type { Observable } from "rxjs";
import {
  CollectionChangedMessage,
  ComponentVM,
  CompositeVM,
  GroupVM,
  MessageHub,
  RxDispatcher,
} from "../../src/index.js";
import type { CollectionChangedEvent } from "../../src/index.js";

const TRANSACTION = /membership transaction is already in progress/;

interface Container {
  readonly collectionChanged: Observable<CollectionChangedEvent>;
  construct(): void;
  add(child: ComponentVM): void;
  remove(child: ComponentVM): boolean;
  removeAt(index: number): void;
  clear(): void;
  move(fromIndex: number, toIndex: number): void;
  batchUpdate(): { dispose(): void };
  snapshot(): readonly ComponentVM[];
}

type Kind = "composite" | "group";

function harness(kind: Kind, autoConstructOnAdd: boolean) {
  const hub = new MessageHub();
  const dispatcher = RxDispatcher.immediate();
  const child = (name: string, onConstruct: () => void = () => {}): ComponentVM =>
    ComponentVM.builder().name(name).services(hub, dispatcher).onConstruct(onConstruct).build();
  const container = (members: readonly ComponentVM[]): Container =>
    kind === "composite"
      ? CompositeVM.builder<ComponentVM>()
          .name("p")
          .services(hub, dispatcher)
          .children(() => members)
          .autoConstructOnAdd(autoConstructOnAdd)
          .build()
      : GroupVM.builder<ComponentVM>()
          .name("g")
          .services(hub, dispatcher)
          .children(() => members)
          .autoConstructOnAdd(autoConstructOnAdd)
          .build();
  return { hub, child, container };
}

/** The collection hub messages that `sender` publishes, in arrival order. */
function watchHub(hub: MessageHub, sender: Container): CollectionChangedMessage<unknown>[] {
  const messages: CollectionChangedMessage<unknown>[] = [];
  hub.messages.subscribe((message) => {
    if (message instanceof CollectionChangedMessage && message.sender === sender) {
      messages.push(message);
    }
  });
  return messages;
}

/** Applies hub messages in arrival order to a copy of `initial`: a mirror of the container. */
function replay(
  initial: readonly ComponentVM[],
  messages: readonly CollectionChangedMessage<unknown>[],
): ComponentVM[] {
  const mirror = [...initial];
  for (const message of messages) {
    const items = message.newItems as readonly ComponentVM[];
    switch (message.action) {
      case "add":
        mirror.splice(message.newIndex, 0, ...items);
        break;
      case "remove":
        mirror.splice(message.oldIndex, message.oldItems.length);
        break;
      case "move": {
        const [moved] = mirror.splice(message.oldIndex, 1);
        if (moved !== undefined) mirror.splice(message.newIndex, 0, moved);
        break;
      }
      case "reset":
        mirror.length = 0;
        break;
      default:
        throw new Error(`unexpected collection action ${String(message.action)}`);
    }
  }
  return mirror;
}

interface OuterCase {
  readonly mutator: string;
  readonly run: (c: Container, x: ComponentVM) => void;
  /** The local event and hub action the outer change publishes. */
  readonly action: string;
  /** The container's members after the outer change, given X, Y and W. */
  readonly after: (x: ComponentVM, y: ComponentVM, w: ComponentVM) => readonly ComponentVM[];
}

const MOVE_CASE: OuterCase = {
  mutator: "Move",
  run: (c) => {
    c.move(0, 2);
  },
  action: "move",
  after: (x, y, w) => [y, w, x],
};

const GROUP_CASES: readonly OuterCase[] = [
  {
    mutator: "Remove",
    run: (c, x) => {
      c.remove(x);
    },
    action: "remove",
    after: (_x, y, w) => [y, w],
  },
  {
    mutator: "RemoveAt",
    run: (c) => {
      c.removeAt(0);
    },
    action: "remove",
    after: (_x, y, w) => [y, w],
  },
  {
    mutator: "Clear",
    run: (c) => {
      c.clear();
    },
    action: "reset",
    after: () => [],
  },
  MOVE_CASE,
];

/**
 * The outer change refuses a nested Remove from its own first event. The
 * nested call fails with the transaction error and changes nothing, the hub
 * carries the outer message only, and a mirror of the hub ends equal to the
 * container.
 */
function refusesNestedRemove(kind: Kind, outerCases: readonly OuterCase[]): void {
  it.each(outerCases)("refuses a nested Remove from the $mutator subscriber", (outer) => {
    const { hub, child, container } = harness(kind, false);
    const x = child("x");
    const y = child("y");
    const w = child("w");
    const c = container([x, y, w]);
    c.construct();
    const initial = [...c.snapshot()];
    const messages = watchHub(hub, c);

    const local: string[] = [];
    const refused: unknown[] = [];
    let nested = false;
    c.collectionChanged.subscribe((event) => {
      local.push(event.action);
      if (nested) return;
      nested = true;
      try {
        c.remove(w);
        refused.push(null);
      } catch (error) {
        refused.push(error);
      }
    });

    outer.run(c, x);

    expect(refused).toHaveLength(1);
    expect(refused[0]).toBeInstanceOf(Error);
    expect((refused[0] as Error).message).toMatch(TRANSACTION);
    expect(local).toEqual([outer.action]);
    expect(c.snapshot()).toEqual(outer.after(x, y, w));
    expect(messages.map((message) => message.action)).toEqual([outer.action]);
    expect(replay(initial, messages)).toEqual([...c.snapshot()]);

    // The transaction is released afterwards, so a later change succeeds.
    const z = child("z");
    c.add(z);
    expect(c.snapshot()).toEqual([...outer.after(x, y, w), z]);
  });
}

/**
 * A batch with one mutation completes while a membership transaction is open,
 * and its Reset waits for that transaction. The Reset then publishes under the
 * transaction, so a nested structural call from its subscriber is refused.
 *
 * A Move publishes only at batch depth zero, and a batch with a pending
 * mutation is open, so no batch can complete inside a Move publication. The
 * deferral is therefore exercised through the transaction of an add: the
 * added child's construct hook (auto-construct-on-add) completes the batch.
 */
function batchResetWaitsForTransaction(kind: Kind): void {
  it("publishes a batch Reset after the open transaction publishes", () => {
    const { hub, child, container } = harness(kind, true);
    const x = child("x");
    const y = child("y");
    const w = child("w");
    const c = container([x, y, w]);
    c.construct();
    const messages = watchHub(hub, c);

    const batch = c.batchUpdate();
    c.move(0, 2);
    const local: string[] = [];
    const refused: unknown[] = [];
    c.collectionChanged.subscribe((event) => {
      local.push(event.action);
      if (event.action !== "reset") return;
      try {
        c.remove(w);
        refused.push(null);
      } catch (error) {
        refused.push(error);
      }
    });

    c.add(child("v", () => batch.dispose()));

    expect(local).toEqual(["add", "reset"]);
    expect(messages.map((message) => message.action)).toEqual(["add", "reset"]);
    expect(c.snapshot()).toHaveLength(4);
    expect(refused).toHaveLength(1);
    expect((refused[0] as Error).message).toMatch(TRANSACTION);
  });

  it("raises a batch Reset under the membership transaction when none is open", () => {
    const { hub, container, child } = harness(kind, false);
    const x = child("x");
    const y = child("y");
    const w = child("w");
    const c = container([x, y, w]);
    c.construct();
    const messages = watchHub(hub, c);

    const batch = c.batchUpdate();
    c.removeAt(0);
    const refused: unknown[] = [];
    c.collectionChanged.subscribe((event) => {
      if (event.action !== "reset") return;
      try {
        c.remove(w);
        refused.push(null);
      } catch (error) {
        refused.push(error);
      }
    });
    batch.dispose();

    expect(messages.map((message) => message.action)).toEqual(["reset"]);
    expect(refused).toHaveLength(1);
    expect((refused[0] as Error).message).toMatch(TRANSACTION);
    expect(c.snapshot()).toEqual([y, w]);
  });
}

describe("GRP-018", () => {
  refusesNestedRemove("group", GROUP_CASES);
  batchResetWaitsForTransaction("group");
});

describe("COMP-055", () => {
  refusesNestedRemove("composite", [MOVE_CASE]);
  batchResetWaitsForTransaction("composite");
});
