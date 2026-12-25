// Native nodes of the library classes that are no view-model (R15.1) and state first (R15.2), with native tracking on
// (proposal §7.1). One row per property of the native-node table, each with its own computed, so that a combined read
// cannot hide a missing commit; then the class-specific commits, the disposal, and the prototype cases state L280 and
// fix-r2 L369, ported.
import { type Observable, skip, Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import {
  AsyncRelayCommand,
  ChangeSet,
  ChoiceState,
  ComponentVM,
  CompositeVM,
  DerivedProperty,
  DiscriminatorVM,
  ExpandableState,
  FilteredCompositeVM,
  fromOne,
  HierarchicalVM,
  KeyedServicedObservableCollection,
  type MessageHub,
  ModalVM,
  ObservableDictionary,
  ObservableList,
  PagedComposition,
  SearchableState,
  SelectionSet,
  ServicedObservableCollection,
  type TokenPage,
  TokenPagedComposition,
  TreeSelection,
} from "../../../src/index.js";
import { NotificationHub } from "../../../src/notifications/index.js";
import { ConfirmationVM } from "../../../src/notifications/confirmationVM.js";
import { Notification, NotificationReaction, NotificationType } from "../../../src/notifications/notification.js";
import { NotificationVM } from "../../../src/notifications/notificationVM.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { change, computed, invalidate, observable } from "../../../src/reactive/helpers.js";
import { nodeNamesForTests, setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { read } from "../../../src/reactive/read.js";
import { withUnhandledErrors } from "../../support/helpers.js";
import { FakeScheduler } from "../notifications/fakeScheduler.js";
import { tick } from "./support.js";
import { base, hubLog, Recorder, type Services, services, Source, useNativeTracking, type Watch, watch } from "./vmSupport.js";

useNativeTracking();

/** One property of the table: how to read it, the class's own stream, and steps that each change it once. */
interface Followed {
  readonly read: () => unknown;
  readonly stream: Observable<unknown>;
  readonly steps: readonly (() => unknown)[];
  /** The value after each step. */
  readonly values: readonly unknown[];
}

function text(values: Iterable<unknown>): string {
  return [...values].join(",");
}

function expansion(): { state: ExpandableState; steps: (() => void)[] } {
  const state = new ExpandableState();
  return {
    state,
    steps: [() => state.expand(), () => state.collapse(), () => state.toggleExpansion(), () => state.setExpanded(false)],
  };
}

/** The steps of a list of "a", "b": a push, a pop, a replacement, a removal, and a clear. */
function listSteps(list: {
  push(item: string): void;
  pop(): string | undefined;
  replace(index: number, item: string): void;
  remove(item: string): boolean;
  clear(): void;
}): (() => unknown)[] {
  return [() => list.push("c"), () => list.pop(), () => list.replace(0, "x"), () => list.remove("x"), () => list.clear()];
}
const LIST_ITEMS = ["a,b,c", "a,b", "x,b", "b", ""];

function observableList(): ObservableList<string> {
  const list = new ObservableList<string>();
  list.push("a");
  list.push("b");
  return list;
}

function serviced(): ServicedObservableCollection<string> {
  const list = new ServicedObservableCollection<string>();
  list.push("a");
  list.push("b");
  return list;
}

function keyed(): KeyedServicedObservableCollection<string, string> {
  const list = new KeyedServicedObservableCollection<string, string>({ keyOf: (item) => item });
  list.push("a");
  list.push("b");
  return list;
}

function dictionary(): ObservableDictionary<string, number, string> {
  const map = new ObservableDictionary<string, number, string>();
  map.set("a", 1, "a1");
  return map;
}

function pager(): PagedComposition<string> {
  return new PagedComposition<string>(["a", "b", "c", "d", "e"], 2);
}

/** A view over rows "a" and "b", and `add`, which adds a row to its source. */
function filtered(): { list: CompositeVM<ComponentVM>; view: FilteredCompositeVM<ComponentVM>; add: (name: string) => void } {
  const s = services();
  const list = new CompositeVM<ComponentVM>(base(s, "list"));
  const add = (name: string): void => list.add(new ComponentVM(base(s, name)));
  add("a");
  add("b");
  return { list, view: new FilteredCompositeVM(list), add };
}

function names(rows: Iterable<ComponentVM>): string {
  return text([...rows].map(({ name }) => name));
}

class Tree extends HierarchicalVM<string, Tree> {
  constructor(s: Services, name: string) {
    super({ ...base(s, name), model: name, childrenFactory: () => [] });
  }
}

/** A selection over a root with one child, both on `hub`. */
function treeSelection(): { hub: MessageHub; root: Tree; child: Tree; selection: TreeSelection<Tree> } {
  const s = services();
  const root = new Tree(s, "root");
  const child = new Tree(s, "child");
  root.addChild(child);
  return { hub: s.hub, root, child, selection: new TreeSelection(root) };
}

const ROWS: Readonly<Record<string, () => Followed>> = {
  "FilteredCompositeVM.visible": () => {
    const { list, view, add } = filtered();
    let hidden = "a";
    return {
      read: () => names(view.visible),
      stream: view.collectionChanged,
      steps: [
        () => add("c"),
        () => view.setPredicate((row) => row.name !== hidden),
        () => view.setComparer((x, y) => y.name.localeCompare(x.name)),
        () => {
          hidden = "b";
          view.refresh();
        },
        () => list.removeAt(0),
      ],
      values: ["a,b,c", "b,c", "c,b", "c,a", "c"],
    };
  },
  "FilteredCompositeVM.visibleCount": () => {
    const { view, add } = filtered();
    return { read: () => view.visibleCount, stream: view.changed, steps: [() => add("c"), () => view.setPredicate(() => false)], values: [3, 0] };
  },
  "FilteredCompositeVM iteration": () => {
    const { view, add } = filtered();
    return { read: () => names(view), stream: view.changed, steps: [() => add("c"), () => view.setPredicate(() => false)], values: ["a,b,c", ""] };
  },
  "FilteredCompositeVM.current": () => {
    const { list, view } = filtered();
    return {
      read: () => view.current?.name ?? null,
      stream: view.changed,
      steps: [
        () => view.moveToNextVisible(),
        () => view.setCurrent(null),
        () => view.refresh(), // snaps to the first item
        () => view.moveToLastVisible(),
        () => view.moveToPreviousVisible(),
        () => list.removeAt(0),
      ],
      values: ["b", null, "a", "b", "a", "b"],
    };
  },
  "TreeSelection.current": () => {
    const { root, child, selection } = treeSelection();
    return {
      read: () => selection.current?.name ?? null,
      stream: selection.currentChanged,
      steps: [
        () => selection.select(child),
        () => selection.select(root),
        () => selection.clear(),
        () => selection.select(child),
        () => child.dispose(), // the node leaves the tree
      ],
      values: ["child", "root", null, "child", null],
    };
  },
  "ModalVM.isDismissed": () => {
    const modal = new ModalVM("cancelled");
    return { read: () => modal.isDismissed, stream: modal.dismissed, steps: [() => modal.dismiss("ok")], values: [true] };
  },
  "ModalVM.result": () => {
    const modal = new ModalVM("cancelled");
    return { read: () => modal.result, stream: modal.dismissed, steps: [() => modal.dispose()], values: ["cancelled"] };
  },
  "ExpandableState.isExpanded": () => {
    const { state, steps } = expansion();
    return { read: () => state.isExpanded, stream: state.isExpandedChanged, steps, values: [true, false, true, false] };
  },
  "ExpandableState.canExpand()": () => {
    const { state, steps } = expansion();
    return { read: () => state.canExpand(), stream: state.isExpandedChanged, steps, values: [false, true, false, true] };
  },
  "ExpandableState.canCollapse()": () => {
    const { state, steps } = expansion();
    return { read: () => state.canCollapse(), stream: state.isExpandedChanged, steps, values: [true, false, true, false] };
  },
  "DiscriminatorVM.activeKey": () => {
    const tabs = new DiscriminatorVM("a");
    return {
      read: () => tabs.activeKey,
      stream: tabs.activeChanged,
      steps: [() => tabs.setActiveKey("b"), () => tabs.modalOpen("m"), () => tabs.modalClose()],
      values: ["b", "m", "b"],
    };
  },
  "DiscriminatorVM.isActive()": () => {
    const tabs = new DiscriminatorVM("a");
    return {
      read: () => tabs.isActive("a"),
      stream: tabs.activeChanged,
      steps: [() => tabs.setActiveKey("b"), () => tabs.setActiveKey("a")],
      values: [false, true],
    };
  },
  "DiscriminatorVM.modalDepth": () => {
    const tabs = new DiscriminatorVM("a");
    return {
      read: () => tabs.modalDepth,
      stream: tabs.activeChanged,
      steps: [
        () => tabs.modalOpen("m"),
        () => tabs.modalOpen("m"), // the key stays, so activeChanged is silent
        () => tabs.modalClose(),
        () => tabs.clearModals(),
        () => tabs.modalOpen("n"),
        () => tabs.setActiveKey("n"), // empties the modal stack, and the key stays
      ],
      values: [1, 2, 1, 0, 1, 0],
    };
  },
  "DerivedProperty.value": () => {
    const source = new Subject<number>();
    const property = fromOne(source, (n) => n * 10);
    source.next(1);
    return {
      read: () => property.value,
      stream: property.valueChanged,
      steps: [() => source.next(2), () => source.next(3)],
      values: [20, 30],
    };
  },
  "SearchableState.searchTerm": () => {
    const search = new SearchableState({ items: () => ["a"], predicate: () => true, debounceMs: 0 });
    return {
      read: () => search.searchTerm,
      stream: search.filtered,
      steps: [() => (search.searchTerm = "x"), () => (search.searchTerm = "xy")],
      values: ["x", "xy"],
    };
  },
  "PagedComposition.pageSize": () => {
    const pages = pager();
    return {
      read: () => pages.pageSize,
      stream: pages.propertyChanged,
      steps: [() => (pages.pageSize = 3), () => (pages.pageSize = 0)],
      values: [3, 0],
    };
  },
  "PagedComposition.isPagingEnabled": () => {
    const pages = pager();
    return {
      read: () => pages.isPagingEnabled,
      stream: pages.propertyChanged,
      steps: [() => (pages.pageSize = 0), () => (pages.pageSize = 1)],
      values: [false, true],
    };
  },
  "PagedComposition.pageCount": () => {
    const items = ["a", "b", "c"];
    const pages = new PagedComposition(() => items, 2);
    return {
      read: () => pages.pageCount,
      stream: pages.propertyChanged,
      steps: [
        () => (pages.pageSize = 1),
        () => {
          items.pop();
          pages.refresh();
        },
      ],
      values: [3, 2],
    };
  },
  "PagedComposition.currentPageIndex": () => {
    const items = ["a", "b", "c", "d", "e"];
    const pages = new PagedComposition(() => items, 2);
    return {
      read: () => pages.currentPageIndex,
      stream: pages.propertyChanged,
      steps: [
        () => pages.moveToLastPage(),
        () => pages.moveToPreviousPage(),
        () => pages.moveToNextPage(),
        () => pages.moveToFirstPage(),
        () => (pages.currentPageIndex = 2),
        () => (pages.pageSize = 3), // clamps the index
        () => {
          items.length = 1;
          pages.refresh(); // clamps the index
        },
      ],
      values: [2, 1, 2, 0, 2, 1, 0],
    };
  },
  "PagedComposition.items": () => {
    const items = ["a", "b", "c", "d", "e"];
    const pages = new PagedComposition(() => items, 2);
    return {
      read: () => text(pages.items),
      stream: pages.propertyChanged,
      steps: [
        () => pages.moveToNextPage(),
        () => (pages.pageSize = 1),
        () => {
          items[1] = "x";
          pages.refresh();
        },
      ],
      values: ["c,d", "b", "x"],
    };
  },
  "PagedComposition.count": () => {
    const pages = pager();
    return {
      read: () => pages.count,
      stream: pages.propertyChanged,
      steps: [() => pages.moveToLastPage(), () => (pages.pageSize = 5)],
      values: [1, 5],
    };
  },
  "ServicedObservableCollection.length": () => {
    const list = serviced();
    return { read: () => list.length, stream: list.collectionChanged, steps: [() => list.push("c"), () => list.clear()], values: [3, 0] };
  },
  "ServicedObservableCollection.at()": () => {
    const list = serviced();
    return { read: () => list.at(0), stream: list.collectionChanged, steps: [() => list.setAt(0, "x"), () => list.move(1, 0)], values: ["x", "b"] };
  },
  "ServicedObservableCollection.toArray()": () => {
    const list = serviced();
    return { read: () => text(list.toArray()), stream: list.collectionChanged, steps: listSteps(list), values: LIST_ITEMS };
  },
  "ServicedObservableCollection.snapshot()": () => {
    const list = serviced();
    return {
      read: () => text(list.snapshot()),
      stream: list.collectionChanged,
      steps: [() => list.splice(0, 1, "x", "y"), () => list.replaceAll(["z"]), () => list.removeAt(0)],
      values: ["x,y,b", "z", ""],
    };
  },
  "ServicedObservableCollection iteration": () => {
    const list = serviced();
    return { read: () => text(list), stream: list.collectionChanged, steps: listSteps(list), values: LIST_ITEMS };
  },
  "KeyedServicedObservableCollection.length": () => {
    const list = keyed();
    return { read: () => list.length, stream: list.collectionChanged, steps: [() => list.upsert("c"), () => list.clear()], values: [3, 0] };
  },
  "KeyedServicedObservableCollection.at()": () => {
    const list = keyed();
    return { read: () => list.at(0), stream: list.collectionChanged, steps: [() => list.setAt(0, "x"), () => list.move(1, 0)], values: ["x", "b"] };
  },
  "KeyedServicedObservableCollection.get()": () => {
    const list = new KeyedServicedObservableCollection<string, { id: string; n: number }>({ keyOf: (item) => item.id });
    list.push({ id: "a", n: 1 });
    return {
      read: () => list.get("a")?.n,
      stream: list.collectionChanged,
      steps: [() => list.upsert({ id: "a", n: 2 }), () => list.delete("a")],
      values: [2, undefined],
    };
  },
  "KeyedServicedObservableCollection.has()": () => {
    const list = keyed();
    return { read: () => list.has("c"), stream: list.collectionChanged, steps: [() => list.push("c"), () => list.pop()], values: [true, false] };
  },
  "KeyedServicedObservableCollection.toArray()": () => {
    const list = keyed();
    return { read: () => text(list.toArray()), stream: list.collectionChanged, steps: listSteps(list), values: LIST_ITEMS };
  },
  "KeyedServicedObservableCollection.snapshot()": () => {
    const list = keyed();
    return {
      read: () => text(list.snapshot()),
      stream: list.collectionChanged,
      steps: [() => list.splice(0, 1, "x", "y"), () => list.replaceAll(["z"]), () => list.removeAt(0)],
      values: ["x,y,b", "z", ""],
    };
  },
  "KeyedServicedObservableCollection iteration": () => {
    const list = keyed();
    return { read: () => text(list), stream: list.collectionChanged, steps: listSteps(list), values: LIST_ITEMS };
  },
  "ObservableList.length": () => {
    const list = observableList();
    return { read: () => list.length, stream: list.itemAdded, steps: [() => list.push("c"), () => list.insert(0, "d")], values: [3, 4] };
  },
  "ObservableList.at()": () => {
    const list = observableList();
    return { read: () => list.at(0), stream: list.itemReplaced, steps: [() => list.replace(0, "x"), () => list.replace(0, "y")], values: ["x", "y"] };
  },
  "ObservableList.toArray()": () => {
    const list = observableList();
    return { read: () => text(list.toArray()), stream: list.collectionChanged, steps: listSteps(list), values: LIST_ITEMS };
  },
  "ObservableList iteration": () => {
    const list = observableList();
    return {
      read: () => text(list),
      stream: list.reset,
      steps: [() => list.replaceAll(["x", "y"]), () => list.clear()],
      values: ["x,y", ""],
    };
  },
  "ObservableDictionary.size": () => {
    const map = dictionary();
    return { read: () => map.size, stream: map.itemAdded, steps: [() => map.add("b", 2, "b2"), () => map.set("c", 3, "c3")], values: [2, 3] };
  },
  "ObservableDictionary.get()": () => {
    const map = dictionary();
    return { read: () => map.get("a", 1), stream: map.itemReplaced, steps: [() => map.set("a", 1, "x"), () => map.set("a", 1, "y")], values: ["x", "y"] };
  },
  "ObservableDictionary.has()": () => {
    const map = dictionary();
    return { read: () => map.has("a", 1), stream: map.itemRemoved, steps: [() => map.delete("a", 1)], values: [false] };
  },
  "ObservableDictionary.tryGetValue()": () => {
    const map = dictionary();
    return { read: () => map.tryGetValue("a", 1).found, stream: map.reset, steps: [() => map.clear()], values: [false] };
  },
  "ObservableDictionary iteration": () => {
    const map = dictionary();
    return {
      read: () => text([...map].map((entry) => entry[2])),
      stream: map.itemAdded,
      steps: [() => map.add("b", 2, "b2"), () => map.add("c", 2, "c2")],
      values: ["a1,b2", "a1,b2,c2"],
    };
  },
  "ObservableDictionary.keys1": () => {
    const map = dictionary();
    return { read: () => text(map.keys1), stream: map.keys1.itemAdded, steps: [() => map.add("b", 1, "b1"), () => map.add("c", 1, "c1")], values: ["a,b", "a,b,c"] };
  },
  "ObservableDictionary.keys2": () => {
    const map = dictionary();
    return {
      read: () => map.keys2.length,
      stream: map.keys2.collectionChanged,
      steps: [() => map.add("a", 2, "a2"), () => map.delete("a", 1), () => map.clear()],
      values: [2, 1, 0],
    };
  },
  "SelectionSet.items": () => {
    const set = new SelectionSet<string>();
    return {
      read: () => text(set.items),
      stream: set.changed,
      steps: [
        () => set.add("a"),
        () => set.toggle("b"),
        () => set.toggle("a"),
        () => set.addRange(["c", "d"]),
        () => set.replace(["d", "e"]),
        () => set.retain((key) => key === "e"),
        () => set.remove("e"),
      ],
      values: ["a", "a,b", "b", "b,c,d", "d,e", "e", ""],
    };
  },
  "SelectionSet.count": () => {
    const set = new SelectionSet<string>();
    return { read: () => set.count, stream: set.changed, steps: [() => set.addRange(["a", "b"]), () => set.clear()], values: [2, 0] };
  },
  "SelectionSet.contains()": () => {
    const set = new SelectionSet<string>();
    return { read: () => set.contains("a"), stream: set.changed, steps: [() => set.add("a"), () => set.remove("a")], values: [true, false] };
  },
  "ChoiceState.current": () => {
    const choice = new ChoiceState(["a", "b", "c"]);
    return {
      read: () => choice.current,
      stream: choice.currentChanged,
      steps: [() => choice.select("b"), () => choice.selectCommand.execute("c"), () => choice.select("a")],
      values: ["b", "c", "a"],
    };
  },
  "ChoiceState.options": () => {
    const choice = new ChoiceState(["a", "b"]);
    return {
      read: () => text(choice.options.filter(({ isCurrent }) => isCurrent).map(({ label }) => label)),
      stream: choice.currentChanged,
      steps: [() => choice.select("b"), () => choice.select("a")],
      values: ["b", "a"],
    };
  },
  "ChangeSet.count": () => {
    const changes = new ChangeSet<string>();
    return {
      read: () => changes.count,
      stream: changes.pending,
      steps: [() => changes.markAdded("a"), () => changes.markChanged("b"), () => changes.markRemoved("a"), () => changes.take()],
      values: [1, 2, 1, 0],
    };
  },
  "ChangeSet.isEmpty": () => {
    const changes = new ChangeSet<string>();
    return { read: () => changes.isEmpty, stream: changes.pending, steps: [() => changes.markRemoved("a"), () => changes.take()], values: [false, true] };
  },
};

describe("one native node per property of the table (R15.1, R15.2)", () => {
  it.each(Object.entries(ROWS))("%s is announced once per change, and an observer of the class's stream reads it fresh", (_, make) => {
    const s = services();
    const subject = make();
    let watched: Watch | undefined;
    const stale: unknown[] = [];
    let observed = 0;
    // Subscribed first, so nothing of the graph has run when it is called.
    subject.stream.subscribe(() => {
      if (watched === undefined) return;
      observed += 1;
      if (!Object.is(watched.value, subject.read())) stale.push(watched.value);
    });
    const { vm, announced } = watch(s, subject.read);
    watched = vm;

    subject.steps.forEach((step, index) => {
      step();
      expect(announced.splice(0)).toEqual([subject.values[index]]);
    });
    expect(stale).toEqual([]);
    expect(observed).toBeGreaterThan(0);
  });
});

describe("the publication hold (R15.2)", () => {
  it.each(Object.entries(ROWS))("%s: a write by an observer is announced after the class's own messages", (_, make) => {
    const s = services();
    const subject = make();
    const other = new Source(s, "other");
    const log: string[] = [];
    subject.stream.subscribe(() => (other.n += 1));
    subject.stream.subscribe(() => log.push("own"));
    s.hub.messages.subscribe(() => log.push("other"));

    let published = 0;
    for (const step of subject.steps) {
      step();
      const steps = log.splice(0);
      published += steps.length;
      // Each write is announced, and none before the last message of the class.
      expect(steps).toEqual([...steps].sort((a, b) => (a === b ? 0 : a === "own" ? -1 : 1)));
    }
    expect(published).toBeGreaterThan(0);
  });

  it("R15.2 a batch exit, a search source pulse and a modal dismissal hold the drain too", () => {
    const list = observableList();
    const pulse = new Subject<void>();
    const search = new SearchableState({ items: () => ["a"], predicate: () => true, sourceChanges: pulse });
    const modal = new ModalVM("cancelled");
    const publications: (readonly [stream: Observable<unknown>, step: () => void])[] = [
      [list.reset, () => list.withBatch(() => list.push("c"))],
      [search.filtered.pipe(skip(1)), () => pulse.next()],
      [modal.dismissed, () => modal.dismiss("ok")],
    ];
    for (const [stream, step] of publications) {
      const s = services();
      const other = new Source(s, "other");
      const log: string[] = [];
      stream.subscribe(() => (other.n += 1));
      stream.subscribe(() => log.push("own"));
      s.hub.messages.subscribe(() => log.push("other"));
      step();
      expect(log).toEqual(["own", "other"]);
    }
  });

  it("R15.2 inside an active drain an inner publication settles nothing early: a batch stays one write", () => {
    const s = services();
    const list = observableList();
    const inner = observableList();
    const length = watch(s, () => list.length);
    const first = new Source(s, "first");
    const second = new Source(s, "second");
    s.hub.messages.subscribe((message) => {
      if (message.sender !== first) return;
      second.n = 2; // queued behind this delivery
      list.withBatch(() => {
        list.push("c");
        inner.push("x");
        list.push("d");
      });
    });

    first.n = 2;
    expect(length.announced).toEqual([4]);
  });

  it("R15.2 a drain settles nothing early: the computed of an open container batch is announced after the batch's reset", () => {
    const s = services();
    const rows = new CompositeVM<ComponentVM>(base(s, "rows"));
    const list = observableList();
    const trigger = observableList();
    const other = new Source(s, "other");
    watch(s, () => rows.count, "total");
    trigger.itemAdded.subscribe(() => {
      other.n += 1;
      rows.add(new ComponentVM(base(s, "row")));
    });
    const log = hubLog(s.hub);

    list.withBatch(() => {
      const batch = rows.batchUpdate();
      trigger.push("x");
      batch.dispose();
    });
    expect(log).toEqual(["other.n", "rows:reset", "total.value"]);
  });

  it("R15.2, R9.8 a flush settles nothing early: a container's computed is announced after its own collection message", () => {
    const s = services();
    class Rows extends CompositeVM<ComponentVM> {
      declare n: number;
      constructor() {
        super(base(s, "rows"));
        observable(this, { n: 0 });
        computed(this, "total");
      }
      get total(): number {
        return this.count;
      }
    }
    const rows = new Rows();
    activate(rows);
    const first = new Source(s, "first");
    const log = hubLog(s.hub);
    s.hub.messages.subscribe((message) => {
      if (message.sender !== first) return;
      rows.n = 1; // queued: a drain is active
      rows.add(new ComponentVM(base(s, "row")));
    });

    first.n = 2;
    expect(log).toEqual(["first.n", "rows.n", "rows:add", "rows.total"]);
  });

  it("R15.2 a computed that an observer of the mutation read already is announced once when the mutation returns", () => {
    const s = services();
    const list = observableList();
    const length = watch(s, () => list.length);
    const seen: unknown[] = [];
    list.itemAdded.subscribe(() => seen.push(length.vm.value));

    list.push("c");
    expect(seen).toEqual([3]);
    expect(length.announced).toEqual([3]);
  });

  it("R7.2 a value that returns to what the last settle announced is not announced again, also while announcements wait", () => {
    const s = services();
    const list = observableList();
    const vm = new Source(s, "vm");
    const other = new Source(s, "other");
    let changed = false;
    s.hub.messages.subscribe((message) => {
      if (message.sender !== vm || changed) return;
      changed = true;
      list.push("c");
      other.n += 1; // settles 3
      list.push("d");
      other.n += 1; // settles 4: two announcements wait
      list.pop();
    });
    const length = watch(s, () => list.length);
    let pushed = false;
    length.vm.propertyChanged.subscribe(() => {
      if (!pushed) list.push("e"); // back to 4, before the second announcement
      pushed = true;
    });

    list.withBatch(() => {
      vm.n = 2;
    });
    expect(length.announced).toEqual([3, 4]);
  });

  it.each<[string, (vm: ComponentVM, list: ObservableList<string>, fn: () => void) => void]>([
    ["a list batch", (_, list, fn) => list.withBatch(fn)],
    ["a change scope", (vm, _, fn) => void change(vm, fn)],
  ])("R7.2, R15.2 a change that is undone in the same scope announces nothing, also when the scope read it: %s", (_, scope) => {
    const s = services();
    const list = observableList();
    const length = watch(s, () => list.length);
    const seen: unknown[] = [];
    const undo = (): void => {
      scope(length.vm, list, () => {
        list.push("tmp");
        seen.push(length.vm.value);
        list.pop();
      });
    };

    undo();
    expect(length.announced).toEqual([]);
    // An observer that does this at each announcement ends.
    s.hub.messages.subscribe((message) => {
      if (message.sender === length.vm && seen.length < 20) undo();
    });
    list.push("c");
    expect(length.announced).toEqual([3]);
    expect(seen).toEqual([3, 4]);
  });

  it.each([true, false])("R7.2, R9.3 an observer that replaces a row in a change scope runs once (another view reads meanwhile: %s)", (view) => {
    const s = services();
    const rows = new CompositeVM<ComponentVM>(base(s, "rows"));
    const row = (): ComponentVM => new ComponentVM(base(s, "row"));
    rows.add(row());
    const title = watch(s, () => `${String(rows.count)} rows`, "title");
    const seen: unknown[] = [];
    if (view) {
      s.hub.messages.subscribe((message) => {
        if (message.sender === rows) seen.push(title.vm.value);
      });
    }
    let runs = 0;
    let busy = false;
    title.vm.propertyChanged.subscribe(() => {
      if (busy || runs === 20) return; // the cap ends the program when the observer would run without end
      busy = true;
      runs += 1;
      change(title.vm, () => {
        rows.removeAt(rows.count - 1);
        rows.add(row());
      });
      busy = false;
    });

    rows.add(row());
    expect(runs).toBe(1);
    expect(title.announced).toEqual(["2 rows"]);
    expect(seen).toEqual(view ? ["2 rows", "1 rows", "2 rows"] : []);
  });
});

describe("class-specific commits (R15.2)", () => {
  it("R15.1 state L280 a computed over an ExpandableState that it reads directly is announced after the expansion", () => {
    const s = services();
    const expansion = new ExpandableState(false);
    class Item extends ComponentVM {
      constructor() {
        super(base(s, "item"));
        computed(this, "open");
      }
      get open(): boolean {
        return expansion.isExpanded;
      }
    }
    activate(new Item());
    const rec = new Recorder(s.hub);

    expansion.expand();
    expect(rec.hubNames()).toEqual(["item.open"]);
  });

  it.each([
    ["read()", (state: ExpandableState) => read(state, "isExpanded")],
    ["a direct read", (state: ExpandableState) => state.isExpanded],
  ])("R15.2 fix-r2 L369 an expansion change commits before its stream delivers, through %s", (_, open) => {
    const s = services();
    const expansion = new ExpandableState(false);
    const seen: unknown[] = [];
    let item: Watch | undefined;
    expansion.isExpandedChanged.subscribe(() => seen.push(item?.value));
    item = watch(s, () => open(expansion)).vm;

    expansion.expand();
    expansion.collapse();
    expect(seen).toEqual([true, false]);
  });

  it("R15.2 each dictionary mutation is one write with its key views, settled after the dictionary's own messages", () => {
    const s = services();
    const map = new ObservableDictionary<string, number, string>(s.hub);
    const log: string[] = [];
    const all = watch(s, () => `${text([...map].map((entry) => entry[2]))}/${text(map.keys1)}/${text(map.keys2)}`);
    map.keys2.collectionChanged.subscribe(() => log.push("keys2"));
    map.keys1.collectionChanged.subscribe(() => log.push("keys1"));
    map.itemAdded.subscribe(() => log.push("local"));
    map.itemReplaced.subscribe(() => log.push("local"));
    map.itemRemoved.subscribe(() => log.push("local"));
    map.reset.subscribe(() => log.push("local"));
    s.hub.messages.subscribe((message) => log.push(message.sender === map ? "hub" : "value"));
    const steps: (readonly [step: () => unknown, log: readonly string[], value: string])[] = [
      [() => map.add("a", 1, "a1"), ["keys2", "keys1", "local", "hub", "value"], "a1/a/1"],
      [() => map.set("a", 1, "x"), ["local", "hub", "value"], "x/a/1"],
      [() => map.delete("a", 1), ["keys2", "keys1", "local", "hub", "value"], "//"],
      [() => map.set("b", 2, "b2"), ["keys2", "keys1", "local", "hub", "value"], "b2/b/2"],
      [() => map.clear(), ["keys2", "keys1", "local", "hub", "value"], "//"],
    ];

    for (const [step, expected, value] of steps) {
      const evaluations = all.vm.evaluations;
      step();
      expect(log.splice(0)).toEqual(expected);
      expect(all.announced.splice(0)).toEqual([value]);
      expect(all.vm.evaluations - evaluations).toBe(1);
    }
  });

  it("R15.2 a dictionary commits its entries before its key views notify", () => {
    const s = services();
    const map = dictionary();
    const seen: unknown[] = [];
    let size: Watch | undefined;
    map.keys2.collectionChanged.subscribe(() => seen.push(size?.value));
    size = watch(s, () => map.size).vm;

    map.add("b", 2, "b2");
    map.delete("a", 1);
    map.clear();
    expect(seen).toEqual([2, 1, 0]);
  });

  it("R15.2 a publication holds the drain: a write by an observer is announced after the class's own messages", () => {
    const s = services();
    const list = new ServicedObservableCollection<string>(s.hub);
    const other = new Source(s, "other");
    const log: string[] = [];
    list.collectionChanged.subscribe(() => (other.n += 1));
    s.hub.messages.subscribe((message) => log.push(message.sender === list ? "list" : "other"));

    list.push("a");
    expect(log).toEqual(["list", "other"]);
  });

  it("R15.2 a mutation inside a list batch keeps reads fresh and settles once, after the batch's reset", () => {
    const s = services();
    const list = observableList();
    const items = watch(s, () => text(list));
    const log: string[] = [];
    list.reset.subscribe(() => log.push(`reset ${String(items.vm.value)}`));
    s.hub.messages.subscribe(() => log.push("announced"));

    list.withBatch(() => {
      list.push("c");
      expect(items.vm.value).toBe("a,b,c");
      list.withBatch(() => list.removeAt(0));
      expect(items.vm.value).toBe("b,c");
      expect(log).toEqual([]);
    });
    expect(log).toEqual(["reset b,c", "announced"]);
    expect(items.announced).toEqual(["b,c"]);
  });

  // The view reads the title only when the hub delivers its announcement. A value that is back at its settled value when
  // the outermost batch closes is not announced again.
  it.each([
    ["inside the list batch, keeps the value it read there", false, "1 rows 2"],
    ["outside the list batch, shows the current value", true, "2 rows 2"],
  ])("R7.2, R9.4 a view that an announcement of a hub batch reaches %s", (_, outside, expected) => {
    const s = services();
    const rows = observableList();
    const filter = new Source(s, "filter");
    const title = watch(s, () => `${String(rows.length)} rows ${String(filter.n)}`);
    const first = (): void => {
      filter.n = 2;
      rows.pop();
    };

    if (outside) {
      s.hub.batch(() =>
        rows.withBatch(() => {
          first();
          rows.push("c");
        }),
      );
    } else {
      rows.withBatch(() => {
        s.hub.batch(first);
        rows.push("c");
      });
    }
    expect(title.announced.at(-1)).toBe(expected);
    expect(title.vm.value).toBe("2 rows 2");
  });

  it("R15.2 a write inside a list batch delivers as it happens, and settles the batch's commits with it", () => {
    const s = services();
    const list = observableList();
    const other = new Source(s, "other");
    const length = watch(s, () => list.length);
    const log = new Recorder(s.hub);

    list.withBatch(() => {
      list.push("c");
      other.n = 2;
      expect(log.hubNames()).toEqual(["other.n", "watch.value"]);
    });
    expect(length.announced).toEqual([3]);
  });

  it("R15.2 a mutation of another list inside a list batch is part of the batch's one write", () => {
    const s = services();
    const list = observableList();
    const other = observableList();
    const both = watch(s, () => list.length + other.length);
    const log: string[] = [];
    list.reset.subscribe(() => log.push("reset"));
    s.hub.messages.subscribe(() => log.push("announced"));

    list.withBatch(() => {
      other.push("c");
      list.push("c");
      other.push("d");
    });
    expect(log).toEqual(["reset", "announced"]);
    expect(both.announced).toEqual([7]);
  });

  it("R15.2 setValue() is one write of the property, and the writes of its action deliver as they happen", () => {
    const s = services();
    const source = new Subject<number>();
    const other = new Source(s, "other");
    const log: string[] = [];
    const property = new DerivedProperty<number>(source, () => true, (value) => {
      source.next(value - 1);
      other.n = value;
      log.push("written");
      source.next(value);
    });
    source.next(0);
    const value = watch(s, () => property.value);
    s.hub.messages.subscribe((message) => log.push(message.sender === other ? "other" : "value"));

    property.setValue(5);
    // The write of `other` settles the change that came before it.
    expect(log).toEqual(["other", "value", "written", "value"]);
    expect(value.announced).toEqual([4, 5]);
  });

  it("R15.2 a throwing batch keeps and announces its mutations", () => {
    const s = services();
    const list = observableList();
    const length = watch(s, () => list.length);

    expect(() =>
      list.withBatch(() => {
        list.push("c");
        throw new Error("batch failed");
      }),
    ).toThrow("batch failed");
    expect(length.announced).toEqual([3]);
  });

  it("R15.2 a re-entrant selection change commits where it is made, before its value is delivered", () => {
    const s = services();
    const set = new SelectionSet<string>();
    const count = watch(s, () => set.count);
    const seen: unknown[] = [];
    set.changed.subscribe((items) => {
      if (items.length === 1) {
        set.add("b");
        seen.push(count.vm.value);
      }
    });

    set.add("a");
    expect(seen).toEqual([2]);
    expect(count.announced).toEqual([2]);
  });

  it("R15.2 a change mark that keeps the number of pending keys commits nothing", () => {
    const s = services();
    const changes = new ChangeSet<string>();
    changes.markAdded("a");
    changes.markChanged("b");
    const count = watch(s, () => changes.count);
    const evaluations = count.vm.evaluations;

    changes.markRemoved("b");
    expect(count.vm.evaluations).toBe(evaluations);
    changes.take();
    expect(count.announced).toEqual([0]);
    changes.take();
    expect(count.vm.evaluations).toBe(evaluations + 1);
  });

  it("R15.1 the pager of an observed list and the list settle once, and a failing source keeps the committed page size", () => {
    const s = services();
    const list = observableList();
    const pages = new PagedComposition(list, 1);
    const count = watch(s, () => pages.pageCount);
    const evaluations = count.vm.evaluations;
    list.push("c");
    expect(count.announced).toEqual([3]);
    expect(count.vm.evaluations - evaluations).toBe(1);

    let fails = false;
    const failing = new PagedComposition(() => {
      if (fails) throw new Error("source failed");
      return ["a"];
    }, 1);
    const size = watch(s, () => failing.pageSize, "size");
    fails = true;
    expect(() => (failing.pageSize = 2)).toThrow("source failed");
    expect(size.announced).toEqual([2]);
  });

  it("R15.2, R16.1 a refresh whose source fails is committed: a computed over the pager fails instead of keeping its value", async () => {
    const errors = captureRxUnhandledErrors();
    const s = services();
    let fails = false;
    const pages = new PagedComposition(() => {
      if (fails) throw new Error("source failed");
      return ["a"];
    }, 1);
    const count = watch(s, () => pages.pageCount);
    fails = true;

    expect(() => pages.refresh()).toThrow("source failed");
    expect(() => count.vm.value).toThrow("source failed");
    await tick();
    expect(errors.map(String)).toContain("Error: source failed"); // R16.3
  });

  it("R15.1, R16.1 a computed over a derived property without a value fails, and the first value announces it", () => {
    const s = services();
    const source = new Subject<number>();
    const property = fromOne(source, (n) => n);
    const value = watch(s, () => property.value);
    expect(() => value.vm.value).toThrow("no value yet");

    source.next(1);
    expect(value.announced).toEqual([1]);
  });

  it("R15.2 a derived property commits before `values` delivers, also its first value, and holds the drain until then", () => {
    const s = services();
    const source = new Subject<number>();
    const property = fromOne(source, (n) => n);
    const value = watch(s, () => property.value);
    const log: unknown[] = [];
    property.values.subscribe((n) => log.push([n, value.vm.value]));
    s.hub.messages.subscribe(() => log.push("announced"));

    source.next(1);
    source.next(2);
    expect(log).toEqual([[1, 1], "announced", [2, 2], "announced"]);
  });

  it("R15.2 a derived property whose source emits inside an evaluation commits when the evaluation returns", () => {
    const s = services();
    const source = new Subject<number>();
    const property = new DerivedProperty<number>(source);
    source.next(1);
    const value = watch(s, () => property.value, "value");
    let next = 1;
    const emitter = watch(
      s,
      () => {
        source.next(next);
        return next;
      },
      "emitter",
    );

    next = 2;
    invalidate(emitter.vm, "value");
    expect(value.vm.value).toBe(2);
    expect(value.announced).toEqual([2]);
  });
});

/** A pager over the pages "a,b", "c" and an empty last page, loaded by hand. */
function tokenPager(): { pages: TokenPagedComposition<string, number>; resolve: (page: TokenPage<string, number>) => Promise<void> } {
  let settle: ((page: TokenPage<string, number>) => void) | undefined;
  const pages = new TokenPagedComposition<string, number>(
    () =>
      new Promise((resolve) => {
        settle = resolve;
      }),
  );
  return {
    pages,
    resolve: async (page) => {
      settle?.(page);
      await tick();
    },
  };
}

describe("TokenPagedComposition (R15.1, R15.2)", () => {
  it("R15.1 items, currentToken and hasMore are each announced once per load, and an observer of each stream reads them fresh", async () => {
    const s = services();
    const { pages, resolve } = tokenPager();
    let watched: Watch[] = [];
    const seen: string[] = [];
    const observe = (): void => void seen.push(watched.map((vm) => String(vm.value)).join("|"));
    pages.collectionChanged.subscribe(observe);
    pages.propertyChanged.subscribe(observe);
    const items = watch(s, () => text(pages.items), "items");
    const token = watch(s, () => pages.currentToken, "token");
    const more = watch(s, () => pages.hasMore, "more");
    watched = [items.vm, token.vm, more.vm];

    void pages.loadMoreCommand.executeAsync();
    await resolve({ items: ["a", "b"], nextToken: 1 });
    expect([items.announced.splice(0), token.announced.splice(0), more.announced.splice(0)]).toEqual([["a,b"], [1], []]);
    expect(seen.splice(0)).toEqual(["a,b|1|true", "a,b|1|true", "a,b|1|true", "a,b|1|true"]);

    // An empty page: no collection event, only the property notifications.
    void pages.loadMoreCommand.executeAsync();
    await resolve({ items: [], nextToken: null });
    expect([items.announced.splice(0), token.announced.splice(0), more.announced.splice(0)]).toEqual([[], [null], [false]]);
    expect(seen.splice(0)).toEqual(["a,b|null|false", "a,b|null|false", "a,b|null|false"]);

    void pages.refreshCommand.executeAsync();
    await resolve({ items: ["x"], nextToken: 5 });
    expect([items.announced, token.announced, more.announced]).toEqual([["x"], [5], [true]]);
  });

  it("R15.2 a load is one publication: a write by an observer is announced after the pager's own messages", async () => {
    const s = services();
    const { pages, resolve } = tokenPager();
    const other = new Source(s, "other");
    const log: string[] = [];
    pages.collectionChanged.subscribe(() => (other.n += 1));
    pages.propertyChanged.subscribe((name) => log.push(name));
    s.hub.messages.subscribe(() => log.push("other"));

    void pages.loadMoreCommand.executeAsync();
    await resolve({ items: ["a"], nextToken: null });
    expect(log.splice(0)).toEqual(["items", "currentToken", "hasMore", "other"]);
    void pages.refreshCommand.executeAsync();
    await resolve({ items: ["b"], nextToken: null });
    expect(log).toEqual(["items", "currentToken", "hasMore", "other"]);
  });

  it("R15.2 restore and reset are each one publication, and their observers read the committed state", () => {
    const s = services();
    const { pages } = tokenPager();
    const all = watch(s, () => [text(pages.items), pages.currentToken, pages.hasMore].join("|"));
    expect(all.vm.value).toBe("||true");
    const seen: unknown[] = [];
    pages.collectionChanged.subscribe(() => seen.push(all.vm.value));
    pages.propertyChanged.subscribe(() => seen.push(all.vm.value));

    pages.restore(["a", "b"], 1);
    expect(all.announced.splice(0)).toEqual(["a,b|1|true"]);
    expect(seen.splice(0)).toEqual(Array(4).fill("a,b|1|true"));

    pages.reset();
    expect(all.announced.splice(0)).toEqual(["||true"]);
    expect(seen.splice(0)).toEqual(Array(4).fill("||true"));

    pages.restore([], null);
    expect(all.announced).toEqual(["||false"]);
    expect(seen).toEqual(Array(3).fill("||false"));
  });
});

/** A command whose task waits for `finish`. */
function command(): { command: AsyncRelayCommand; finish: () => Promise<void>; raises: { count: number } } {
  let end: (() => void) | undefined;
  const built = AsyncRelayCommand.builder()
    .task(
      () =>
        new Promise<void>((resolve) => {
          end = resolve;
        }),
    )
    .build();
  const raises = { count: 0 };
  built.canExecuteChanged.subscribe(() => (raises.count += 1));
  return {
    command: built,
    finish: async () => {
      end?.();
      await tick();
    },
    raises,
  };
}

describe("AsyncRelayCommand.isExecuting (R10.5, R15.1)", () => {
  it("R10.5 isExecuting is announced at the start and at the completion, and the raises stay at two per execution", async () => {
    const s = services();
    const { command: load, finish, raises } = command();
    const seen: unknown[] = [];
    let busy: Watch | undefined;
    load.canExecuteChanged.subscribe(() => seen.push(busy?.value));
    const watched = watch(s, () => load.isExecuting);
    busy = watched.vm;

    void load.executeAsync();
    expect(watched.announced).toEqual([true]);
    await finish();
    expect(watched.announced).toEqual([true, false]);
    expect(seen).toEqual([true, false]);
    expect(raises.count).toBe(2);
  });

  it("R15.2 the start and the completion are each one publication", async () => {
    const s = services();
    const { command: load, finish } = command();
    const other = new Source(s, "other");
    const log: string[] = [];
    load.canExecuteChanged.subscribe(() => (other.n += 1));
    load.canExecuteChanged.subscribe(() => log.push("raise"));
    s.hub.messages.subscribe(() => log.push("other"));

    void load.executeAsync();
    expect(log.splice(0)).toEqual(["raise", "other"]);
    await finish();
    expect(log).toEqual(["raise", "other"]);
  });

  it.each([true, false])("a start whose raise throws still runs the task (native tracking: %s)", async (tracking) => {
    setNativeTrackingForTests(tracking);
    const executing: boolean[] = [];
    let runs = 0;
    class Failing extends AsyncRelayCommand {
      override raiseCanExecuteChanged(): void {
        executing.push(this.isExecuting);
        if (this.isExecuting) throw new Error("raise failed");
      }
    }
    const failing = new Failing(() => Promise.resolve(void (runs += 1)), null, [], false);
    const unhandled = await withUnhandledErrors(() => failing.executeAsync());
    expect(unhandled).toEqual([new Error("raise failed")]);
    expect([failing.isExecuting, runs]).toEqual([false, 1]);
    expect(executing).toEqual([true, false]);
  });

  it("R9.6 a start whose drain passes the development bound rejects, and the command can run again", async () => {
    setReactiveDevelopmentDiagnostics(true);
    const s = services();
    const { command: load, finish } = command();
    const busy = watch(s, () => load.isExecuting);
    const loop = new Source(s, "loop");
    let looping = true;
    s.hub.messages.subscribe((message) => {
      if (looping && (message.sender === busy.vm || message.sender === loop)) loop.n += 1;
    });

    const external = new AbortController();
    await expect(load.executeAsync(external.signal)).rejects.toBeInstanceOf(ReactiveOverflowError);
    looping = false;
    expect(load.isExecuting).toBe(false);
    await load.whenIdle(); // the failed start has settled (spec 04 §10.7)
    const run = load.executeAsync();
    expect(load.isExecuting).toBe(true);
    // The failed start left no listener that would mark the cancellation of this run as external.
    external.abort();
    load.cancel();
    await finish();
    await run;
    expect(busy.vm.value).toBe(false);
  });

  it("R15.1 a command that is disposed while it runs still commits its completion, then drops its node", async () => {
    const s = services();
    const { command: load, finish } = command();
    const busy = watch(s, () => load.isExecuting);
    void load.executeAsync();

    load.dispose();
    expect(nodeNamesForTests(load)).toEqual(["isExecuting"]);
    await finish();
    expect(busy.announced).toEqual([true, false]);
    expect(nodeNamesForTests(load)).toBeNull();
  });

  it("R15.1 a command that a start listener disposes also keeps its node until the completion", async () => {
    const s = services();
    const { command: load, finish } = command();
    const busy = watch(s, () => load.isExecuting);
    load.canExecuteChanged.subscribe(() => load.dispose());

    void load.executeAsync();
    await finish();
    expect(busy.announced).toEqual([true, false]);
    expect(nodeNamesForTests(load)).toBeNull();
  });
});

function notification(): Notification {
  return new Notification(NotificationType.Notification, "message");
}

describe("NotificationVM and ConfirmationVM (R15.1, R15.2)", () => {
  /** A pending notification with its hub and scheduler, and a computed that returns a new object at each evaluation. */
  function pending(make: (item: Notification, hub: NotificationHub, scheduler: FakeScheduler) => NotificationVM): {
    vm: NotificationVM;
    hub: NotificationHub;
    item: Notification;
    scheduler: FakeScheduler;
    log: string[];
    state: { announced: unknown[] };
  } {
    const s = services();
    const hub = new NotificationHub();
    const item = notification();
    hub.post(item);
    const scheduler = new FakeScheduler();
    const vm = make(item, hub, scheduler);
    const other = new Source(s, "other");
    const log: string[] = [];
    vm.propertyChanged.subscribe(() => (other.n += 1));
    vm.propertyChanged.subscribe((name) => log.push(name));
    s.hub.messages.subscribe((message) => {
      if (message.sender === other) log.push("other");
    });
    hub.pending.subscribe((list) => {
      if (list.length === 0) other.n += 1;
    });
    return { vm, hub, item, scheduler, log, state: watch(s, () => ({ resolved: vm.isResolved, remaining: vm.remainingMs })) };
  }

  it("R15.2 each resolve path, the expiry included, is one publication that commits each node once", () => {
    const paths: Readonly<Record<string, (p: ReturnType<typeof pending>) => void>> = {
      command: ({ vm }) => vm.dismissCommand.execute(),
      expiry: ({ scheduler }) => scheduler.advanceBy(1000),
      external: ({ hub, item }) => hub.resolve(item, NotificationReaction.Reject),
      resolveWith: ({ vm }) => (vm as ConfirmationVM).approveCommand.execute(),
    };
    for (const [name, resolve] of Object.entries(paths)) {
      const p = pending((item, hub, scheduler) =>
        name === "resolveWith" ? new ConfirmationVM(item, hub, scheduler, 1000) : new NotificationVM(item, hub, scheduler, 1000),
      );
      resolve(p);
      expect(p.state.announced, name).toHaveLength(1);
      expect([...new Set(p.log)], name).toEqual(["isResolved", "remainingMs", "opacity", "other"]);
      expect(p.log.indexOf("other"), name).toBe(3);
    }
  });

  it("R15.2 a decay tick is one publication", () => {
    const { scheduler, log } = pending((item, hub, clock) => new NotificationVM(item, hub, clock, 1000, 250));
    scheduler.advanceBy(250);
    expect([...new Set(log)]).toEqual(["remainingMs", "opacity", "other"]);
    expect(log.indexOf("other")).toBe(2);
  });

  it("R15.1, R15.2 isResolved is announced once per resolve path, before the hub resolves", () => {
    class Resolvable extends ConfirmationVM {
      settle(): void {
        this.resolveWith(NotificationReaction.Reject);
      }
      expire(): void {
        this.dismiss();
      }
    }
    const paths: ((vm: Resolvable, hub: NotificationHub, item: Notification) => void)[] = [
      (vm) => vm.dismissCommand.execute(),
      (vm) => vm.approveCommand.execute(),
      (vm) => vm.rejectCommand.execute(),
      (vm) => vm.settle(),
      (vm) => vm.expire(),
      (_, hub, item) => hub.resolve(item, NotificationReaction.Approve),
    ];
    for (const resolve of paths) {
      const s = services();
      const hub = new NotificationHub();
      const item = notification();
      hub.post(item);
      const vm = new Resolvable(item, hub, new FakeScheduler());
      const pending: unknown[] = [];
      const surface: unknown[] = [];
      let resolved: Watch | undefined;
      hub.pending.subscribe((list) => pending.push(`${String(list.length)} ${String(resolved?.value)}`));
      vm.propertyChanged.subscribe(() => surface.push(resolved?.value));
      const watched = watch(s, () => vm.isResolved);
      resolved = watched.vm;

      resolve(vm, hub, item);
      expect(watched.announced).toEqual([true]);
      expect(surface).toEqual([true, true, true]);
      expect(pending).toEqual(["1 undefined", "0 true"]);
      vm.dispose();
    }
  });

  it("R15.1 opacity and remainingMs are announced once per decay tick, and an observer reads them fresh", () => {
    const s = services();
    const hub = new NotificationHub();
    const item = notification();
    hub.post(item);
    const scheduler = new FakeScheduler();
    const vm = new NotificationVM(item, hub, scheduler, 1000, 250);
    const seen: unknown[] = [];
    let opacity: Watch | undefined;
    vm.propertyChanged.subscribe((name) => seen.push(`${name} ${String(opacity?.value)}`));
    const watched = watch(s, () => vm.opacity, "opacity");
    const remaining = watch(s, () => vm.remainingMs, "remaining");
    opacity = watched.vm;

    scheduler.advanceBy(250);
    scheduler.advanceBy(250);
    expect(watched.announced).toEqual([0.75, 0.5]);
    expect(remaining.announced).toEqual([750, 500]);
    expect(seen).toEqual(["remainingMs 0.75", "opacity 0.75", "remainingMs 0.5", "opacity 0.5"]);
  });

  it("R15.2 a resolution that the hub refuses is committed, and the error propagates", () => {
    const s = services();
    const item = notification();
    const hub = new NotificationHub();
    const vm = new NotificationVM(item, hub, new FakeScheduler());
    const resolved = watch(s, () => vm.isResolved);
    hub.resolve = () => {
      throw new Error("refused");
    };

    expect(() => vm.dismissCommand.execute()).toThrow("refused");
    expect(resolved.announced).toEqual([true]);
  });
});

describe("FilteredCompositeVM and TreeSelection (R15.1, R15.2)", () => {
  it("R5.7 a frame that builds a view does not depend on the view's source or predicate", () => {
    const s = services();
    const { list, add } = filtered();
    const other = new Source(s, "other");
    const built = watch(s, () => new FilteredCompositeVM(list, { predicate: () => other.n > 0 }).wrap);

    add("c");
    other.n = 2;
    expect(built.vm.evaluations).toBe(1);
  });

  it("R15.2 a node that leaves the tree inside a hub batch clears the selection when the hub delivers", () => {
    const s = services();
    const { hub, child, selection } = treeSelection();
    selection.select(child);
    const current = watch(s, () => selection.current);

    hub.batch(() => {
      child.dispose();
      expect(current.vm.value).toBe(child);
    });
    expect(current.announced).toEqual([null]);
  });
});

describe("disposal of a library object (R15.1)", () => {
  it("R15.1 dispose() commits a value that it changes, drops the nodes, and a later read records nothing", () => {
    const tabs = new DiscriminatorVM("a");
    tabs.modalOpen("m");
    const search = new SearchableState({ items: () => ["a"], predicate: () => true, debounceMs: 0 });
    search.searchTerm = "x";
    const selection = new SelectionSet<string>();
    selection.add("a");
    const changes = new ChangeSet<string>();
    changes.markAdded("a");
    const choice = new ChoiceState(["a", "b"]);
    const { child, selection: nodes } = treeSelection();
    nodes.select(child);
    const modal = new ModalVM("cancelled");
    const scheduler = new FakeScheduler();
    const cases: [object: { dispose(): void }, read: () => unknown, announced: unknown[]][] = [
      [tabs, () => tabs.modalDepth, [0]],
      [search, () => search.searchTerm, [""]],
      [selection, () => selection.count, [0]],
      [changes, () => changes.isEmpty, [true]],
      [choice, () => text(choice.options.map(({ isEnabled }) => isEnabled)), ["false,false"]],
      [nodes, () => nodes.current?.name ?? null, [null]],
      [modal, () => modal.isDismissed, [true]],
    ];
    const unchanged: [object: { dispose(): void }, read: (object: never) => unknown][] = [
      [new ExpandableState(), (object: ExpandableState) => object.isExpanded],
      [new DiscriminatorVM("a"), (object: DiscriminatorVM<string>) => object.modalDepth],
      [new SelectionSet<string>(), (object: SelectionSet<string>) => object.items],
      [new ChangeSet<string>(), (object: ChangeSet<string>) => object.count],
      [new ChoiceState(["a", "b"]), (object: ChoiceState<string>) => object.current],
      [new SearchableState({ items: () => [""], predicate: () => true }), (object: SearchableState<string>) => object.searchTerm],
      [pager(), (object: PagedComposition<string>) => object.items],
      [tokenPager().pages, (object: TokenPagedComposition<string, number>) => object.hasMore],
      [command().command, (object: AsyncRelayCommand) => object.isExecuting],
      [new DerivedProperty(new Subject<number>()), (object: DerivedProperty<number>) => object.value],
      [new NotificationVM(notification(), new NotificationHub(), scheduler), (object: NotificationVM) => object.isResolved],
      [new ConfirmationVM(notification(), new NotificationHub(), scheduler), (object: ConfirmationVM) => object.remainingMs],
      [filtered().view, (object: FilteredCompositeVM<ComponentVM>) => object.visibleCount],
      [treeSelection().selection, (object: TreeSelection<Tree>) => object.current],
    ];
    for (const [object, read] of unchanged) cases.push([object, () => read(object as never), []]);

    for (const [object, read, expected] of cases) {
      const s = services();
      const watched = watch(s, read);
      const evaluations = watched.vm.evaluations;
      expect(nodeNamesForTests(object)).toHaveLength(1);
      object.dispose();
      expect(watched.announced).toEqual(expected);
      expect(watched.vm.evaluations - evaluations).toBe(expected.length);
      expect(nodeNamesForTests(object)).toBeNull();

      // The read of a new frame records nothing.
      const later = watch(s, read, "later");
      const node = viewModels().stateOf(later.vm)?.entries.get("value")?.node as { readonly sources: { readonly kind: string }[] };
      expect(node.sources.map(({ kind }) => kind)).toEqual(["invalidation"]);
      object.dispose();
    }
  });
});

describe("the switch off (proposal §7.1)", () => {
  it("with the switch off replaceAll() compares the count after its deliveries, as before", () => {
    setNativeTrackingForTests(false);
    const names = (from: string[], to: string[], react: (list: ObservableList<string>) => void): string[] => {
      const list = new ObservableList<string>();
      for (const item of from) list.push(item);
      const counts: string[] = [];
      list.propertyChanged.subscribe((name) => counts.push(name));
      let reacted = false;
      list.reset.subscribe(() => {
        if (reacted) return;
        reacted = true;
        react(list);
      });
      list.replaceAll(to);
      return counts;
    };
    expect(names(["a"], ["b", "c"], (list) => void list.pop())).toEqual(["Count"]);
    expect(names(["a"], ["b"], (list) => list.push("c"))).toEqual(["Count", "Count"]);
  });

  it("with the switch off no library object makes a node, and a mutation inside a frame is not refused", () => {
    setNativeTrackingForTests(false);
    const s = services();
    const list = observableList();
    const length = watch(s, () => list.length);
    const evaluations = length.vm.evaluations;

    list.push("c");
    expect(length.vm.evaluations).toBe(evaluations);
    expect(nodeNamesForTests(list)).toEqual([]);
    const adding = watch(s, () => {
      if (list.length === 3) list.push("d");
      return list.length;
    });
    expect(adding.vm.value).toBe(4);
  });
});
