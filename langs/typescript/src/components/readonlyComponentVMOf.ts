import { ComponentVMBase } from "./componentVMBase.js";
import { ViewModelType } from "./types.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { NullMessageHub } from "../services/nullMessageHub.js";
import { NullDispatcher } from "../services/nullDispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { NOT_SET, patchState } from "../builders/builderState.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * ReadonlyComponentVMOf<M> — readonly modeled leaf viewmodel.
 *
 * Model is fixed at build time; no setter is exposed.
 * See spec/05-component-vm.md §Readonly variant.
 */
export class ReadonlyComponentVMOf<M> extends ComponentVMBase {
  readonly #model: M;
  readonly #modeledHint: string;

  constructor(opts: {
    name: string;
    /** Defaults to `""`. */
    hint?: string;
    model: M;
    /** Defaults to a hinter that returns `""`. */
    modeledHinter?: (m: M) => string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    onConstruct?: (() => void) | null;
    onDestruct?: (() => void) | null;
    background?: boolean;
  }) {
    super(opts);
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this.#model = opts.model;
    this.#modeledHint = (opts.modeledHinter ?? (() => ""))(opts.model);
  }

  get type(): ViewModelType {
    return ViewModelType.ReadOnlyComponent;
  }

  get model(): M {
    // A native node of registered reactive state, as is modeledHint (R15.1): a republish commits both.
    nativeTracking?.track(this, "model");
    return this.#model;
  }

  get modeledHint(): string {
    nativeTracking?.track(this, "modeledHint");
    return this.#modeledHint;
  }

  /** Republish the retained model without replacing it. */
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

  /**
   * Starts an empty builder. A `model` argument sets the model, as `.model()`
   * does, so `M` is inferred from it (ADR-0328).
   */
  static builder<M>(model?: M): ReadonlyComponentVMOfBuilder<M> {
    const b = new ReadonlyComponentVMOfBuilder<M>();
    return arguments.length === 0 ? b : b.model(model as M);
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ReadonlyComponentVMOf = ReadonlyComponentVMOf;

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

interface ReadonlyComponentVMOfBuilderState<M> {
  name: string | null;
  hint: string;
  model: M | typeof NOT_SET;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  modeledHinter: ((m: M) => string) | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
  background: boolean;
}

function readonlyComponentVMOfBuilderDefaults<M>(): ReadonlyComponentVMOfBuilderState<M> {
  return {
    name: null,
    hint: "",
    model: NOT_SET,
    hub: null,
    dispatcher: null,
    modeledHinter: null,
    onConstruct: null,
    onDestruct: null,
    background: false,
  };
}

/** Builds a {@link ReadonlyComponentVMOf}. Its build() validates the required fields (spec/10-builders.md). */
export class ReadonlyComponentVMOfBuilder<M> {
  #state: Readonly<ReadonlyComponentVMOfBuilderState<M>>;

  constructor(from?: ReadonlyComponentVMOfBuilder<M>) {
    this.#state = from ? from.#state : readonlyComponentVMOfBuilderDefaults<M>();
  }

  #with(
    patch: Partial<ReadonlyComponentVMOfBuilderState<M>>,
  ): ReadonlyComponentVMOfBuilder<M> {
    const b = new ReadonlyComponentVMOfBuilder<M>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ name: value });
  }

  hint(value: string): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ hint: value });
  }

  model(value: M): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ model: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ hub, dispatcher });
  }

  modeledHinter(fn: (m: M) => string): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ modeledHinter: fn });
  }

  onConstruct(cb: () => void): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ onDestruct: cb });
  }

  background(value: boolean): ReadonlyComponentVMOfBuilder<M> {
    return this.#with({ background: value });
  }

  /**
   * Chainable Wither that wires {@link NullMessageHub.INSTANCE} +
   * {@link NullDispatcher.INSTANCE} in a single call. Mirrors C#'s
   * `WithNullServices<M>()` and Python's `with_null_services()` per
   * spec/10-builders.md / ADR-0035.
   */
  withNullServices(): ReadonlyComponentVMOfBuilder<M> {
    return this.services(NullMessageHub.INSTANCE, NullDispatcher.INSTANCE);
  }

  build(): ReadonlyComponentVMOf<M> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (s.model === NOT_SET) throw new BuilderValidationError("model");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");

    const hinter = s.modeledHinter ?? ((): string => "");
    const model = s.model;
    return new ReadonlyComponentVMOf<M>({
      name: s.name,
      hint: s.hint,
      model,
      modeledHinter: hinter,
      hub: s.hub,
      dispatcher: s.dispatcher,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
      background: s.background,
    });
  }
}
