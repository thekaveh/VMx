import { ComponentVMBase } from "./componentVMBase.js";
import { ViewModelType } from "./types.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { NullMessageHub } from "../services/nullMessageHub.js";
import { NullDispatcher } from "../services/nullDispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { NOT_SET, patchState } from "../builders/builderState.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

const optionHub = Symbol("optionHub");
const optionDispatcher = Symbol("optionDispatcher");

/** Constructor options that do not change with the option vocabulary (#1593). */
export interface ComponentVMOfInit<M> {
  name: string;
  /** Defaults to `""`. */
  hint?: string;
  /** Defaults to a hinter that returns `""`. */
  modeledHinter?: (m: M) => string;
  onModelChanged?: ((m: M) => void) | null;
  /**
   * Compares the current model with a candidate before assignment: `true` makes
   * the assignment silent. Defaults to `===`.
   */
  modelEquals?: (a: M, b: M) => boolean;
  hub: IMessageHub;
  dispatcher: IDispatcher;
  onConstruct?: (() => void) | null;
  onDestruct?: (() => void) | null;
  background?: boolean;
  vmType?: ViewModelType;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * ComponentVMOf<M> — modeled leaf viewmodel with settable model.
 *
 * See spec/05-component-vm.md §Modeled variant.
 */
export class ComponentVMOf<M> extends ComponentVMBase {
  #model: M;
  readonly #modeledHinter: (m: M) => string;
  readonly #onModelChangedCb: ((m: M) => void) | null;
  readonly #modelEquals: (a: M, b: M) => boolean;
  #modeledHint: string;
  /** The hint last published as `modeledHint`; a nested assignment publishes it once (ADR-0396). */
  #publishedHint: string;
  /** Counts model replacements, so an outer assignment can detect a nested one (CVM-013). */
  #modelGeneration = 0;
  readonly #vmType: ViewModelType;

