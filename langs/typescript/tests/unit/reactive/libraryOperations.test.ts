// Mutations of the library classes that are no view-model (R5.7, R16.7) with native tracking on (proposal §7.1): inside
// an evaluation frame each one throws ReactiveWriteError before it changes anything, and elsewhere it runs untracked.
// Then the producer flush before each form and collection hub send (R9.8). The prototype case fix-r1 L71 is ported.
import { Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ChangeSet,
  ChoiceState,
  DerivedProperty,
  DiscriminatorVM,
  ExpandableState,
  FormVM,
  HierarchicalVM,
  KeyedServicedObservableCollection,
  ModalVM,
  ObservableDictionary,
  ObservableList,
  PagedComposition,
  SearchableState,
  SelectionSet,
  ServicedObservableCollection,
  TokenPagedComposition,
  TreeSelection,
} from "../../../src/index.js";
import { ConfirmationVM } from "../../../src/notifications/confirmationVM.js";
import { Notification, NotificationReaction, NotificationType } from "../../../src/notifications/notification.js";
import { NotificationHub } from "../../../src/notifications/notificationHub.js";
import { NotificationVM } from "../../../src/notifications/notificationVM.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { nativeTracking, setNativeTracking } from "../../../src/reactive/nativeSwitch.js";
import { FakeScheduler } from "../notifications/fakeScheduler.js";
import { StubEffect, TestVM } from "./support.js";
import { base, type Services, services, Source, thrownBy, useNativeTracking, watch } from "./vmSupport.js";

useNativeTracking();

/** A class family: its state, whose text no refused operation may change, and its mutations by name. */
interface Family {
  readonly state: () => string;
  readonly mutations: Readonly<Record<string, () => unknown>>;
}

class Resolvable extends NotificationVM {
  callDismiss(): void {
    this.dismiss();
  }
  callResolveWith(): void {
    this.resolveWith(NotificationReaction.Reject);
  }
}

function pendingNotification(hub: NotificationHub): Notification {
  const item = new Notification(NotificationType.Confirmation, "message");
  hub.post(item);
  return item;
}

/** Whether `stream` completed: a refused disposal completes nothing. */
function completions(stream: { subscribe(observer: { complete(): void }): unknown }): { count: number } {
  const completed = { count: 0 };
  stream.subscribe({ complete: () => (completed.count += 1) });
  return completed;
}

class Tree extends HierarchicalVM<string, Tree> {
  constructor(s: Services, name: string) {
    super({ ...base(s, name), model: name, childrenFactory: () => [] });
  }
}

/** A root with one child, which `selection` has as its current node. */
function selectedTree(): { root: Tree; child: Tree; selection: TreeSelection<Tree> } {
  const s = services();
  const root = new Tree(s, "root");
  const child = new Tree(s, "child");
  root.addChild(child);
  const selection = new TreeSelection(root);
  selection.select(child);
  return { root, child, selection };
}

