/**
 * The reaction kinds (phase 6, internal until #668): `effect` (R12.3), `reaction` with its alive form (R12.4, R12.5) and
 * `whileConstructed` (R12.6). A failure after the start goes to the stream-fed route, and the reaction stays active with
 * the reads that it made (R16.5).
 */
import type { OwnedResource } from "../components/componentVMBase.js";
import { noteAsyncEffect } from "./checks.js";
import { reportStreamFed } from "./diagnostics.js";
import type { Equality } from "./equality.js";
import { compareValues, runFrame } from "./graph.js";
import { Reaction, type ReactionOwner } from "./reaction.js";

export interface ReactionOptions<T> {
  /** The equality of the selected values, `Object.is` by default. */
  readonly equals?: Equality<T>;
  /** Each start also calls the handler (R12.4). */
  readonly immediate?: boolean;
  /** Active from the activation until the disposal starts, with no immediate run (R12.5). */
  readonly alive?: boolean;
}

function isThenable(value: unknown): value is PromiseLike<unknown> {
  return (typeof value === "object" || typeof value === "function") && value !== null &&
    typeof (value as { readonly then?: unknown }).then === "function";
}

/** Releases what a setup returned (spec 02 §2.3). A failure is swallowed (R12.8). */
function releaseResource(resource: OwnedResource | null): void {
  if (resource === null) return;
  try {
    if (typeof resource === "function") resource();
    else if ("dispose" in resource) resource.dispose();
    else resource.unsubscribe();
  } catch {
    // R12.8: isolated.
  }
}

/** Calls `fn` and routes a throw to the stream-fed route (R16.5). */
function reporting(fn: () => void): void {
  try {
    fn();
  } catch (error) {
    reportStreamFed(error);
  }
}

/** `effect(fn)` (R12.3): the one frame that may write. */
export class EffectReaction extends Reaction {
  #fn: (() => void | (() => void)) | null;
  #cleanup: (() => void) | null = null;

  constructor(owner: ReactionOwner, fn: () => void | (() => void)) {
    super(owner, "effect");
    this.#fn = fn;
  }

  protected onStart(): void {
    const fn = this.#fn;
    if (fn === null) return;
    const result: unknown = runFrame(this, fn, { evaluation: false });
    if (isThenable(result)) {
      // The effect was tracked up to its first await. Its promise is no cleanup.
      noteAsyncEffect(this.owner);
      result.then(undefined, reportStreamFed);
      return;
    }
    const cleanup = typeof result === "function" ? (result as () => void) : null;
    if (this.current) this.#cleanup = cleanup;
    // A run that stopped or removed its own reaction: the cleanup that it returned runs at once.
    else releaseResource(cleanup);
  }

  protected onRun(): void {
    this.onStop();
    reporting(() => this.onStart());
  }

  protected onStop(): void {
    const cleanup = this.#cleanup;
    this.#cleanup = null;
    releaseResource(cleanup);
  }

  protected dropFunctions(): void {
    this.#fn = null;
  }
}

const UNSET: unique symbol = Symbol("unset");
type Maybe<T> = T | typeof UNSET;

/** `reaction(select, handler, options)` (R12.4, R12.5). */
export class ValueReaction<T> extends Reaction {
  #select: (() => T) | null;
  #handler: ((value: T, previous: T) => void) | null;
  readonly #equals: Equality<T>;
  readonly #immediate: boolean;
  /** The value that the next run compares with; unset while stopped, or before a select that succeeded. */
  #reference: Maybe<T> = UNSET;
  /** The last delivered value, which a stop keeps for the `previous` of the next immediate start. */
  #delivered: Maybe<T> = UNSET;
  /** The select of an immediate start threw: the first successful run makes the start's delivery. */
  #startPending = false;

  constructor(
    owner: ReactionOwner,
    select: () => T,
    handler: (value: T, previous: T) => void,
    { equals = Object.is, immediate = false, alive = false }: ReactionOptions<T>,
  ) {
    super(owner, alive ? "alive-reaction" : "reaction", alive);
    this.#select = select;
    this.#handler = handler;
    this.#equals = equals;
    this.#immediate = immediate && !alive;
  }

  protected onStart(): void {
    this.#startPending = this.#immediate;
    reporting(() => this.#evaluate());
    this.#deliverStart();
  }

  protected onRun(): void {
    const before = this.#reference;
    reporting(() => {
      if (!this.#evaluate()) return;
      const value = this.#reference;
      if (before === UNSET || value === UNSET) this.#deliverStart();
      else this.#deliver(value, before);
    });
  }

  protected onStop(): void {
    this.#reference = UNSET;
    this.#startPending = false;
  }

  protected dropFunctions(): void {
    this.#select = null;
    this.#handler = null;
  }

  /** Evaluates the select and makes a different value the reference, before a handler runs (R16.5). */
  #evaluate(): boolean {
    const select = this.#select;
    if (select === null) return false;
    const value = runFrame(this, select, { evaluation: true });
    const before = this.#reference;
    // The equality is user code in its own context (R6.10).
    if (before !== UNSET && compareValues(this.#equals as Equality<unknown>, before, value)) return false;
    this.#reference = value;
    return true;
  }

  /** The delivery of an immediate start. `previous` is the last delivered value, or the value itself (R12.4). */
  #deliverStart(): void {
    const value = this.#reference;
    if (!this.#startPending || value === UNSET) return;
    this.#startPending = false;
    this.#deliver(value, this.#delivered === UNSET ? value : this.#delivered);
  }

  #deliver(value: T, previous: T): void {
    this.#delivered = value;
    this.#handler?.(value, previous);
  }
}

/** `whileConstructed(setup)` (R12.6): the setup records no dependency, so it never runs again before its stop. */
export class WhileConstructedReaction extends Reaction {
  #setup: (() => OwnedResource | void) | null;
  #resource: OwnedResource | null = null;

  constructor(owner: ReactionOwner, setup: () => OwnedResource | void) {
    super(owner, "whileConstructed");
    this.#setup = setup;
  }

  protected onStart(): void {
    const resource = this.#setup?.() ?? null;
    if (this.current) this.#resource = resource;
    // A setup that stopped or removed its own reaction has its resource released at once.
    else releaseResource(resource);
  }

  protected onRun(): void {
    // Never queued: the reaction reads nothing.
  }

  protected onStop(): void {
    const resource = this.#resource;
    this.#resource = null;
    releaseResource(resource);
  }

  protected dropFunctions(): void {
    this.#setup = null;
  }
}
