import { CompositeVMBase } from "./compositeVMBase.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import { disposeUnownedCandidates } from "../components/unownedCandidates.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import type { ChildOrder } from "../components/types.js";
import { requireChildOrder } from "../components/vmContainer.js";
import { markLibraryClass } from "../reactive/library.js";

/** Constructor options that do not change with the option vocabulary (#1593). */
export interface CompositeVMOfInit<M, VM extends ComponentVMBase> {
  name: string;
  /** Defaults to `""`. */
  hint?: string;
  hub: IMessageHub;
  dispatcher: IDispatcher;
  asyncSelection?: boolean;
  autoConstructOnAdd?: boolean;
  destructOrder?: ChildOrder;
  childrenModels: () => Iterable<M>;
  childModelToChildViewModel: (m: M) => VM;
  onConstruct?: (() => void) | null;
  onDestruct?: (() => void) | null;
  onCurrentChanged?: ((vm: VM | null) => void) | null;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * CompositeVMOf<M, VM> — modeled composite viewmodel.
 *
 * Children come from a model factory: () => Iterable<M> plus a mapper M => VM.
 * See spec/06-composite-vm.md §Modeled variant.
 */
export class CompositeVMOf<M, VM extends ComponentVMBase> extends CompositeVMBase<VM> {
  readonly #childrenModels: () => Iterable<M>;
  readonly #childModelToChildVM: (m: M) => VM;

  /**
   * @deprecated `currentSelector` is renamed `current`, the builder and
   * `create()` name. 4.0.0 removes this signature (#1593).
   */
  constructor(opts: CompositeVMOfInit<M, VM> & {
    currentSelector: ((xs: Iterable<VM>) => VM | null) | null;
  });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: CompositeVMOfInit<M, VM> & {
    current?: ((xs: Iterable<VM>) => VM | null) | null;
  });
  constructor(opts: CompositeVMOfInit<M, VM> & {
    current?: ((xs: Iterable<VM>) => VM | null) | null;
    currentSelector?: ((xs: Iterable<VM>) => VM | null) | null;
  }) {
    super({ ...opts, currentSelector: opts.current ?? opts.currentSelector ?? null });
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this.#childrenModels = opts.childrenModels;
    this.#childModelToChildVM = opts.childModelToChildViewModel;
  }

