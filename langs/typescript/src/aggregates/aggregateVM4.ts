import { ComponentVMBase } from "../components/componentVMBase.js";
import { ViewModelType } from "../components/types.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { NOT_SET, patchState } from "../builders/builderState.js";
import {
  AggregateParent,
  buildAggregateCandidate,
  replaceAggregateSlots,
  type AggregateVMInit,
} from "./ownership.js";
import { disposeBestEffort } from "../components/disposal.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * AggregateVM4<VM1..VM4> — arity-4 aggregate viewmodel.
 *
 * See spec/08-aggregate-vm.md.
 */
export class AggregateVM4<
  VM1 extends ComponentVMBase,
  VM2 extends ComponentVMBase,
  VM3 extends ComponentVMBase,
  VM4 extends ComponentVMBase,
> extends ComponentVMBase {
  readonly #aggregateParent: AggregateParent;
  readonly #factory1: () => VM1;
  readonly #factory2: () => VM2;
  readonly #factory3: () => VM3;
  readonly #factory4: () => VM4;
  #component1: VM1 | null = null;
  #component2: VM2 | null = null;
  #component3: VM3 | null = null;
  #component4: VM4 | null = null;

  /**
   * @deprecated `factory1` to `factory4` are renamed `component1` to
   * `component4`, the builder names. 4.0.0 removes this signature (#1593).
   */
  constructor(opts: AggregateVMInit & {
    factory1: () => VM1; factory2: () => VM2; factory3: () => VM3; factory4: () => VM4;
  });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: AggregateVMInit & {
    component1: () => VM1; component2: () => VM2; component3: () => VM3; component4: () => VM4;
  });
  constructor(opts: AggregateVMInit & (
    | { factory1: () => VM1; factory2: () => VM2; factory3: () => VM3; factory4: () => VM4 }
    | { component1: () => VM1; component2: () => VM2; component3: () => VM3; component4: () => VM4 }
  )) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(
      Self.prototype,
      (vm: AggregateVM4<ComponentVMBase, ComponentVMBase, ComponentVMBase, ComponentVMBase>) => vm.components(),
    );
    this.#aggregateParent = new AggregateParent(this, () => this.components());
    if ("component1" in opts) {
      this.#factory1 = opts.component1; this.#factory2 = opts.component2;
      this.#factory3 = opts.component3; this.#factory4 = opts.component4;
    } else {
      this.#factory1 = opts.factory1; this.#factory2 = opts.factory2;
      this.#factory3 = opts.factory3; this.#factory4 = opts.factory4;
    }
  }

  get type(): ViewModelType { return ViewModelType.Aggregate; }
  // Each slot is a native node of registered reactive state (R15.1).
  get component1(): VM1 | null { nativeTracking?.track(this, "component1"); return this.#component1; }
  get component2(): VM2 | null { nativeTracking?.track(this, "component2"); return this.#component2; }
  get component3(): VM3 | null { nativeTracking?.track(this, "component3"); return this.#component3; }
  get component4(): VM4 | null { nativeTracking?.track(this, "component4"); return this.#component4; }

  /**
   * Component slots in declaration order (null slots omitted). Tree
   * traversal uses this typed accessor instead of `component${i}` reflection.
   */
  components(): readonly ComponentVMBase[] {
    const slots: readonly (ComponentVMBase | null)[] = [
      this.#component1,
      this.#component2,
      this.#component3,
      this.#component4,
    ];
    return slots.filter((c): c is ComponentVMBase => c !== null);
  }

  protected override _onConstruct(): void {
    // A failed factory disposes the candidates built before it (#1324).
    const built: ComponentVMBase[] = [];
    const next1 = buildAggregateCandidate(this.#aggregateParent, built, () => this.#factory1());
    const next2 = buildAggregateCandidate(this.#aggregateParent, built, () => this.#factory2());
    const next3 = buildAggregateCandidate(this.#aggregateParent, built, () => this.#factory3());
    const next4 = buildAggregateCandidate(this.#aggregateParent, built, () => this.#factory4());
    const previous = [this.#component1, this.#component2, this.#component3, this.#component4];
    // On Reconstruct, dispose previous slot instances before overwriting
    // so their hub subscriptions and command Subjects don't leak.
    if (!replaceAggregateSlots(this.#aggregateParent, previous, [next1, next2, next3, next4], () => {
      this.#component1 = next1;
      this.#component2 = next2;
      this.#component3 = next3;
      this.#component4 = next4;
    }, () => {
      this._notifyPropertyChanged("component1");
      this._notifyPropertyChanged("component2");
      this._notifyPropertyChanged("component3");
      this._notifyPropertyChanged("component4");
    })) return;

    this._transitionChildren([next1, next2, next3, next4], true);
  }

  protected override _onDestruct(): void {
    this._transitionChildren(this.components(), false);
  }

  override dispose(): void {
    // R5.7: refused inside an evaluation frame before anything changes; the base call runs untracked.
    nativeTracking?.refuse("dispose()");
    // Depth-first dispose (LIFE-013): each component slot first, then self.
    disposeBestEffort([
      () => this._beginDisposeCascade(),
      () => this.#component1?.dispose(),
      () => this.#component2?.dispose(),
      () => this.#component3?.dispose(),
      () => this.#component4?.dispose(),
      () => super.dispose(),
    ]);
  }

  /**
   * Starts an empty builder. Each argument sets its factory, as the matching
   * `.componentN()` setter does, so the type arguments are inferred (ADR-0328).
   */
  static builder<
    VM1 extends ComponentVMBase,
    VM2 extends ComponentVMBase,
    VM3 extends ComponentVMBase,
    VM4 extends ComponentVMBase,
  >(
    component1?: () => VM1,
    component2?: () => VM2,
    component3?: () => VM3,
    component4?: () => VM4,
  ): AggregateVM4Builder<VM1, VM2, VM3, VM4> {
    let b = new AggregateVM4Builder<VM1, VM2, VM3, VM4>();
    if (arguments.length > 0) b = b.component1(component1 as () => VM1);
    if (arguments.length > 1) b = b.component2(component2 as () => VM2);
    if (arguments.length > 2) b = b.component3(component3 as () => VM3);
    if (arguments.length > 3) b = b.component4(component4 as () => VM4);
    return b;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof AggregateVM4 = AggregateVM4;

interface AggregateVM4BuilderState<VM1 extends ComponentVMBase, VM2 extends ComponentVMBase, VM3 extends ComponentVMBase, VM4 extends ComponentVMBase> {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  factory1: (() => VM1) | typeof NOT_SET;
  factory2: (() => VM2) | typeof NOT_SET;
  factory3: (() => VM3) | typeof NOT_SET;
  factory4: (() => VM4) | typeof NOT_SET;
}

function aggregateVM4BuilderDefaults<VM1 extends ComponentVMBase, VM2 extends ComponentVMBase, VM3 extends ComponentVMBase, VM4 extends ComponentVMBase>(): AggregateVM4BuilderState<VM1, VM2, VM3, VM4> {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    factory1: NOT_SET,
    factory2: NOT_SET,
    factory3: NOT_SET,
    factory4: NOT_SET,
  };
}

/** Builds an {@link AggregateVM4}. Its build() validates the required fields (spec/10-builders.md). */
export class AggregateVM4Builder<
  VM1 extends ComponentVMBase,
  VM2 extends ComponentVMBase,
  VM3 extends ComponentVMBase,
  VM4 extends ComponentVMBase,
> {
  #state: Readonly<AggregateVM4BuilderState<VM1, VM2, VM3, VM4>>;

  constructor(from?: AggregateVM4Builder<VM1, VM2, VM3, VM4>) {
    this.#state = from ? from.#state : aggregateVM4BuilderDefaults<VM1, VM2, VM3, VM4>();
  }

  #with(patch: Partial<AggregateVM4BuilderState<VM1, VM2, VM3, VM4>>): AggregateVM4Builder<VM1, VM2, VM3, VM4> {
    const b = new AggregateVM4Builder<VM1, VM2, VM3, VM4>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(v: string): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ name: v }); }
  hint(v: string): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ hint: v }); }
  services(hub: IMessageHub, disp: IDispatcher): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ hub, dispatcher: disp }); }
  component1(f: () => VM1): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ factory1: f }); }
  component2(f: () => VM2): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ factory2: f }); }
  component3(f: () => VM3): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ factory3: f }); }
  component4(f: () => VM4): AggregateVM4Builder<VM1, VM2, VM3, VM4> { return this.#with({ factory4: f }); }

  build(): AggregateVM4<VM1, VM2, VM3, VM4> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher)) throw new BuilderValidationError("services");
    if (s.factory1 === NOT_SET || isUnset(s.factory1)) throw new BuilderValidationError("component1");
    if (s.factory2 === NOT_SET || isUnset(s.factory2)) throw new BuilderValidationError("component2");
    if (s.factory3 === NOT_SET || isUnset(s.factory3)) throw new BuilderValidationError("component3");
    if (s.factory4 === NOT_SET || isUnset(s.factory4)) throw new BuilderValidationError("component4");
    const factory1 = s.factory1;
    const factory2 = s.factory2;
    const factory3 = s.factory3;
    const factory4 = s.factory4;
    return new AggregateVM4<VM1, VM2, VM3, VM4>({
      name: s.name, hint: s.hint, hub: s.hub, dispatcher: s.dispatcher,
      component1: factory1, component2: factory2, component3: factory3, component4: factory4,
    });
  }
}