const FAMILIES: Readonly<Record<string, () => Family>> = {
  ExpandableState: () => {
    const state = new ExpandableState(true);
    const completed = completions(state.isExpandedChanged);
    return {
      state: () => `${String(state.isExpanded)} ${String(completed.count)}`,
      mutations: {
        expand: () => state.expand(),
        collapse: () => state.collapse(),
        toggleExpansion: () => state.toggleExpansion(),
        setExpanded: () => state.setExpanded(false),
        dispose: () => state.dispose(),
      },
    };
  },
  DiscriminatorVM: () => {
    const tabs = new DiscriminatorVM("a");
    tabs.modalOpen("m");
    const completed = completions(tabs.activeChanged);
    return {
      state: () => `${tabs.activeKey} ${String(tabs.modalDepth)} ${String(completed.count)}`,
      mutations: {
        setActiveKey: () => tabs.setActiveKey("b"),
        modalOpen: () => tabs.modalOpen("n"),
        modalClose: () => tabs.modalClose(),
        clearModals: () => tabs.clearModals(),
        dispose: () => tabs.dispose(),
      },
    };
  },
  SearchableState: () => {
    let searches = 0;
    const search = new SearchableState({ items: () => ["a"], predicate: () => true });
    search.filtered.subscribe(() => (searches += 1));
    const completed = completions(search.filtered);
    return {
      state: () => `${search.searchTerm} ${String(searches)} ${String(completed.count)}`,
      mutations: {
        searchTerm: () => (search.searchTerm = "x"),
        search: () => search.search(),
        dispose: () => search.dispose(),
      },
    };
  },
  DerivedProperty: () => {
    const written: number[] = [];
    const property = new DerivedProperty<number>(
      new Subject<number>(),
      () => true,
      (value) => void written.push(value),
    );
    const completed = completions(property.valueChanged);
    return {
      state: () => `${written.join()} ${String(completed.count)}`,
      mutations: { setValue: () => property.setValue(1), dispose: () => property.dispose() },
    };
  },
  PagedComposition: () => {
    const pages = new PagedComposition(["a", "b", "c", "d", "e"], 2);
    pages.moveToNextPage();
    let notified = 0;
    pages.propertyChanged.subscribe(() => (notified += 1));
    const completed = completions(pages.propertyChanged);
    return {
      state: () => `${String(pages.pageSize)} ${String(pages.currentPageIndex)} ${String(notified)} ${String(completed.count)}`,
      mutations: {
        pageSize: () => (pages.pageSize = 3),
        currentPageIndex: () => (pages.currentPageIndex = 0),
        moveToFirstPage: () => pages.moveToFirstPage(),
        moveToPreviousPage: () => pages.moveToPreviousPage(),
        moveToNextPage: () => pages.moveToNextPage(),
        moveToLastPage: () => pages.moveToLastPage(),
        refresh: () => pages.refresh(),
        dispose: () => pages.dispose(),
      },
    };
  },
  TokenPagedComposition: () => {
    const pages = new TokenPagedComposition<string, number>(() => Promise.resolve({ items: [], nextToken: null }));
    const completed = completions(pages.propertyChanged);
    return {
      state: () => [pages.items.join(), pages.currentToken, pages.hasMore, completed.count].join("|"),
      mutations: {
        restore: () => pages.restore(["z"], 9),
        reset: () => pages.reset(),
        dispose: () => pages.dispose(),
      },
    };
  },
  ServicedObservableCollection: () => {
    const list = new ServicedObservableCollection<string>();
    for (const item of ["a", "b"]) list.push(item);
    return {
      state: () => [...list].join(),
      mutations: {
        push: () => list.push("c"),
        pop: () => list.pop(),
        remove: () => list.remove("a"),
        "remove without a match": () => list.remove("absent"),
        removeAt: () => list.removeAt(0),
        splice: () => list.splice(0, 1),
        replace: () => list.replace(0, "x"),
        setAt: () => list.setAt(0, "x"),
        replaceAll: () => list.replaceAll(["x"]),
        move: () => list.move(0, 1),
        clear: () => list.clear(),
      },
    };
  },
  KeyedServicedObservableCollection: () => {
    let projected = 0;
    const list = new KeyedServicedObservableCollection<string, string>({
      keyOf: (item) => {
        projected += 1;
        return item;
      },
    });
    for (const item of ["a", "b"]) list.push(item);
    return {
      state: () => `${[...list].join()} ${String(projected)}`,
      mutations: {
        push: () => list.push("c"),
        pop: () => list.pop(),
        remove: () => list.remove("a"),
        removeAt: () => list.removeAt(0),
        delete: () => list.delete("a"),
        splice: () => list.splice(0, 1, "x"),
        replace: () => list.replace(0, "x"),
        setAt: () => list.setAt(0, "x"),
        replaceAll: () => list.replaceAll(["x"]),
        move: () => list.move(0, 1),
        clear: () => list.clear(),
        upsert: () => list.upsert("c"),
      },
    };
  },
  ObservableList: () => {
    const list = new ObservableList<string>();
    for (const item of ["a", "b"]) list.push(item);
    return {
      state: () => [...list].join(),
      mutations: {
        push: () => list.push("c"),
        insert: () => list.insert(0, "c"),
        pop: () => list.pop(),
        removeAt: () => list.removeAt(0),
        remove: () => list.remove("a"),
        replace: () => list.replace(0, "x"),
        replaceAll: () => list.replaceAll(["x"]),
        clear: () => list.clear(),
        withBatch: () => list.withBatch(() => undefined),
      },
    };
  },
  ObservableDictionary: () => {
    const map = new ObservableDictionary<string, number, string>();
    map.set("a", 1, "a1");
    return {
      state: () => `${[...map].join()} ${[...map.keys1].join()} ${[...map.keys2].join()}`,
      mutations: {
        set: () => map.set("a", 1, "x"),
        add: () => map.add("b", 1, "b1"),
        delete: () => map.delete("a", 1),
        clear: () => map.clear(),
      },
    };
  },
  SelectionSet: () => {
    const set = new SelectionSet<string>();
    set.addRange(["a", "b"]);
    const completed = completions(set.changed);
    return {
      state: () => `${set.items.join()} ${String(completed.count)}`,
      mutations: {
        add: () => set.add("c"),
        remove: () => set.remove("a"),
        toggle: () => set.toggle("a"),
        addRange: () => set.addRange(["c"]),
        replace: () => set.replace(["c"]),
        retain: () => set.retain(() => false),
        clear: () => set.clear(),
        dispose: () => set.dispose(),
      },
    };
  },
  ChoiceState: () => {
    const choice = new ChoiceState(["a", "b"]);
    const completed = completions(choice.currentChanged);
    return {
      state: () => `${choice.current} ${String(completed.count)}`,
      mutations: {
        select: () => choice.select("b"),
        dispose: () => choice.dispose(),
      },
    };
  },
  ChangeSet: () => {
    const changes = new ChangeSet<string>();
    changes.markAdded("a");
    const completed = completions(changes.pending);
    return {
      state: () => `${String(changes.count)} ${String(completed.count)}`,
      mutations: {
        markAdded: () => changes.markAdded("b"),
        markChanged: () => changes.markChanged("b"),
        markRemoved: () => changes.markRemoved("a"),
        take: () => changes.take(),
        dispose: () => changes.dispose(),
      },
    };
  },
  FormVM: () => {
    let persisted = 0;
    const form = new FormVM<string>({
      initial: "a",
      persister: () => {
        persisted += 1;
        return Promise.resolve();
      },
    });
    const completed = completions(form.onApproved);
    return {
      state: () => `${form.model} ${String(form.isApproving)} ${String(persisted)} ${String(completed.count)}`,
      mutations: {
        setModel: () => form.setModel("b"),
        reset: () => form.reset("b"),
        approveAsync: () => form.approveAsync(),
        tryApproveAsync: () => form.tryApproveAsync(),
        dispose: () => form.dispose(),
      },
    };
  },
  ModalVM: () => {
    const modal = new ModalVM("cancelled");
    return {
      state: () => `${String(modal.isDismissed)} ${String(modal.result)}`,
      mutations: { dismiss: () => modal.dismiss("ok"), dispose: () => modal.dispose() },
    };
  },
  TreeSelection: () => {
    const { root, child, selection } = selectedTree();
    const completed = completions(selection.currentChanged);
    return {
      state: () => `${String(selection.current?.name)} ${String(completed.count)}`,
      mutations: {
        select: () => selection.select(root),
        "select of the current node": () => selection.select(child),
        clear: () => selection.clear(),
        dispose: () => selection.dispose(),
      },
    };
  },
  NotificationVM: () => {
    const hub = new NotificationHub();
    const vm = new Resolvable(pendingNotification(hub), hub, new FakeScheduler());
    const completed = completions(vm.propertyChanged);
    return {
      state: () => `${String(vm.isResolved)} ${String(vm.dismissCommand.canExecute())} ${String(completed.count)}`,
      mutations: {
        dismiss: () => vm.callDismiss(),
        resolveWith: () => vm.callResolveWith(),
        dispose: () => vm.dispose(),
      },
    };
  },
  ConfirmationVM: () => {
    const hub = new NotificationHub();
    const vm = new ConfirmationVM(pendingNotification(hub), hub, new FakeScheduler());
    return {
      state: () => `${String(vm.approveCommand.canExecute())} ${String(vm.rejectCommand.canExecute())}`,
      mutations: { dispose: () => vm.dispose() },
    };
  },
};

