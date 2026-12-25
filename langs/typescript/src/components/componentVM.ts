import { ComponentVMBase } from "./componentVMBase.js";
import { ViewModelType } from "./types.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { NullMessageHub } from "../services/nullMessageHub.js";
import { NullDispatcher } from "../services/nullDispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import { markLibraryClass } from "../reactive/library.js";

const optionHub = Symbol("optionHub");
const optionDispatcher = Symbol("optionDispatcher");

/**
 * Options for the additive {@link ComponentVM.create} construction form
 * (ADR-0055; spec/10-builders.md §7). A one-call alternative to the fluent
 * {@link ComponentVMBuilder}.
 */
export interface ComponentVMOptions {
  /** Required VM name. */
  name: string;
  /** Required message hub. */
  hub: IMessageHub;
  /** Required dispatcher. */
  dispatcher: IDispatcher;
  /** Optional hint (default: ""). */
  hint?: string;
  /** Optional OnConstruct lifecycle callback. */
  onConstruct?: () => void;
  /** Optional OnDestruct lifecycle callback. */
  onDestruct?: () => void;
  /** Optional background-construction flag (default: false). */
  background?: boolean;
}

/**
 * ComponentVM — non-modeled leaf viewmodel.
 *
 * See spec/05-component-vm.md §Variants.
 */
export class ComponentVM extends ComponentVMBase {
  // Registered reactive state: the members of this class are library names (R3.3). The class declares no
  // constructor, so it marks itself at definition (src/reactive/library.ts).
  static {
    markLibraryClass(this.prototype);
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  static builder(): ComponentVMBuilder {
    return new ComponentVMBuilder();
  }

  /**
   * Constructs a {@link ComponentVM} from an options object in a single call —
   * an additive alternative to the fluent {@link ComponentVMBuilder}. Delegates
   * to that builder, so the required-field validation
   * ({@link BuilderValidationError} on a missing name/services) and the
   * resulting VM are identical to the fluent path.
   */
  static create(options: ComponentVMOptions): ComponentVM {
    // Widen to Partial so the required-field guards remain meaningful for JS
    // callers / casts that bypass the type; validation is delegated to build().
    const o = options as Partial<ComponentVMOptions>;
    let b = new ComponentVMBuilder();
    if (o.name !== undefined) b = b.name(o.name);
    if (o.hint !== undefined) b = b.hint(o.hint);
    if (o.hub !== undefined) b = b[optionHub](o.hub);
    if (o.dispatcher !== undefined) b = b[optionDispatcher](o.dispatcher);
    if (o.onConstruct !== undefined) b = b.onConstruct(o.onConstruct);
    if (o.onDestruct !== undefined) b = b.onDestruct(o.onDestruct);
    if (o.background !== undefined) b = b.background(o.background);
    return b.build();
  }
}

// ---------------------------------------------------------------------------
// Builder (colocated per Python flavor pattern)
// ---------------------------------------------------------------------------

interface ComponentVMBuilderState {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
  background: boolean;
}

function componentVMBuilderDefaults(): ComponentVMBuilderState {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    onConstruct: null,
    onDestruct: null,
    background: false,
  };
}

/** Builds a {@link ComponentVM}. Its build() validates the required fields (spec/10-builders.md). */
export class ComponentVMBuilder {
  #state: Readonly<ComponentVMBuilderState>;

  constructor(from?: ComponentVMBuilder) {
    this.#state = from ? from.#state : componentVMBuilderDefaults();
  }

  #with(patch: Partial<ComponentVMBuilderState>): ComponentVMBuilder {
    const b = new ComponentVMBuilder();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): ComponentVMBuilder {
    return this.#with({ name: value });
  }

  hint(value: string): ComponentVMBuilder {
    return this.#with({ hint: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): ComponentVMBuilder {
    return this.#with({ hub, dispatcher });
  }

  [optionHub](hub: IMessageHub): ComponentVMBuilder {
    return this.#with({ hub });
  }

  [optionDispatcher](dispatcher: IDispatcher): ComponentVMBuilder {
    return this.#with({ dispatcher });
  }

  onConstruct(cb: () => void): ComponentVMBuilder {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): ComponentVMBuilder {
    return this.#with({ onDestruct: cb });
  }

  background(value: boolean): ComponentVMBuilder {
    return this.#with({ background: value });
  }

  /**
   * Chainable Wither that wires {@link NullMessageHub.INSTANCE} +
   * {@link NullDispatcher.INSTANCE} in a single call. Mirrors C#'s
   * `WithNullServices()` and Python's `with_null_services()` per
   * spec/10-builders.md / ADR-0035. Intended for tests, samples, and
   * exploration code; production VMs should call `services(hub, dispatcher)`
   * with real services.
   */
  withNullServices(): ComponentVMBuilder {
    return this.services(NullMessageHub.INSTANCE, NullDispatcher.INSTANCE);
  }

  build(): ComponentVM {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");
    return new ComponentVM({
      name: s.name,
      hint: s.hint,
      hub: s.hub,
      dispatcher: s.dispatcher,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
      background: s.background,
    });
  }
}
