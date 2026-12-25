import { ComponentVMBase } from "../components/componentVMBase.js";
import { ViewModelType } from "../components/types.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { NOT_SET, patchState } from "../builders/builderState.js";
import { AggregateParent, replaceAggregateSlots, type AggregateVMInit } from "./ownership.js";
import { disposeBestEffort } from "../components/disposal.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * AggregateVM1<VM1> — arity-1 aggregate viewmodel.
 *
 * See spec/08-aggregate-vm.md and ADR-0007.
 */
export class AggregateVM1<VM1 extends ComponentVMBase> extends ComponentVMBase {
  readonly #aggregateParent: AggregateParent;
  readonly #factory1: () => VM1;
  #component1: VM1 | null = null;

  /**
   * @deprecated `factory1` is renamed `component1`, the builder name. 4.0.0
   * removes this signature (#1593).
   */
  constructor(opts: AggregateVMInit & { factory1: () => VM1 });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: AggregateVMInit & { component1: () => VM1 });
  constructor(opts: AggregateVMInit & ({ factory1: () => VM1 } | { component1: () => VM1 })) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(
      Self.prototype,
      (vm: AggregateVM1<ComponentVMBase>) => vm.components(),
    );
    this.#aggregateParent = new AggregateParent(this, () => this.components());
    if ("component1" in opts) {
      this.#factory1 = opts.component1;
    } else {
      this.#factory1 = opts.factory1;
    }
  }

  get type(): ViewModelType {
    return ViewModelType.Aggregate;
  }

  get component1(): VM1 | null {
    // A native node of registered reactive state (R15.1).
    nativeTracking?.track(this, "component1");
    return this.#component1;
  }

  /**
   * The component slots in declaration order (null slots — before
   * construct() or after a slot is cleared — are omitted). Tree traversal uses
   * this typed accessor instead of reflecting over `component${i}` name
   * strings, so traversal is never silently bounded to a fixed arity.
   */
  components(): readonly ComponentVMBase[] {
    const slots: readonly (ComponentVMBase | null)[] = [this.#component1];
    return slots.filter((c): c is ComponentVMBase => c !== null);
  }

  protected override _onConstruct(): void {
    const next1 = this.#factory1();
    const previous = [this.#component1];
    // On Reconstruct, the previous slot instance is in Destructed state but
    // still holds hub subscriptions and command Subjects. Dispose it before
    // overwriting so subscribers don't leak across the Reconstruct boundary.
    if (!replaceAggregateSlots(this.#aggregateParent, previous, [next1], () => {
      this.#component1 = next1;
    }, () => this._notifyPropertyChanged("component1"))) return;
    this._transitionChildren([next1], true);
  }

  protected override _onDestruct(): void {
    this._transitionChildren(this.components(), false);
  }

  override dispose(): void {
    // R5.7: refused inside an evaluation frame before anything changes; the base call runs untracked.
    nativeTracking?.refuse("dispose()");
    // Depth-first dispose (LIFE-013): each component slot first, then self.
    // Matches the override pattern used by CompositeVMBase/GroupVM so that
    // subscribers observe child Disposed transitions before the aggregate's
    // own Disposed transition — a single dispose-ordering rule across all
    // container VM kinds.
    disposeBestEffort([
      () => this._beginDisposeCascade(),
      () => this.#component1?.dispose(),
      () => super.dispose(),
    ]);
  }

  /**
   * Starts an empty builder. A `component1` argument sets the factory, as
   * `.component1()` does, so `VM1` is inferred from it (ADR-0328).
   */
  static builder<VM1 extends ComponentVMBase>(
    component1?: () => VM1,
  ): AggregateVM1Builder<VM1> {
    const b = new AggregateVM1Builder<VM1>();
    return arguments.length === 0 ? b : b.component1(component1 as () => VM1);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof AggregateVM1 = AggregateVM1;

interface AggregateVM1BuilderState<VM1 extends ComponentVMBase> {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  factory1: (() => VM1) | typeof NOT_SET;
}

function aggregateVM1BuilderDefaults<VM1 extends ComponentVMBase>(): AggregateVM1BuilderState<VM1> {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    factory1: NOT_SET,
  };
}

/** Builds an {@link AggregateVM1}. Its build() validates the required fields (spec/10-builders.md). */
export class AggregateVM1Builder<VM1 extends ComponentVMBase> {
  #state: Readonly<AggregateVM1BuilderState<VM1>>;

  constructor(from?: AggregateVM1Builder<VM1>) {
    this.#state = from ? from.#state : aggregateVM1BuilderDefaults<VM1>();
  }

  #with(patch: Partial<AggregateVM1BuilderState<VM1>>): AggregateVM1Builder<VM1> {
    const b = new AggregateVM1Builder<VM1>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(v: string): AggregateVM1Builder<VM1> { return this.#with({ name: v }); }
  hint(v: string): AggregateVM1Builder<VM1> { return this.#with({ hint: v }); }
  services(hub: IMessageHub, disp: IDispatcher): AggregateVM1Builder<VM1> { return this.#with({ hub, dispatcher: disp }); }
  component1(f: () => VM1): AggregateVM1Builder<VM1> { return this.#with({ factory1: f }); }

  build(): AggregateVM1<VM1> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher)) throw new BuilderValidationError("services");
    if (s.factory1 === NOT_SET || isUnset(s.factory1)) throw new BuilderValidationError("component1");
    const factory1 = s.factory1;
    return new AggregateVM1<VM1>({
      name: s.name, hint: s.hint, hub: s.hub, dispatcher: s.dispatcher,
      component1: factory1,
    });
  }
}
