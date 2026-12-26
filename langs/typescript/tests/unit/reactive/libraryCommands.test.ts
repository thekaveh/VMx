// The library commands with tracked predicates on (R10.10): each command that a VMx library class builds for itself runs
// its predicate untracked and keeps no dependency set, and so does the result of `withParameter` (ADR-0329). A frame
// that asks one records its raise node only (R10.7). One row per class of the closed list. The counts of their raises
// (`EXP-006`, `FORM-043`, the `CMD` and `ARES` IDs) are checked by a run of the suite with VMX_TEST_TRACKED_PREDICATES=1.
import { Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  AsyncResourceVM,
  ChoiceState,
  ComponentVM,
  CompositeVM,
  ExpandableState,
  FormVM,
  type ICommand,
  ModeledCrudCommands,
  PagedComposition,
  RelayCommand,
  RelayCommandOf,
  TokenPagedComposition,
  withParameter,
} from "../../../src/index.js";
import { ConfirmationVM } from "../../../src/notifications/confirmationVM.js";
import { NotificationHub } from "../../../src/notifications/index.js";
import { Notification, NotificationType } from "../../../src/notifications/notification.js";
import { NotificationVM } from "../../../src/notifications/notificationVM.js";
import { dependencyCountForTests } from "../../../src/reactive/trackedPredicates.js";
import { FakeScheduler } from "../notifications/fakeScheduler.js";
import { base, countRaises, Gate, services, useTrackedPredicates, watch } from "./vmSupport.js";

useTrackedPredicates();

type Asked = readonly [name: string, command: object, ask: () => boolean];

function rows(name: string, commands: Readonly<Record<string, ICommand>>): Asked[] {
  return Object.entries(commands).map(([key, command]) => [`${name}.${key}`, command, () => command.canExecute()]);
}

/** Every command of the closed list, by class. */
function libraryCommands(): Asked[] {
  const s = services();
  const list = new CompositeVM<ComponentVM>(base(s, "list"));
  const row = new ComponentVM(base(s, "row"));
  list.add(row);
  list.construct();
  const form = new FormVM<{ name: string }>({ initial: { name: "a" }, persister: () => Promise.resolve() });
  const expansion = new ExpandableState();
  const choice = new ChoiceState(["a", "b"]);
  const crud = new ModeledCrudCommands<string, ComponentVM>({
    current: () => list.current,
    createNew: () => undefined,
    updateCurrent: () => undefined,
    deleteCurrent: () => undefined,
  });
  const resource = new AsyncResourceVM<string>({ ...base(s, "resource"), loader: () => Promise.resolve("a") });
  const pages = new PagedComposition<number>([1, 2, 3], 1);
  const tokens = new TokenPagedComposition<number, string>(() => Promise.resolve({ items: [], nextToken: null }));
  const notifications = new NotificationHub();
  const notice = new Notification(NotificationType.Notification, "saved");
  const scheduler = new FakeScheduler();
  const { selectCommand, deselectCommand, selectNextCommand, selectPreviousCommand, reconstructCommand } = row;
  const { createNewCommand, updateCurrentCommand, deleteCurrentCommand } = crud;
  const { loadCommand, reloadCommand, cancelCommand } = resource;
  const { approveCommand, rejectCommand } = new ConfirmationVM(notice, notifications, scheduler);
  return [
    ...rows("ComponentVM", {
      selectCommand,
      deselectCommand,
      selectNextCommand,
      selectPreviousCommand,
      reconstructCommand,
    }),
    ...rows("FormVM", { approveCommand: form.approveCommand, denyCommand: form.denyCommand }),
    ...rows("ExpandableState", {
      expandCommand: expansion.expandCommand,
      collapseCommand: expansion.collapseCommand,
      toggleExpansionCommand: expansion.toggleExpansionCommand,
    }),
    ["ChoiceState.selectCommand", choice.selectCommand, () => choice.selectCommand.canExecute("b")],
    ...rows("ModeledCrudCommands", { createNewCommand, updateCurrentCommand, deleteCurrentCommand }),
    ...rows("AsyncResourceVM", { loadCommand, reloadCommand, cancelCommand }),
    ...rows("PagedComposition", {
      moveToFirstPageCommand: pages.moveToFirstPageCommand,
      moveToPreviousPageCommand: pages.moveToPreviousPageCommand,
      moveToNextPageCommand: pages.moveToNextPageCommand,
      moveToLastPageCommand: pages.moveToLastPageCommand,
    }),
    ...rows("TokenPagedComposition", {
      loadMoreCommand: tokens.loadMoreCommand,
      refreshCommand: tokens.refreshCommand,
    }),
    ...rows("NotificationVM", { dismissCommand: new NotificationVM(notice, notifications, scheduler).dismissCommand }),
    ...rows("ConfirmationVM", { approveCommand, rejectCommand }),
  ];
}

describe("R10.10 the commands that a library class builds", () => {
  it("run their predicates untracked, and a frame records their raise node only", () => {
    for (const [name, command, ask] of libraryCommands()) {
      const probe = RelayCommand.builder().predicate(() => ask() || true).build();
      expect(probe.canExecute(), name).toBe(true);
      expect(dependencyCountForTests(probe), name).toBe(1);
      expect(dependencyCountForTests(command), name).toBeNull();
      const raises = countRaises(probe);
      (command as { dispose(): void }).dispose();
      expect(raises.count, name).toBe(1);
    }
  });

  it("keep one raise for one change: the approve command of a form (FORM-043)", () => {
    const form = new FormVM<{ name: string }>({
      initial: { name: "" },
      persister: () => Promise.resolve(),
      validators: { name: (model) => (model.name === "" ? "required" : null) },
    });
    const raises = countRaises(form.approveCommand, () => form.approveCommand.canExecute());
    expect(form.approveCommand.canExecute()).toBe(false);
    form.setModel({ name: "a" });
    expect(raises.count).toBe(1);
    expect(form.approveCommand.canExecute()).toBe(true);
  });

  it("give a computed over the update command its current-changed trigger", () => {
    const s = services();
    const changed = new Subject<void>();
    let current: string | null = null;
    const crud = new ModeledCrudCommands<string, string>({
      current: () => current,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
      currentChanged: changed,
    });
    const { announced } = watch(s, () => crud.updateCurrentCommand.canExecute());
    current = "a";
    changed.next();
    expect(announced).toEqual([true]);
    // ADR-0479: its disposal only disposes commands, so it takes effect inside a computed too.
    const { vm } = watch(s, () => {
      crud.dispose();
      return crud.createNewCommand.canExecute();
    });
    expect(vm.value).toBe(false);
  });

  it("the result of withParameter follows its command, not the source of the parameter (ADR-0329)", () => {
    const s = services();
    const gate = new Gate(s);
    const command = RelayCommandOf.builder<boolean>().predicate((open) => open).build();
    const bound = withParameter(command, () => gate.open);
    const raises = countRaises(bound, () => bound.canExecute());
    expect(bound.canExecute()).toBe(true);
    gate.open = false;
    expect(raises.count).toBe(0);
    command.raiseCanExecuteChanged();
    expect(raises.count).toBe(1);
    expect(bound.canExecute()).toBe(false);
  });
});