describe("R5.7, R16.7 a mutation inside an evaluation frame throws before it changes anything", () => {
  it.each(Object.entries(FAMILIES))("%s: each mutation", (_, make) => {
    for (const name of Object.keys(make().mutations)) {
      const s = services();
      const { state, mutations } = make();
      const before = state();
      const reader = watch(s, () => {
        mutations[name]?.();
        return true;
      });

      expect(thrownBy(() => reader.vm.value), name).toBeInstanceOf(ReactiveWriteError);
      expect(state(), name).toBe(before);
    }
  });

  it("R5.7 fix-r1 L71 an ExpandableState that a computed expands stays collapsed", () => {
    const s = services();
    const expansion = new ExpandableState(false);
    const meddler = watch(s, () => {
      expansion.expand();
      return true;
    });

    expect(() => meddler.vm.value).toThrow(ReactiveWriteError);
    expect(expansion.isExpanded).toBe(false);
  });

  it("R5.7 a search whose first filter fails inside a computed still ends its source subscription", () => {
    const s = services();
    const changes = new Subject<void>();
    let calls = 0;
    const reader = watch(s, () => {
      const items = (): string[] => {
        calls += 1;
        if (calls % 2 === 0) throw new Error("items failed"); // the attach read, after the subscription
        return [];
      };
      return new SearchableState({ items, predicate: () => true, sourceChanges: changes });
    });

    expect(() => reader.vm.value).toThrow("items failed");
    expect(changes.observed).toBe(false);
  });

  it("a search whose first filter fails outside a frame disposes itself through its own dispose()", () => {
    let disposals = 0;
    class Counting extends SearchableState<string> {
      override dispose(): void {
        disposals += 1;
        super.dispose();
      }
    }
    let calls = 0;
    const items = (): string[] => {
      calls += 1;
      if (calls === 2) throw new Error("items failed");
      return [];
    };
    expect(() => new Counting({ items, predicate: () => true, sourceChanges: new Subject<void>() })).toThrow("items failed");
    expect(disposals).toBe(1);
  });
});

