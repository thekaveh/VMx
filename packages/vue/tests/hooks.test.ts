import {
  computed,
  createApp,
  createSSRApp,
  effectScope,
  h,
  nextTick,
  reactive,
  watch,
} from "vue";
import { renderToString } from "vue/server-renderer";
import { Observable, Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ForwardingComponentVM,
  MessageHub,
  ObservableList,
  RelayCommand,
  RelayCommandOf,
  type ICommand,
} from "@thekaveh/vmx";

import { useCommand, useObservableList, useVm } from "../src/index.js";
import { countingHub, noteVm } from "./helpers.js";

/** Run `body` in an effect scope and return its result and the scope. */
function inScope<T>(body: () => T): { result: T; stop: () => void } {
  const scope = effectScope();
  const result = scope.run(body) as T;
  return { result, stop: () => scope.stop() };
}

describe("useVm", () => {
  it("selects a value and updates only when the selection changes", () => {
    const vm = noteVm(new MessageHub(), { title: "a", body: "x" });
    let updates = 0;
    const { result: title, stop } = inScope(() => {
      const value = useVm(vm, (v) => v.model.title);
      watch(value, () => { updates += 1; }, { flush: "sync" });
      return value;
    });
    expect(title.value).toBe("a");
    vm.model = { title: "a", body: "y" };
    expect(updates).toBe(0);
    vm.model = { title: "b", body: "y" };
    expect(title.value).toBe("b");
    expect(updates).toBe(1);
    stop();
    vm.model = { title: "c", body: "y" };
    expect(title.value).toBe("b");
  });

  it("uses the equality function to suppress updates", () => {
    const vm = noteVm(new MessageHub(), { tags: ["a"] });
    const sameTags = (left: readonly string[], right: readonly string[]): boolean =>
      left.join() === right.join();
    const { result: tags } = inScope(() => useVm(vm, (v) => v.model.tags, sameTags));
    const first = tags.value;
    vm.model = { tags: ["a"] };
    expect(tags.value).toBe(first);
  });

  it("triggers a value changed in place when the equality function reports a change", () => {
    const vm = noteVm(new MessageHub(), { title: "a" });
    const { result: title } = inScope(() => {
      const model = useVm(vm, (v) => v.model, () => false);
      return computed(() => model.value.title);
    });
    expect(title.value).toBe("a");
    vm.model.title = "b";
    vm.republishModel();
    expect(title.value).toBe("b");
  });

  it("triggers the whole-VM form on every message the VM sends, and ignores other senders", () => {
    const hub = new MessageHub();
    const vm = noteVm(hub, 1);
    const other = noteVm(hub, 1);
    let triggers = 0;
    const { result: whole } = inScope(() => {
      const value = useVm(reactive({ vm }).vm as typeof vm);
      watch(value, () => { triggers += 1; }, { flush: "sync" });
      return value;
    });
    expect(whole.value).toBe(vm);
    vm.model = 2;
    expect(triggers).toBe(1);
    other.model = 2;
    expect(triggers).toBe(1);
  });

  it("follows the VM that a wrappedBase chain reaches, and stops at a throwing getter", () => {
    const hub = new MessageHub();
    const inner = noteVm(hub, 1);
    const broken = { hub, get wrappedBase(): never { throw new Error("gone"); } };
    const outer = new ForwardingComponentVM(inner);
    const { result: viaChain } = inScope(() => useVm(outer, (v) => v.model));
    const { result: viaBroken } = inScope(() => useVm(broken, () => inner.model));
    inner.model = 2;
    expect(viaChain.value).toBe(2);
    expect(viaBroken.value).toBe(1);
  });

  it("subscribes in a component just before its first render and releases on unmount", async () => {
    const hub = countingHub();
    const vm = noteVm(hub, "a");
    const el = document.createElement("div");
    const app = createApp({
      setup() {
        const model = useVm(vm, (v) => v.model);
        expect(hub.active()).toBe(0);
        return () => h("span", model.value);
      },
    });
    app.mount(el);
    expect(hub.active()).toBe(1);
    vm.model = "b";
    await nextTick();
    expect(el.textContent).toBe("b");
    app.unmount();
    expect(hub.active()).toBe(0);
  });

  it("renders a change that setup makes after it reads a computed value of the whole VM", () => {
    const vm = noteVm(new MessageHub(), "a");
    const el = document.createElement("div");
    const app = createApp({
      setup() {
        const whole = useVm(vm);
        const model = computed(() => whole.value.model);
        expect(model.value).toBe("a");
        vm.model = "b";
        return () => h("span", model.value);
      },
    });
    app.mount(el);
    expect(el.textContent).toBe("b");
    app.unmount();
  });
});

