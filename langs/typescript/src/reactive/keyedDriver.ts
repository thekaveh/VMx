/**
 * The keyed driver of an `AsyncResourceVM` (phase 7, internal until #366): a constructed-kind reaction that starts,
 * supersedes and cancels the loads of the resource by the key and the enable that it evaluates (R14, ADR-0238). The
 * helpers `keyedResource` and `followKey` install it. The resource itself keeps chapter 23 (R14.5).
 */
import type { Subscription } from "rxjs";
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { localChanges } from "../components/parentTransfer.js";
import { type AsyncResourceRetention, AsyncResourceStatus, type AsyncResourceVM } from "../state/asyncResourceVM.js";
import { noteEqualKey } from "./checks.js";
import { reportStreamFed } from "./diagnostics.js";
import { routeFaults } from "./driverSwitch.js";
import type { Equality } from "./equality.js";
import { compareValues, runFrame, untracked } from "./graph.js";
import { Reaction, type ReactionOwner } from "./reaction.js";

/** The options of a keyed driver (R14.4, R14.6). `key` and `enabled` are tracked. */
export interface FollowKeyOptions<K> {
  readonly key: () => K;
  /** Always true by default. */
  readonly enabled?: () => boolean;
  /** Rule 1: a resource that never started a load loads at the enable. False by default (R14.5). */
  readonly autoLoad?: boolean;
  /** Rule 3: a disable cancels a load in flight. True by default. */
  readonly cancelWhenDisabled?: boolean;
  /** An enable loads again after an Error. True by default (R14.6). */
  readonly retryOnEnable?: boolean;
  /** An enable loads again after a disable cancelled a first load. True by default (R14.6). */
  readonly resumeCancelledFirstLoad?: boolean;
  /** The equality of the keys, `Object.is` by default. */
  readonly equals?: Equality<K>;
}

/** The options of a keyed resource (R14.1). */
export interface KeyedResourceOptions<K, T> extends FollowKeyOptions<K> {
  /** `<owner name>:resource` by default. */
  readonly name?: string;
  /** Loads the value of `key`. */
  readonly load: (key: K, signal: AbortSignal) => Promise<T>;
  readonly retention?: AsyncResourceRetention;
  readonly cleanupValue?: (value: T) => void;
}

/** What the driver uses of an `AsyncResourceVM` of any value type. */
type Resource = ComponentVMBase &
  Pick<AsyncResourceVM<unknown>, "state" | "load" | "reload" | "cancel" | "loadCommand" | "reloadCommand">;

const UNSET: unique symbol = Symbol("unset");
type Maybe<T> = T | typeof UNSET;

/** `key` or `enabled`: its errors are reported once per transition into error (R14.4 rule 6). */
class Input<T> {
  #failed = false;

  constructor(readonly read: () => T) {}

  /** The value, or `fallback` when the function throws. */
  evaluate<F>(fallback: F): T | F {
    try {
      const value = this.read();
      this.#failed = false;
      return value;
    } catch (error) {
      if (!this.#failed) reportStreamFed(error);
      this.#failed = true;
      return fallback;
    }
  }
}

const ALWAYS = (): boolean => true;

/** The reaction that loads a keyed resource by the key and the enable it evaluates. `keyedResource` and `followKey` install it (R14, ADR-0238). */
export class KeyedDriver<K> extends Reaction {
  readonly #resource: Resource;
  readonly #options: Omit<FollowKeyOptions<K>, "key" | "enabled">;
  /** The subscription to the Loading entries of the resource. */
  readonly #entries: Subscription;
  /** Null once the driver is removed (R17.1), as `#enabled` is. */
  #key: Input<K> | null;
  #enabled: Input<boolean> | null;
  /** The last key that `key()` returned (R14.4 rule 6). */
  #lastKey: Maybe<K> = UNSET;
  /** The key of the last load that entered Loading, whoever started it. Unset, it differs from every key (R14.3). */
  #startedKey: Maybe<K> = UNSET;
  /** The resource entered Loading, or it was not Idle at the installation (R14.3). R14.6 can clear it. */
  #startedBefore: boolean;
  /** The last entry into Loading came while `#startedBefore` was false (R14.6). */
  #firstLoad = false;
  /** A disable cancelled the last load (R14.3). */
  #outdated = false;
  /** The effective enable: the driver is active, `enabled()` is true and a key exists (R14.3). */
  #effective = false;