describe("R5.7, R5.8 a mutation runs untracked", () => {
  /** Runs `mutate` in an effect, and returns how many nodes the effect read. */
  function readsOf(mutate: () => void): number {
    const effect = new StubEffect(new TestVM("host").owner, mutate);
    effect.start();
    return effect.sources.length;
  }

  it("R5.7 the reads that a mutation and the user code it calls make are no dependency of an effect", () => {
    const s: Services = services();
    const other = new Source(s, "other");
    const source = new ObservableList<string>();
    source.push("a");
    const selection = new SelectionSet<string>();
    const keyed = new KeyedServicedObservableCollection<number, string>({ keyOf: (item) => other.n + item.length });
    const list = new ObservableList<string>();
    const pages = new PagedComposition(source, 1);
    const tabs = new DiscriminatorVM("a");
    const choice = new ChoiceState(["a", "b"], { enabled: () => other.n >= 0 });
    const form = new FormVM<number>({ initial: 0, persister: () => Promise.resolve(void other.n), equals: (a, b) => a + other.n === b + other.n });
    const property = new DerivedProperty<number>(new Subject<number>(), () => other.n > 0, () => void other.n);
    const pulse = new Subject<void>();
    const search = new SearchableState({ items: () => source, predicate: () => true, debounceMs: 0, sourceChanges: pulse });
    const serviced = new ServicedObservableCollection<string>();
    const modal = new ModalVM(0);
    modal.dismissed.subscribe(() => void other.n);
    const mutations: Readonly<Record<string, () => void>> = {
      toggle: () => void selection.toggle("a"),
      addRange: () => selection.addRange(source),
      retain: () => selection.retain(() => other.n > 1),
      "choice.select": () => choice.select("b"),
      "selection.replace": () => selection.replace(source),
      "keyed.push": () => keyed.push("a"),
      "keyed.upsert": () => void keyed.upsert("bb"),
      "keyed.replaceAll": () => keyed.replaceAll(source),
      "keyed.replace": () => keyed.replace(0, "ccc"),
      "keyed.splice": () => void keyed.splice(0, 0, "dddd"),
      "list.replaceAll": () => list.replaceAll(source),
      "list.withBatch": () => list.withBatch(() => void other.n),
      "serviced.replaceAll": () => serviced.replaceAll(source),
      pageSize: () => (pages.pageSize = 2),
      currentPageIndex: () => (pages.currentPageIndex = 5),
      moveToNextPage: () => pages.moveToNextPage(),
      moveToLastPage: () => pages.moveToLastPage(),
      refresh: () => pages.refresh(),
      setActiveKey: () => tabs.setActiveKey("b"),
      modalOpen: () => tabs.modalOpen("m"),
      setModel: () => form.setModel(1),
      approveAsync: () => void form.approveAsync(),
      reset: () => form.reset(2),
      setValue: () => property.setValue(1),
      searchTerm: () => (search.searchTerm = "x"),
      search: () => search.search(),
      "search source pulse": () => pulse.next(),
      dismiss: () => modal.dismiss(1),
    };
    for (const [name, mutate] of Object.entries(mutations)) expect(readsOf(mutate), name).toBe(0);
  });

  it("R5.8 a delivery that a mutation makes records nothing in the effect that mutates", () => {
    const s = services();
    const other = new Source(s, "other");
    const list = new ServicedObservableCollection<string>(s.hub);
    list.collectionChanged.subscribe(() => void other.n);
    s.hub.messages.subscribe(() => void other.n);

    expect(readsOf(() => list.push("a"))).toBe(0);
  });
});