describe("useCommand", () => {
  it("follows canExecute and runs the command", () => {
    let allowed = false;
    let runs = 0;
    const command = RelayCommand.builder()
      .task(() => {
        runs += 1;
      })
      .predicate(() => allowed)
      .build();
    const { result } = inScope(() => useCommand(reactive({ command }).command as ICommand));
    expect(result.canExecute.value).toBe(false);
    allowed = true;
    command.raiseCanExecuteChanged();
    expect(result.canExecute.value).toBe(true);
    result.execute();
    expect(runs).toBe(1);
  });

  it("binds the parameter of an ICommandOf<T>", () => {
    const seen: string[] = [];
    const command = RelayCommandOf.builder<string>()
      .task((value) => {
        seen.push(value);
      })
      .predicate((value) => value.length > 0)
      .build();
    const { result: empty } = inScope(() => useCommand(command, ""));
    const { result: named } = inScope(() => useCommand(command, "note"));
    expect(empty.canExecute.value).toBe(false);
    expect(named.canExecute.value).toBe(true);
    named.execute();
    expect(seen).toEqual(["note"]);
  });

  it("holds one canExecuteChanged subscription and releases it when its scope stops", () => {
    let active = 0;
    const command: ICommand = {
      canExecute: () => true,
      execute: () => undefined,
      canExecuteChanged: new Observable<void>(() => {
        active += 1;
        return () => { active -= 1; };
      }),
    };
    const { stop } = inScope(() => useCommand(command));
    expect(active).toBe(1);
    stop();
    expect(active).toBe(0);
  });

  it("renders a disposed command as disabled when its stream only completes", () => {
    let disposed = false;
    const changes = new Subject<void>();
    const command: ICommand = {
      canExecute: () => !disposed,
      execute: () => undefined,
      canExecuteChanged: changes.asObservable(),
    };
    const { result } = inScope(() => useCommand(command));
    expect(result.canExecute.value).toBe(true);
    disposed = true;
    changes.complete();
    expect(result.canExecute.value).toBe(false);
  });
});

describe("useObservableList", () => {
  it("gives a new frozen snapshot on each change and keeps item identity", () => {
    const first = { id: 1 };
    const list = new ObservableList<{ id: number }>();
    list.push(first);
    const { result: items, stop } = inScope(() =>
      useObservableList(reactive({ list }).list as typeof list),
    );
    const ids = (): number[] => items.value.map((item) => item.id);
    const initial = items.value;
    expect(Object.isFrozen(initial)).toBe(true);
    list.push({ id: 2 });
    expect(items.value).not.toBe(initial);
    expect(items.value[0]).toBe(first);
    expect(ids()).toEqual([1, 2]);
    list.replace(1, { id: 3 });
    expect(ids()).toEqual([1, 3]);
    list.removeAt(0);
    expect(ids()).toEqual([3]);
    list.clear();
    expect(ids()).toEqual([]);
    stop();
    list.push({ id: 4 });
    expect(ids()).toEqual([]);
  });
});

describe("every composable", () => {
  const vm = noteVm(new MessageHub(), "a");
  const command = RelayCommand.builder().task(() => undefined).build();
  const list = new ObservableList<string>();

  it.each([
    ["useVm", () => useVm(vm)],
    ["useCommand", () => useCommand(command)],
    ["useObservableList", () => useObservableList(list)],
  ])("%s throws a TypeError outside setup() or an effect scope", (name, call) => {
    expect(call).toThrow(
      new TypeError(`${name} must be called inside setup() or an effect scope`),
    );
  });

  it("subscribes nothing during a server render", async () => {
    const hub = countingHub();
    const noted = noteVm(hub, "a");
    let commandSubscriptions = 0;
    const watched: ICommand = {
      canExecute: () => true,
      execute: () => undefined,
      canExecuteChanged: new Observable<void>(() => { commandSubscriptions += 1; }),
    };
    const names = new ObservableList<string>();
    names.push("x");
    const html = await renderToString(createSSRApp({
      setup() {
        const model = useVm(noted, (v) => v.model);
        const { canExecute } = useCommand(watched);
        const items = useObservableList(names);
        return () => h("p", `${model.value} ${canExecute.value} ${items.value.join()}`);
      },
    }));
    expect(html).toBe("<p>a true x</p>");
    expect(hub.active()).toBe(0);
    expect(commandSubscriptions).toBe(0);
  });
});