  /**
   * @deprecated `initialModel` is renamed `model`, the builder and `create()` name.
   * 4.0.0 removes this signature (#1593).
   */
  constructor(opts: ComponentVMOfInit<M> & { initialModel: M });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: ComponentVMOfInit<M> & { model: M });
  constructor(opts: ComponentVMOfInit<M> & ({ model: M } | { initialModel: M })) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    const model = "model" in opts ? opts.model : opts.initialModel;
    this.#model = model;
    this.#modeledHinter = opts.modeledHinter ?? (() => "");
    this.#onModelChangedCb = opts.onModelChanged ?? null;
    this.#modelEquals = opts.modelEquals ?? ((a, b) => a === b);
    this.#modeledHint = this.#modeledHinter(model);
    this.#publishedHint = this.#modeledHint;
    this.#vmType = opts.vmType ?? ViewModelType.Component;
  }

  get type(): ViewModelType {
    return this.#vmType;
  }

  get model(): M {
    // A native node of registered reactive state, as is modeledHint (R15.1).
    nativeTracking?.track(this, "model");
    return this.#model;
  }

  set model(value: M) {
    this._setModel(value);
  }

  get modeledHint(): string {
    nativeTracking?.track(this, "modeledHint");
    return this.#modeledHint;
  }

  /** Republish the retained model without running assignment work. */
  republishModel(): void {
    const native = nativeTracking;
    if (native === null) {
      this._notifyPropertyChanged("model");
      return;
    }
    // R15.1, R15.2: the explicit republish is a publication point of model and modeledHint; both commit before the
    // helper delivers.
    native.run("republishModel()", "mutation", () => {
      native.commitSent(this, ["model", "modeledHint"]);
      this._notifyPropertyChanged("model");
    });
  }

  protected _setModel(value: M): void {
    const native = nativeTracking;
    if (native === null) Self.#assignModel(this, value);
    // R5.7, R15.2: a model assignment is one library mutation.
    else native.run("model assignment", "mutation", () => {
      Self.#assignModel(this, value);
    });
  }

  // Static, so that an instance carries no private-method brand (no new per-instance memory).
  static #assignModel<T>(vm: ComponentVMOf<T>, value: T): void {
    if (vm.status === ConstructionStatus.Disposed) return;
    if (vm.#modelEquals(vm.#model, value)) return;

    // Prepare the hint first: a hinter failure propagates and changes nothing.
    // Then commit Model and ModeledHint together, so every observer sees a
    // consistent pair (spec/05 §3, CVM-013).
    const newHint = vm.#modeledHinter(value);
    const generation = ++vm.#modelGeneration;
    const hintChanged = newHint !== vm.#modeledHint;
    vm.#model = value;
    vm.#modeledHint = newHint;
    // R15.2: their native nodes commit together, before the model send (ADR-0282).
    nativeTracking?.commitSent(vm, hintChanged ? ["model", "modeledHint"] : ["model"]);

    vm._notifyPropertyChanged("model");

    // A nested assignment from a "model" observer already published the newer
    // hint and callback, so this outer call stops here (CVM-013).
    if (generation !== vm.#modelGeneration) return;
    if (vm.#modeledHint !== vm.#publishedHint) {
      vm.#publishedHint = vm.#modeledHint;
      vm._notifyPropertyChanged("modeledHint");
    }

    if (vm.#onModelChangedCb !== null) {
      vm.#onModelChangedCb(value);
    }
  }

  /**
   * Starts an empty builder. A `model` argument sets the model, as `.model()`
   * does, so `M` is inferred from it (ADR-0328).
   */
  static builder<M>(model?: M): ComponentVMOfBuilder<M> {
    const b = new ComponentVMOfBuilder<M>();
    return arguments.length === 0 ? b : b.model(model as M);
  }

  /**
   * Constructs a {@link ComponentVMOf} from an options object in a single call —
   * an additive alternative to the fluent {@link ComponentVMOfBuilder}.
   * Delegates to that builder, so the required-field validation
   * ({@link BuilderValidationError} on a missing name/services) and the
   * resulting VM are identical to the fluent path.
   */
  static create<M>(options: ComponentVMOfOptions<M>): ComponentVMOf<M> {
    // Widen to Partial so the required-field guards remain meaningful for JS
    // callers / casts that bypass the type; validation is delegated to build().
    const o = options as Partial<ComponentVMOfOptions<M>>;
    let b = new ComponentVMOfBuilder<M>().model(options.model);
    if (o.name !== undefined) b = b.name(o.name);
    if (o.hint !== undefined) b = b.hint(o.hint);
    if (o.hub !== undefined) b = b[optionHub](o.hub);
    if (o.dispatcher !== undefined) b = b[optionDispatcher](o.dispatcher);
    if (o.modeledHinter !== undefined) b = b.modeledHinter(o.modeledHinter);
    if (o.onModelChanged !== undefined) b = b.onModelChanged(o.onModelChanged);
    if (o.modelEquals !== undefined) b = b.modelEquals(o.modelEquals);
    if (o.onConstruct !== undefined) b = b.onConstruct(o.onConstruct);
    if (o.onDestruct !== undefined) b = b.onDestruct(o.onDestruct);
    if (o.background !== undefined) b = b.background(o.background);
    if (o.vmType !== undefined) b = b.vmType(o.vmType);
    return b.build();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ComponentVMOf = ComponentVMOf;

/**
 * Options for the additive {@link ComponentVMOf.create} construction form
 * (ADR-0055; spec/10-builders.md §7). A one-call alternative to the fluent
 * {@link ComponentVMOfBuilder}.
 */
export interface ComponentVMOfOptions<M> {
  /** Required VM name. */
  name: string;
  /** Required message hub. */
  hub: IMessageHub;
  /** Required dispatcher. */
  dispatcher: IDispatcher;
  /** Required model value. */
  model: M;
  /** Optional hint (default: ""). */
  hint?: string;
  /** Optional modeled-hint projection (default: () => ""). */
  modeledHinter?: (m: M) => string;
  /** Optional OnModelChanged callback. */
  onModelChanged?: (m: M) => void;
  /** Optional model equality, called as `(current, candidate)` (default: `===`). */
  modelEquals?: (a: M, b: M) => boolean;
  /** Optional OnConstruct lifecycle callback. */
  onConstruct?: () => void;
  /** Optional OnDestruct lifecycle callback. */
  onDestruct?: () => void;
  /** Optional background-construction flag (default: false). */
  background?: boolean;
  /** Optional VM type (default: ViewModelType.Component). */
  vmType?: ViewModelType;
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

interface ComponentVMOfBuilderState<M> {
  name: string | null;
  hint: string;
  model: M | typeof NOT_SET;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  modeledHinter: ((m: M) => string) | null;
  onModelChanged: ((m: M) => void) | null;
  modelEquals: ((a: M, b: M) => boolean) | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
  background: boolean;
  vmType: ViewModelType;
}

function componentVMOfBuilderDefaults<M>(): ComponentVMOfBuilderState<M> {
  return {
    name: null,
    hint: "",
    model: NOT_SET,
    hub: null,
    dispatcher: null,
    modeledHinter: null,
    onModelChanged: null,
    modelEquals: null,
    onConstruct: null,
    onDestruct: null,
    background: false,
    vmType: ViewModelType.Component,
  };
}

/** Builds a {@link ComponentVMOf}. Its build() validates the required fields (spec/10-builders.md). */
export class ComponentVMOfBuilder<M> {
  #state: Readonly<ComponentVMOfBuilderState<M>>;

  constructor(from?: ComponentVMOfBuilder<M>) {
    this.#state = from ? from.#state : componentVMOfBuilderDefaults<M>();
  }

  #with(patch: Partial<ComponentVMOfBuilderState<M>>): ComponentVMOfBuilder<M> {
    const b = new ComponentVMOfBuilder<M>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): ComponentVMOfBuilder<M> {
    return this.#with({ name: value });
  }

  hint(value: string): ComponentVMOfBuilder<M> {
    return this.#with({ hint: value });
  }

  model(value: M): ComponentVMOfBuilder<M> {
    return this.#with({ model: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): ComponentVMOfBuilder<M> {
    return this.#with({ hub, dispatcher });
  }

  [optionHub](hub: IMessageHub): ComponentVMOfBuilder<M> {
    return this.#with({ hub });
  }

  [optionDispatcher](dispatcher: IDispatcher): ComponentVMOfBuilder<M> {
    return this.#with({ dispatcher });
  }

  modeledHinter(fn: (m: M) => string): ComponentVMOfBuilder<M> {
    return this.#with({ modeledHinter: fn });
  }

  onModelChanged(cb: (m: M) => void): ComponentVMOfBuilder<M> {
    return this.#with({ onModelChanged: cb });
  }

  modelEquals(fn: (a: M, b: M) => boolean): ComponentVMOfBuilder<M> {
    return this.#with({ modelEquals: fn });
  }

  onConstruct(cb: () => void): ComponentVMOfBuilder<M> {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): ComponentVMOfBuilder<M> {
    return this.#with({ onDestruct: cb });
  }

  background(value: boolean): ComponentVMOfBuilder<M> {
    return this.#with({ background: value });
  }

  vmType(value: ViewModelType): ComponentVMOfBuilder<M> {
    return this.#with({ vmType: value });
  }

  /**
   * Chainable Wither that wires {@link NullMessageHub.INSTANCE} +
   * {@link NullDispatcher.INSTANCE} in a single call. Mirrors C#'s
   * `WithNullServices<M>()` and Python's `with_null_services()` per
   * spec/10-builders.md / ADR-0035.
   */
  withNullServices(): ComponentVMOfBuilder<M> {
    return this.services(NullMessageHub.INSTANCE, NullDispatcher.INSTANCE);
  }

  build(): ComponentVMOf<M> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (s.model === NOT_SET) throw new BuilderValidationError("model");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");

    const hinter = s.modeledHinter ?? ((): string => "");
    const model = s.model;
    return new ComponentVMOf<M>({
      name: s.name,
      hint: s.hint,
      model,
      modeledHinter: hinter,
      onModelChanged: s.onModelChanged,
      ...(s.modelEquals ? { modelEquals: s.modelEquals } : {}),
      hub: s.hub,
      dispatcher: s.dispatcher,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
      background: s.background,
      vmType: s.vmType,
    });
  }
}