describe("R9.8 each form and collection hub send calls the producer flush with its sender first", () => {
  it("R9.8 one flush, then one send, at each send path", () => {
    const s = services();
    const log: string[] = [];
    const installed = nativeTracking;
    if (installed === null) throw new Error("native tracking is off");
    setNativeTracking({
      ...installed,
      flush: (sender) => {
        log.push(`flush ${sender.constructor.name}`);
        installed.flush(sender);
      },
    });
    s.hub.messages.subscribe((message) => log.push(`send ${(message.sender as object).constructor.name}`));
    /** The log of `send`, as the names that both a flush and the send after it carry. */
    const sends = (send: () => unknown): string[] => {
      log.length = 0;
      send();
      const names: string[] = [];
      for (let i = 0; i < log.length; i += 2) {
        const [flush, message] = [log[i], log[i + 1]];
        const name = flush?.replace("flush ", "") ?? "";
        expect([flush, message]).toEqual([`flush ${name}`, `send ${name}`]);
        names.push(name);
      }
      return names;
    };
    const serviced = new ServicedObservableCollection<string>(s.hub);
    const keyed = new KeyedServicedObservableCollection<string, string>({ keyOf: (item) => item, hub: s.hub });
    const map = new ObservableDictionary<string, number, string>(s.hub);
    const form = new FormVM<string>({ initial: "a", persister: () => Promise.resolve(), hub: s.hub });

    expect(sends(() => serviced.push("a"))).toEqual(["ServicedObservableCollection"]);
    expect(sends(() => keyed.push("a"))).toEqual(["KeyedServicedObservableCollection"]);
    expect(sends(() => map.add("a", 1, "a1"))).toEqual(["ObservableDictionary"]);
    expect(sends(() => map.set("a", 1, "x"))).toEqual(["ObservableDictionary"]);
    expect(sends(() => map.delete("a", 1))).toEqual(["ObservableDictionary"]);
    map.add("b", 2, "b2");
    expect(sends(() => map.clear())).toEqual(["ObservableDictionary"]);
    expect(sends(() => form.setModel("b"))).toEqual(["FormVM"]);
    expect(sends(() => form.denyCommand.execute())).toEqual(["FormVM", "FormVM"]);
    expect(sends(() => form.reset("c"))).toEqual(["FormVM"]);
  });

  it("R9.8 a collection send keeps the queue order of other view-models", () => {
    const s = services();
    const first = new Source(s, "first");
    const second = new Source(s, "second");
    const list = new ServicedObservableCollection<string>(s.hub);
    const log: string[] = [];
    let sent = false;
    s.hub.messages.subscribe((message) => {
      if (message.sender === first && !sent) {
        sent = true;
        second.n = 2; // queued: a drain is active
        list.push("a");
      }
    });
    s.hub.messages.subscribe((message) => log.push(message.sender === list ? "list" : String(message.senderName)));

    first.n = 2;
    expect(log).toEqual(["first", "list", "second"]);
  });
});

describe("the switch off (proposal §7.1)", () => {
  it.each(Object.entries(FAMILIES))("%s: with the switch off no mutation inside a computed is refused", (_, make) => {
    setNativeTrackingForTests(false);
    for (const name of Object.keys(make().mutations)) {
      const { mutations } = make();
      const reader = watch(services(), () => {
        mutations[name]?.();
        return true;
      });
      expect(reader.vm.value, name).toBe(true);
    }
  });
});
