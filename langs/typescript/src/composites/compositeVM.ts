import { CompositeVMBase } from "./compositeVMBase.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import type { ChildOrder } from "../components/types.js";
import { requireChildOrder } from "../components/vmContainer.js";
import { markLibraryClass } from "../reactive/library.js";

const optionHub = Symbol("optionHub");
const optionDispatcher = Symbol("optionDispatcher");

/** Constructor options that do not change with the option vocabulary (#1593). */
export interface CompositeVMInit<VM extends ComponentVMBase> {
  name: string;
  /** Defaults to `""`. */
  hint?: string;
  hub: IMessageHub;
  dispatcher: IDispatcher;
  asyncSelection?: boolean;
  autoConstructOnAdd?: boolean;
  destructOrder?: ChildOrder;
  onConstruct?: (() => void) | null;
  onDestruct?: (() => void) | null;
  onCurrentChanged?: ((vm: VM | null) => void) | null;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * CompositeVM<VM> — non-modeled composite viewmodel.
 *
 * See spec/06-composite-vm.md.
 */
export class CompositeVM<VM extends ComponentVMBase> extends CompositeVMBase<VM> {
  readonly #childrenFactory: (() => Iterable<VM>) | null;

  /**
   * @deprecated `childrenFactory` and `currentSelector` are renamed `children`
   * and `current`, the builder and `create()` names. 4.0.0 removes this
   * signature (#1593).
   */
  constructor(opts: CompositeVMInit<VM> & {
    childrenFactory: (() => Iterable<VM>) | null;
    currentSelector?: ((xs: Iterable<VM>) => VM | null) | null;
  });
  /**
   * @deprecated `currentSelector` is renamed `current`, the builder and
   * `create()` name. 4.0.0 removes this signature (#1593).
   */
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- each old signature keeps its own @deprecated tag until 4.0.0 (#1593)
  constructor(opts: CompositeVMInit<VM> & {
    currentSelector: ((xs: Iterable<VM>) => VM | null) | null;
  });
  // eslint-disable-next-line @typescript-eslint/unified-signatures -- the old signatures keep their own @deprecated tags until 4.0.0 (#1593)
  constructor(opts: CompositeVMInit<VM> & {
    /** Without `children`, the composite constructs with no children. */
    children?: (() => Iterable<VM>) | null;
    current?: ((xs: Iterable<VM>) => VM | null) | null;
  });
  constructor(opts: CompositeVMInit<VM> & {
    children?: (() => Iterable<VM>) | null;
    current?: ((xs: Iterable<VM>) => VM | null) | null;
    childrenFactory?: (() => Iterable<VM>) | null;
    currentSelector?: ((xs: Iterable<VM>) => VM | null) | null;
  }) {
    super({ ...opts, currentSelector: opts.current ?? opts.currentSelector ?? null });
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this.#childrenFactory = opts.children ?? opts.childrenFactory ?? null;
  }

  protected override _populateChildren(): void {
    if (this.#childrenFactory === null) return;
    this._attachPopulation(this.#childrenFactory());
  }

  /**
   * Starts an empty builder. A `children` argument sets the factory, as
   * `.children()` does, so `VM` is inferred from it (ADR-0328).
   */
  static builder<VM extends ComponentVMBase>(
    children?: () => Iterable<VM>,
  ): CompositeVMBuilder<VM> {
    const b = new CompositeVMBuilder<VM>();
    return arguments.length === 0 ? b : b.children(children as () => Iterable<VM>);
  }

  /**
   * Constructs a {@link CompositeVM} from an options object in a single call —
   * an additive alternative to the fluent {@link CompositeVMBuilder}. Delegates
   * to that builder, so the required-field validation
   * ({@link BuilderValidationError} on a missing name/services/children) and the
   * resulting VM are identical to the fluent path.
   */
  static create<VM extends ComponentVMBase>(
    options: CompositeVMOptions<VM>,
  ): CompositeVM<VM> {
    // Widen to Partial so the required-field guards remain meaningful for JS
    // callers / casts that bypass the type; validation is delegated to build().
    const o = options as Partial<CompositeVMOptions<VM>>;
    let b = new CompositeVMBuilder<VM>();
    if (o.children !== undefined) b = b.children(o.children);
    if (o.name !== undefined) b = b.name(o.name);
    if (o.hint !== undefined) b = b.hint(o.hint);
    if (o.hub !== undefined) b = b[optionHub](o.hub);
    if (o.dispatcher !== undefined) b = b[optionDispatcher](o.dispatcher);
    if (o.asyncSelection !== undefined) b = b.asyncSelection(o.asyncSelection);
    if (o.autoConstructOnAdd !== undefined) b = b.autoConstructOnAdd(o.autoConstructOnAdd);
    if (o.destructOrder !== undefined) b = b.destructOrder(o.destructOrder);
    if (o.current !== undefined) b = b.current(o.current);
    if (o.onCurrentChanged !== undefined) b = b.onCurrentChanged(o.onCurrentChanged);
    if (o.onConstruct !== undefined) b = b.onConstruct(o.onConstruct);
    if (o.onDestruct !== undefined) b = b.onDestruct(o.onDestruct);
    return b.build();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof CompositeVM = CompositeVM;

/**
 * Options for the additive {@link CompositeVM.create} construction form
 * (ADR-0055; spec/10-builders.md §7). A one-call alternative to the fluent
 * {@link CompositeVMBuilder}.
 */
export interface CompositeVMOptions<VM extends ComponentVMBase> {
  /** Required VM name. */
  name: string;
  /** Required message hub. */
  hub: IMessageHub;
  /** Required dispatcher. */
  dispatcher: IDispatcher;
  /** Required children factory (invoked lazily on construct; `() => []` for empty). */
  children: () => Iterable<VM>;
  /** Optional hint (default: ""). */
  hint?: string;
  /** Optional async-selection flag (default: false). */
  asyncSelection?: boolean;
  /** Optional auto-construct-on-add flag (default: false). */
  autoConstructOnAdd?: boolean;
  /** Optional child destruct and dispose order (default: `"insertion"`; ADR-0161). */
  destructOrder?: ChildOrder;
  /** Optional initial-current selector (see ADR-0042). */
  current?: (xs: Iterable<VM>) => VM | null;
  /** Optional current-changed callback (see ADR-0042). */
  onCurrentChanged?: (vm: VM | null) => void;
  /** Optional OnConstruct lifecycle callback. */
  onConstruct?: () => void;
  /** Optional OnDestruct lifecycle callback. */
  onDestruct?: () => void;
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

interface CompositeVMBuilderState<VM extends ComponentVMBase> {
  name: string | null;
  hint: string;
  hub: IMessageHub | null;
  dispatcher: IDispatcher | null;
  asyncSelection: boolean;
  autoConstructOnAdd: boolean;
  destructOrder: ChildOrder;
  childrenFactory: (() => Iterable<VM>) | null;
  onConstruct: (() => void) | null;
  onDestruct: (() => void) | null;
  currentSelector: ((xs: Iterable<VM>) => VM | null) | null;
  onCurrentChanged: ((vm: VM | null) => void) | null;
}

function compositeVMBuilderDefaults<VM extends ComponentVMBase>(): CompositeVMBuilderState<VM> {
  return {
    name: null,
    hint: "",
    hub: null,
    dispatcher: null,
    asyncSelection: false,
    autoConstructOnAdd: false,
    destructOrder: "insertion",
    childrenFactory: null,
    onConstruct: null,
    onDestruct: null,
    currentSelector: null,
    onCurrentChanged: null,
  };
}

/** Builds a {@link CompositeVM}. Its build() validates the required fields (spec/10-builders.md). */
export class CompositeVMBuilder<VM extends ComponentVMBase> {
  #state: Readonly<CompositeVMBuilderState<VM>>;

  constructor(from?: CompositeVMBuilder<VM>) {
    this.#state = from ? from.#state : compositeVMBuilderDefaults<VM>();
  }

  #with(patch: Partial<CompositeVMBuilderState<VM>>): CompositeVMBuilder<VM> {
    const b = new CompositeVMBuilder<VM>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  name(value: string): CompositeVMBuilder<VM> {
    return this.#with({ name: value });
  }

  hint(value: string): CompositeVMBuilder<VM> {
    return this.#with({ hint: value });
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): CompositeVMBuilder<VM> {
    return this.#with({ hub, dispatcher });
  }

  [optionHub](hub: IMessageHub): CompositeVMBuilder<VM> {
    return this.#with({ hub });
  }

  [optionDispatcher](dispatcher: IDispatcher): CompositeVMBuilder<VM> {
    return this.#with({ dispatcher });
  }

  asyncSelection(value: boolean): CompositeVMBuilder<VM> {
    return this.#with({ asyncSelection: value });
  }

  autoConstructOnAdd(value: boolean): CompositeVMBuilder<VM> {
    return this.#with({ autoConstructOnAdd: value });
  }

  /**
   * Sets the order in which the composite destructs and disposes its children
   * (spec/06 §5, ADR-0161). `"insertion"` (the default) walks them first child
   * first; `"reverse"` walks them last child first. Construct order is
   * unchanged, and every child is still disposed before the composite
   * (LIFE-013).
   */
  destructOrder(order: ChildOrder): CompositeVMBuilder<VM> {
    return this.#with({ destructOrder: requireChildOrder(order) });
  }

  children(factory: () => Iterable<VM>): CompositeVMBuilder<VM> {
    return this.#with({ childrenFactory: factory });
  }

  onConstruct(cb: () => void): CompositeVMBuilder<VM> {
    return this.#with({ onConstruct: cb });
  }

  onDestruct(cb: () => void): CompositeVMBuilder<VM> {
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
  current(selector: (xs: Iterable<VM>) => VM | null): CompositeVMBuilder<VM> {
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
  ): CompositeVMBuilder<VM> {
    return this.#with({ onCurrentChanged: callback });
  }

  build(): CompositeVM<VM> {
    const s = this.#state;
    if (isUnset(s.name)) throw new BuilderValidationError("name");
    if (isUnset(s.hub) || isUnset(s.dispatcher))
      throw new BuilderValidationError("services");
    if (isUnset(s.childrenFactory))
      throw new BuilderValidationError("children");
    return new CompositeVM<VM>({
      name: s.name,
      hint: s.hint,
      hub: s.hub,
      dispatcher: s.dispatcher,
      asyncSelection: s.asyncSelection,
      autoConstructOnAdd: s.autoConstructOnAdd,
      destructOrder: s.destructOrder,
      children: s.childrenFactory,
      onConstruct: s.onConstruct,
      onDestruct: s.onDestruct,
      current: s.currentSelector,
      onCurrentChanged: s.onCurrentChanged,
    });
  }
}
