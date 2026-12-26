import { Subject, type Observable } from "rxjs";
import { RelayCommand } from "../commands/relayCommand.js";
import { disposeBestEffort } from "../components/disposal.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";
import {
  declareCapabilities,
  type CapabilityName,
} from "./registry.js";
import type {
  ICollapsible,
  IExpandable,
  IExpansionTogglable,
} from "./expansion.js";

const CAPS: CapabilityName[] = [
  "IExpandable",
  "ICollapsible",
  "IExpansionTogglable",
];

const IS_EXPANDED: readonly string[] = ["isExpanded"];

/**
 * ExpandableState — composition-friendly helper for expand/collapse.
 *
 * See spec/05-component-vm.md §8 (`IExpandable` integration), ADR-0015 and
 * ADR-0159 (expansion commands).
 */
export class ExpandableState
  implements IExpandable, ICollapsible, IExpansionTogglable
{
  #expanded: boolean;
  readonly #changes = new Subject<boolean>();
  // Changes made while a value is being delivered wait here, so every
  // subscriber receives the changes in order (spec/05 §8).
  #pending: boolean[] = [];
  #emitting = false;
  #disposed = false;
  // Built on first read (ADR-0159), so a helper whose commands are never read
  // holds no trigger subscriptions and disposal creates none.
  #expandCommand: RelayCommand | null = null;
  #collapseCommand: RelayCommand | null = null;
  #toggleExpansionCommand: RelayCommand | null = null;

  constructor(initiallyExpanded = false) {
    this.#expanded = initiallyExpanded;
    declareCapabilities(this, ...CAPS);
  }

  get isExpanded(): boolean {
    return this.#trackedExpansion();
  }

  /** The state behind a native node of registered reactive state (R15.1): each query reads it here. */
  #trackedExpansion(): boolean {
    nativeTracking?.track(this, "isExpanded");
    return this.#expanded;
  }

  /**
   * Emits the new `isExpanded` once per change. A change that a subscriber makes
   * while it receives a value is delivered after that value has reached every
   * subscriber (ADR-0474).
   */
  get isExpandedChanged(): Observable<boolean> {
    return this.#changes.asObservable();
  }

  /**
   * Runs `expand()` when `canExpand()` is true. Owned by this helper:
   * `dispose()` disposes it, and callers must not.
   */
  get expandCommand(): RelayCommand {
    this.#expandCommand ??= this.#buildCommand(
      () => this.canExpand(),
      () => this.expand(),
    );
    return this.#expandCommand;
  }

  /**
   * Runs `collapse()` when `canCollapse()` is true. Owned by this helper:
   * `dispose()` disposes it, and callers must not.
   */
  get collapseCommand(): RelayCommand {
    this.#collapseCommand ??= this.#buildCommand(
      () => this.canCollapse(),
      () => this.collapse(),
    );
    return this.#collapseCommand;
  }

  /**
   * Runs `toggleExpansion()` when `canToggleExpansion()` is true. Owned by
   * this helper: `dispose()` disposes it, and callers must not.
   */
  get toggleExpansionCommand(): RelayCommand {
    this.#toggleExpansionCommand ??= this.#buildCommand(
      () => this.canToggleExpansion(),
      () => this.toggleExpansion(),
    );
    return this.#toggleExpansionCommand;
  }

  canExpand(): boolean {
    return !this.#trackedExpansion();
  }

  expand(): void {
    operate("expand()", this, Self.#setExpansion, true);
  }

  canCollapse(): boolean {
    return this.#trackedExpansion();
  }

  collapse(): void {
    operate("collapse()", this, Self.#setExpansion, false);
  }

  static #setExpansion(this: void, state: ExpandableState, expanded: boolean): void {
    if (state.#disposed || state.#expanded === expanded) return;
    state.#expanded = expanded;
    // R15.2: also a re-entrant change commits here, before its value waits.
    nativeTracking?.commit(state, IS_EXPANDED);
    state.#pending.push(expanded);
    if (state.#emitting) return;
    state.#emitting = true;
    try {
      while (state.#pending.length > 0) {
        state.#changes.next(state.#pending.shift() as boolean);
      }
    } finally {
      state.#emitting = false;
    }
  }

  canToggleExpansion(): boolean {
    return true;
  }

  toggleExpansion(): void {
    if (this.#expanded) this.collapse();
    else this.expand();
  }

  /**
   * Sets the expansion from a Boolean: `true` behaves as `expand()` and `false`
   * as `collapse()`. A call with the current value changes nothing: it emits no
   * `isExpandedChanged` value and raises no `canExecuteChanged`. After
   * `dispose()` the call does nothing. `isExpanded` stays read-only.
   */
  setExpanded(expanded: boolean): void {
    if (expanded) this.expand();
    else this.collapse();
  }

  /**
   * Disposes the commands that were read, then completes `isExpandedChanged`.
   * Every step runs; the first failure is rethrown. Idempotent: subsequent
   * calls are a no-op.
   */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose(this: void, state: ExpandableState): void {
    if (state.#disposed) return;
    state.#disposed = true;
    nativeTracking?.release(state);
    state.#pending = [];
    const commands = [
      state.#expandCommand,
      state.#collapseCommand,
      state.#toggleExpansionCommand,
    ].filter((command) => command !== null);
    disposeBestEffort([
      ...commands.map((command) => () => command.dispose()),
      () => state.#changes.complete(),
    ]);
  }

  // A command read after disposal is built without the completed trigger and
  // disposed at once, so it is inert like the others (ADR-0068).
  #buildCommand(predicate: () => boolean, task: () => void): RelayCommand {
    let builder = RelayCommand.builder().predicate(predicate).task(task);
    if (!this.#disposed) {
      builder = builder.triggers(this.#changes);
    }
    const command = markLibraryCommand(builder.build());
    if (this.#disposed) command.dispose();
    return command;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ExpandableState = ExpandableState;