  protected override _populateChildren(): void {
    // A projector that throws disposes the children it already built
    // (#1324); the composite keeps no children.
    const children: VM[] = [];
    try {
      for (const model of this.#childrenModels()) children.push(this.#childModelToChildVM(model));
    } catch (error) {
      disposeUnownedCandidates(this, children);
      throw error;
    }
    // A population that the attach step refuses disposes the children nobody
    // owns (spec/06 §6, ADR-0286); the composite keeps no children.
    this._attachPopulation(children, true);
  }

  /**
   * Starts an empty builder. Each argument sets its setter's value, as
   * `.childrenModels()` and `.childModelToChildViewModel()` do, so `M` and `VM`
   * are inferred from them (ADR-0328).
   */
  static builder<M, VM extends ComponentVMBase>(
    childrenModels?: () => Iterable<M>,
    childModelToChildViewModel?: (m: M) => VM,
  ): CompositeVMOfBuilder<M, VM> {
    let b = new CompositeVMOfBuilder<M, VM>();
    if (arguments.length > 0) b = b.childrenModels(childrenModels as () => Iterable<M>);
    if (arguments.length > 1) {
      b = b.childModelToChildViewModel(childModelToChildViewModel as (m: M) => VM);
    }
    return b;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof CompositeVMOf = CompositeVMOf;

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

interface CompositeVMOfBuilderState<M, VM extends ComponentVMBase> {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  asyncSelection: boolean;
  autoConstructOnAdd: boolean;
  destructOrder: ChildOrder;
  childrenModels: (() => Iterable<M>) | null;
  childModelToChildViewModel: ((m: M) => VM) | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
  currentSelector: ((xs: Iterable<VM>) => VM | null) | null;
  onCurrentChanged: ((vm: VM | null) => void) | null;
}

function compositeVMOfBuilderDefaults<M, VM extends ComponentVMBase>(): CompositeVMOfBuilderState<M, VM> {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    asyncSelection: false,
    autoConstructOnAdd: false,
    destructOrder: "insertion",
    childrenModels: null,
    childModelToChildViewModel: null,
    onConstruct: null,
    onDestruct: null,
    currentSelector: null,
    onCurrentChanged: null,
  };
}

/** Builds a {@link CompositeVMOf}. Its build() validates the required fields (spec/10-builders.md). */
export class CompositeVMOfBuilder<M, VM extends ComponentVMBase> {
  #state: Readonly<CompositeVMOfBuilderState<M, VM>>;

  constructor(from?: CompositeVMOfBuilder<M, VM>) {
    this.#state = from ? from.#state : compositeVMOfBuilderDefaults<M, VM>();
  }

  #with(
    patch: Partial<CompositeVMOfBuilderState<M, VM>>,
  ): CompositeVMOfBuilder<M, VM> {
    const b = new CompositeVMOfBuilder<M, VM>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): CompositeVMOfBuilder<M, VM> {
    return this.#with({ name: value });
  }

  hint(value: string): CompositeVMOfBuilder<M, VM> {
    return this.#with({ hint: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): CompositeVMOfBuilder<M, VM> {
    return this.#with({ hub, dispatcher });
  }

  asyncSelection(value: boolean): CompositeVMOfBuilder<M, VM> {
    return this.#with({ asyncSelection: value });
  }

  autoConstructOnAdd(value: boolean): CompositeVMOfBuilder<M, VM> {
    return this.#with({ autoConstructOnAdd: value });
  }

  /**
   * Sets the order in which the composite destructs and disposes its children
   * (spec/06 §5, ADR-0161). `"insertion"` (the default) walks them first child
   * first; `"reverse"` walks them last child first. Construct order is
   * unchanged, and every child is still disposed before the composite
   * (LIFE-013).
   */
  destructOrder(order: ChildOrder): CompositeVMOfBuilder<M, VM> {
    return this.#with({ destructOrder: requireChildOrder(order) });
  }

  childrenModels(factory: () => Iterable<M>): CompositeVMOfBuilder<M, VM> {
    return this.#with({ childrenModels: factory });
  }

  childModelToChildViewModel(mapper: (m: M) => VM): CompositeVMOfBuilder<M, VM> {
    return this.#with({ childModelToChildViewModel: mapper });
  }

  onConstruct(cb: () => void): CompositeVMOfBuilder<M, VM> {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): CompositeVMOfBuilder<M, VM> {
    return this.#with({ onDestruct: cb });
  }

  /**
   * Sets an optional selector that picks the initial `current` child during
   * `construct()`, after every child has reached `Constructed` but before the
   * composite itself reaches `Constructed`. If the selector returns `null` or
   * a value not in the composite, `current` is left unchanged and no
   * `PropertyChangedMessage("current")` is published. See ADR-0042 and
   * spec/06 §3.2.
   */
  current(
    selector: (xs: Iterable<VM>) => VM | null,
  ): CompositeVMOfBuilder<M, VM> {
    return this.#with({ currentSelector: selector });
  }

  /**
   * Sets an optional callback invoked synchronously after every `current`
   * change, immediately after the hub `PropertyChangedMessage("current")` is
   * published. Receives the new `current` value (or `null` on deselection).
   * Fires once for the initial assignment driven by `current(selector)`.
   * See ADR-0042 and spec/06 §3.2.
   */
  onCurrentChanged(
    callback: (vm: VM | null) => void,
  ): CompositeVMOfBuilder<M, VM> {
    return this.#with({ onCurrentChanged: callback });
  }

  build(): CompositeVMOf<M, VM> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");
    if (isUnset(s.childrenModels))
      throw new BuilderValidationError("childrenModels");
    if (isUnset(s.childModelToChildViewModel))
      throw new BuilderValidationError("childModelToChildViewModel");
    return new CompositeVMOf<M, VM>({
      name: s.name,
      hint: s.hint,
      hub: s.hub,
      dispatcher: s.dispatcher,
      asyncSelection: s.asyncSelection,
      autoConstructOnAdd: s.autoConstructOnAdd,
      destructOrder: s.destructOrder,
      childrenModels: s.childrenModels,
      childModelToChildViewModel: s.childModelToChildViewModel,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
      current: s.currentSelector,
      onCurrentChanged: s.onCurrentChanged,
    });
  }
}
