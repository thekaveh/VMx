import { ComponentVMBase } from "../components/componentVMBase.js";
import type { CompositeVMBase } from "./compositeVMBase.js";
import {
  FilteredCompositeVM,
  type FilteredCompositeOptions,
} from "./filteredCompositeVM.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

export interface ScoredFilteredCompositeOptions<VM extends ComponentVMBase>
  extends Omit<FilteredCompositeOptions<VM>, "predicate" | "comparer"> {
  readonly scorer: (vm: VM) => number | null;
}

/**
 * ScoredFilteredCompositeVM — score-ranked visible projection.
 */
export class ScoredFilteredCompositeVM<VM extends ComponentVMBase> extends FilteredCompositeVM<VM> {
  readonly #scorer: (vm: VM) => number | null;

  constructor(
    source: CompositeVMBase<VM>,
    options: ScoredFilteredCompositeOptions<VM>,
  ) {
    const scorer = options.scorer;
    super(source, {
      predicate: (vm) => scorer(vm) !== null,
      deferInitialRecompute: true,
      ...(options.cursorPolicy === undefined ? {} : { cursorPolicy: options.cursorPolicy }),
    });
    this.#scorer = scorer;
    try {
      this._recompute();
    } catch (error) {
      // Detach before the failure propagates, so the unreachable scorer
      // never runs again (#1324).
      this.dispose();
      throw error;
    }
  }

  /** Descending score, then the comparer, then source order. */
  protected override orderedVisible(): VM[] {
    const comparer = this.comparer;
    return [...this.source]
      .map((vm, index) => ({ vm, index, score: this.#scorer(vm) }))
      .filter((entry): entry is { vm: VM; index: number; score: number } => entry.score !== null)
      .sort(
        (a, b) =>
          b.score - a.score || (comparer?.(a.vm, b.vm) ?? 0) || a.index - b.index,
      )
      .map((entry) => entry.vm);
  }

  refreshScores(): void {
    const native = nativeTracking;
    if (native === null) this._recompute();
    // R5.7: a library operation, as the other projection changes are.
    else native.run("refreshScores()", "call", () => {
      this._recompute();
    });
  }
}
