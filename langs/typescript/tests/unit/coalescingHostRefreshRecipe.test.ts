/**
 * Executable form of the "Coalescing Host Refresh" recipe in
 * docs/content/primitives/services-messages-dispatching.md (#1658).
 */
import { asapScheduler } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ChangeSet,
  ComponentVMBase,
  DelayedTask,
  MessageHub,
  NullDispatcher,
  ViewModelType,
  type ChangeSetDiff,
} from "../../src/index.js";

class PanelVM extends ComponentVMBase {
  #title = "";
  get type(): ViewModelType {
    return ViewModelType.Component;
  }
  get title(): string {
    return this.#title;
  }
  set title(value: string) {
    this.#title = value;
    this._notifyPropertyChanged("title");
  }
}

function setup() {
  const hub = new MessageHub();
  const panels = [0, 1, 2].map(
    (i) => new PanelVM({ name: `panel-${i}`, hub, dispatcher: NullDispatcher.INSTANCE }),
  );
  const refreshes: ChangeSetDiff<unknown>[] = [];
  const app = {
    canvas: { hub },
    refreshShell: (changed: ChangeSetDiff<unknown>): void => {
      refreshes.push(changed);
    },
  };
  let version = 0;
  const listeners: (() => void)[] = [];
  // docs-snippet:start coalescing-host-refresh
  const changes = new ChangeSet<unknown>();
  const flush = new DelayedTask(asapScheduler); // one microtask per batch
  changes.pending.subscribe(() => {
    flush.schedule(0, () => {
      app.refreshShell(changes.take());
      version += 1;
      for (const listener of listeners) listener();
    });
  });
  const sub = app.canvas.hub.messages.subscribe((message) => {
    changes.markChanged(message.sender);
  });
  // docs-snippet:end coalescing-host-refresh
  return {
    panels,
    refreshes,
    listeners,
    version: () => version,
    dispose: () => {
      sub.unsubscribe();
      flush.dispose();
      changes.dispose();
    },
  };
}

const tick = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));

describe("coalescing host refresh recipe", () => {
  it("refreshes once per batch with each changed sender once", async () => {
    const { panels, refreshes, version, dispose } = setup();
    panels[0]!.title = "a";
    panels[1]!.title = "b";
    panels[0]!.title = "c";
    expect(refreshes).toHaveLength(0);
    await tick();
    expect(refreshes).toEqual([{ added: [], changed: [panels[0], panels[1]], removed: [] }]);
    expect(version()).toBe(1);
    dispose();
  });

  it("keeps a change made during a refresh for the next refresh", async () => {
    const { panels, refreshes, listeners, dispose } = setup();
    listeners.push(() => {
      if (refreshes.length === 1) panels[2]!.title = "late";
    });
    panels[0]!.title = "a";
    await tick();
    await tick();
    expect(refreshes).toEqual([
      { added: [], changed: [panels[0]], removed: [] },
      { added: [], changed: [panels[2]], removed: [] },
    ]);
    dispose();
  });
});
