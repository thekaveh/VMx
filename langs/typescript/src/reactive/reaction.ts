/**
 * The reaction base (phase 6, internal until #668): a frame with a start, runs and a stop, its registration scope and
 * its removal. The kinds are in `reactions.ts`, and the registration and the sequences in `sequences.ts`.
 *
 * Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3: R9.2 (the drop and skip rules of a run), R12.1,
 * R12.7 to R12.10, R13.2 step 2 (a paused reaction is marked dirty and does not run), R13.3 step 1 and R17.1.
 */
import {
  forgetFrame,
  Frame,
  nextIndex,
  type NodeOwner,
  type QueueEntry,
  releaseConsumer,
  runAsDrainEntry,
  untracked,
} from "./graph.js";

/** The view-model state that owns a reaction. */
export interface ReactionOwner extends NodeOwner {
  /** From before Destructing is published until the reactions restart: constructed-kind reactions do not run (R13.2). */
  readonly paused: boolean;
  /** The disposal started: no reaction runs or starts again (R13.3 step 1). */
  readonly reactionsClosed: boolean;
  /** Takes a removed reaction off the list (R12.10). */
  forgetReaction(reaction: Reaction): void;
}

/** The reactions whose start or run is in progress, innermost last. */
const runs: Reaction[] = [];

/** The innermost reaction whose start or run is in progress, or null. */
export function currentRun(): Reaction | null {
  return runs[runs.length - 1] ?? null;
}

// TypeScript keeps a property's narrowed type across calls, although a run may write it.
function dirtyOf(reaction: { dirty: boolean }): boolean {
  return reaction.dirty;
}

/** The base of the reactions: a run that re-executes when a node it read changes. */
export abstract class Reaction extends Frame {
  readonly frameKind = "reaction";
  readonly index = nextIndex();
  started = false;
  removed = false;
  /** Set by a settle that changed a node the reaction read; cleared before each run (R9.2). */
  dirty = false;
  /** Registered while its view-model constructed, outside a run: it is removed at the next Destructed (R12.10). */
  constructScoped = false;
  /** The reactions that the run in progress, or the last one, registered: they end with it (R12.10). */
  #children: Reaction[] = [];
  /** Counts the stops. A run that a stop ended keeps nothing, also when it started the reaction again. */
  #stops = 0;
  /** `#stops` when the run in progress started. */
  #runStops = 0;

  constructor(
    readonly owner: ReactionOwner,
    readonly kind: string,
    /** An alive reaction runs in every status until the disposal starts (R12.5). */
    readonly alive = false,
  ) {
    super();
  }

  /** Names the run entry in the overflow diagnostic (R9.6): `<Class>(<name>):<kind>#<index>`. */
  get key(): string {
    return `${this.owner.label}:${this.kind}#${String(this.index)}`;
  }

  /** False in a run that stopped or removed its own reaction. */
  protected get current(): boolean {
    return this.started && this.#runStops === this.#stops;
  }

  /** A stopped reaction forgets its dependencies, also those of the run that stopped it (R12.4). */
  override get keepsReads(): boolean {
    return this.current && super.keepsReads;
  }

  /** Started, and its view-model's disposal has not started (R12.1, R13.3 step 1). */
  get #active(): boolean {
    return this.started && !this.removed && !this.owner.reactionsClosed;
  }

  /** R12.10: this reaction, registered during a run of `run`, belongs to it. */
  belongTo(run: Reaction): void {
    run.#children.push(this);
  }

  affected(): QueueEntry | null {
    if (!this.#active) return null;
    this.dirty = true;
    return this.runEntry();
  }

  /**
   * The run entry: dropped when the reaction is not active, skipped when it is not dirty (R9.2), and dropped while its
   * view-model pauses it, which leaves it dirty (R13.2 step 2).
   */
  runEntry(): QueueEntry {
    return { kind: "run", owner: this.owner, key: this.key, identity: this, run: () => this.#process() };
  }

  #process(): void {
    if (!this.#active || !this.dirty || (!this.alive && this.owner.paused)) return;
    // What the previous run registered ends before the next run starts (R12.10).
    this.#removeChildren();
    this.#perform(() => this.onRun());
  }

  /**
   * Starts the reaction as one drain entry (R12.9). An error of the start propagates, and it leaves the reaction started
   * with the reads that it made and with no pending run (R12.12).
   */
  start(): void {
    if (this.started || this.removed || this.owner.reactionsClosed) return;
    runAsDrainEntry(this.owner, () => {
      this.started = true;
      this.#perform(() => this.onStart());
    });
  }

  /**
   * Runs the user code of a start or a run as the innermost run. Afterwards the reaction stays dirty only when a node
   * that it read changed after it read it (R9.2).
   */
  #perform(body: () => void): void {
    this.dirty = false;
    runs.push(this);
    const outer = this.#runStops;
    this.#runStops = this.#stops;
    let failed = true;
    try {
      body();
      failed = false;
    } finally {
      runs.pop();
      if (this.current && dirtyOf(this) && (failed || !this.changedSinceRead())) this.dirty = false;
      this.#runStops = outer;
    }
  }

  /** Stops the reaction and forgets its dependencies (R12.4). A failing teardown is swallowed (R12.8). */
  stop(): void {
    if (!this.started) return;
    this.started = false;
    this.dirty = false;
    this.#stops += 1;
    this.#removeChildren();
    try {
      untracked(() => this.onStop());
    } catch {
      // R12.8: isolated.
    }
    releaseConsumer(this);
  }

  /** Removes the reaction for good, as its handle does (R12.10): it stops, and drops its edges and functions (R17.1). */
  remove(): void {
    if (this.removed) return;
    this.stop();
    this.removed = true;
    forgetFrame(this);
    this.dropFunctions();
    this.owner.forgetReaction(this);
  }

  /** Removes what the runs of this reaction registered, last in first out (R12.7, R12.10). */
  #removeChildren(): void {
    for (let child = this.#children.pop(); child !== undefined; child = this.#children.pop()) child.remove();
  }

  protected abstract onStart(): void;
  /** A run after the start. It reports its own failure (R16.5). */
  protected abstract onRun(): void;
  protected abstract onStop(): void;
  /** Drops the references to the user's functions (R17.1). */
  protected abstract dropFunctions(): void;
}
