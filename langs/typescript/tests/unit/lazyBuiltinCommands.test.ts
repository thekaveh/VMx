/**
 * #1609 — the built-in commands are built on their first read, not in the constructor. These tests pin that a
 * view-model builds no command until one is read, that each getter returns one instance, and that the behavior of a
 * command read before or after a lifecycle transition does not change.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { ComponentVM, MessageHub, RelayCommand, RxDispatcher } from "../../src/index.js";

function leaf(): ComponentVM {
  return ComponentVM.builder().name("leaf").services(new MessageHub(), RxDispatcher.immediate()).build();
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("#1609 built-in commands are built on first read", () => {
  it("builds no RelayCommand during construction", () => {
    const build = vi.spyOn(RelayCommand, "builder");
    const vm = leaf();
    expect(build).not.toHaveBeenCalled();
    vm.dispose();
  });

  it("builds each command once, and every later read returns the same instance", () => {
    const vm = leaf();
    const reads = [
      () => vm.selectCommand,
      () => vm.deselectCommand,
      () => vm.selectNextCommand,
      () => vm.selectPreviousCommand,
      () => vm.reconstructCommand,
    ];
    const build = vi.spyOn(RelayCommand, "builder");
    for (const read of reads) {
      const first = read();
      expect(read()).toBe(first);
    }
    expect(build).toHaveBeenCalledTimes(reads.length);
    vm.dispose();
  });

  it("a command read before a lifecycle transition raises canExecuteChanged on that transition", () => {
    const vm = leaf();
    let changes = 0;
    vm.reconstructCommand.canExecuteChanged.subscribe(() => {
      changes += 1;
    });
    vm.construct();
    expect(changes).toBeGreaterThan(0);
    vm.dispose();
  });

  it("disposal of a view-model whose commands were never read builds no command", () => {
    const vm = leaf();
    const build = vi.spyOn(RelayCommand, "builder");
    vm.construct();
    vm.dispose();
    expect(build).not.toHaveBeenCalled();
  });

  it("a first read after disposal returns a disposed command whose canExecuteChanged is complete", () => {
    const vm = leaf();
    vm.dispose();
    const command = vm.selectCommand;
    expect(command.canExecute()).toBe(false);
    let completed = false;
    let changes = 0;
    command.canExecuteChanged.subscribe({
      next: () => {
        changes += 1;
      },
      complete: () => {
        completed = true;
      },
    });
    expect(completed).toBe(true);
    expect(changes).toBe(0);
  });
});