  constructor(
    owner: ReactionOwner,
    resource: Resource,
    { key, enabled = ALWAYS, ...options }: FollowKeyOptions<K>,
  ) {
    super(owner, "keyedDriver");
    this.#resource = resource;
    this.#options = options;
    this.#key = new Input(key);
    this.#enabled = new Input(enabled);
    this.#startedBefore = this.#status !== AsyncResourceStatus.Idle;
    // The local surface, read as the library reads it: the subscription activates nothing (R4.2 b).
    this.#entries = localChanges(resource).subscribe((name) => {
      if (name === "state" && this.#status === AsyncResourceStatus.Loading) this.#loadingEntered();
    });
  }

  /** The loader of a keyed resource reports the exact key of the load that starts (R14.1, R14.3). */
  noteLoadKey(key: K): void {
    this.#startedKey = key;
  }

  get #status(): AsyncResourceStatus {
    return untracked(() => this.#resource.state.status);
  }

  /** R14.3: an entry into Loading, whoever started the load. */
  #loadingEntered(): void {
    this.#firstLoad = !this.#startedBefore;
    this.#startedBefore = true;
    this.#outdated = false;
    const key = this.#key;
    if (key === null) return;
    try {
      this.#startedKey = untracked(key.read);
    } catch {
      // The key of the previous load stays (R14.4 rule 6). The loader of a keyed resource fails with this error.
    }
  }

  protected onStart(): void {
    this.onRun();
  }

  protected onRun(): void {
    const before = this.#effective;
    const enabled = runFrame(this, () => this.#select(), { evaluation: true });
    this.#effective = enabled;
    // Rule 4: a key change while disabled does nothing here, and the next enable compares with `#startedKey`.
    if (enabled && !before) this.#enable();
    // Rule 2: the latest start wins.
    else if (enabled && this.#startedBefore && this.#keyDiffers()) this.#startLoadByKey();
    else if (!enabled && before) this.#disable();
  }

  /** Rule 3 at the stop of the driver (R13.2 step 3, R13.3 step 2). */
  protected onStop(): void {
    if (!this.#effective) return;
    this.#effective = false;
    this.#disable();
  }

  protected dropFunctions(): void {
    this.#key = null;
    this.#enabled = null;
    this.#entries.unsubscribe();
  }

  /** Evaluates `enabled()` and `key()` and returns the effective enable (R14.3, R14.4 rule 6). */
  #select(): boolean {
    const enabled = this.#enabled?.evaluate(false) === true;
    if (this.#key !== null) this.#lastKey = this.#key.evaluate(this.#lastKey);
    return enabled && this.#lastKey !== UNSET;
  }

  #keyDiffers(): boolean {
    const { equals = Object.is } = this.#options;
    return this.#startedKey === UNSET || !compareValues(equals as Equality<unknown>, this.#startedKey, this.#lastKey);
  }

  /** Rule 1. */
  #enable(): void {
    const { autoLoad = false, retryOnEnable = true } = this.#options;
    const load = this.#startedBefore
      ? this.#outdated || (retryOnEnable && this.#status === AsyncResourceStatus.Error)
      : autoLoad;
    if (load) this.#startLoad();
    else if (this.#startedBefore && this.#keyDiffers()) this.#startLoadByKey();
  }

  /** Only the key difference starts the load. In development, equal keys are reported (R19.8). */
  #startLoadByKey(): void {
    const { equals = Object.is } = this.#options;
    if (this.#startedKey !== UNSET) {
      noteEqualKey(this.owner, this.#startedKey, this.#lastKey, equals !== Object.is);
    }
    this.#startLoad();
  }

  /**
   * Rule 3. With `resumeCancelledFirstLoad` false, a cancelled first load counts as none (R14.6). The marks are set
   * before the cancel, so a load that an observer of the cancel starts clears them (R14.3).
   */
  #disable(): void {
    const { cancelWhenDisabled = true, resumeCancelledFirstLoad = true } = this.#options;
    if (!cancelWhenDisabled || this.#status !== AsyncResourceStatus.Loading) return;
    if (this.#firstLoad && !resumeCancelledFirstLoad) this.#startedBefore = false;
    else this.#outdated = true;
    this.#resource.cancel();
  }

  /**
   * Rule 5: `load()` from Idle and `reload()` otherwise. A loader failure is the Error state, so a rejection is an
   * unexpected failure. It goes to the `errors` channel of the command of that intent (R14.7).
   */
  #startLoad(): void {
    this.#outdated = false;
    const resource = this.#resource;
    const idle = this.#status === AsyncResourceStatus.Idle;
    // Async, so an override that throws at the call is a rejection too.
    const intent = async (): Promise<void> => (idle ? resource.load() : resource.reload());
    routeFaults(idle ? resource.loadCommand : resource.reloadCommand, intent());
  }
}
