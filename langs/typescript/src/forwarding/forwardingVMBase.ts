/**
 * ForwardingVMBase — the forwarding members that every decorator shares.
 *
 * `ForwardingComponentVM` and `ForwardingCompositeVM` both delegate the same
 * construction, destruction, reconstruction, and selection members to the
 * wrapped VM. This base defines them once. Each decorator keeps its own
 * `_wrapped` type and its own overrides. The base is still a `ComponentVMBase`,
 * so both decorators stay in the ComponentVMBase chain (ADR-0213).
 *
 * See spec/09-forwarding.md §ForwardingComponentVM.
 */
import type { IComponentVM } from "../components/types.js";
import { ComponentVMBase } from "../components/componentVMBase.js";

export abstract class ForwardingVMBase extends ComponentVMBase {
  /** The wrapped VM that the members below delegate to. */
  protected abstract readonly _wrapped: IComponentVM;

  canConstruct(): boolean { return this._wrapped.canConstruct(); }
  construct(): void { this._wrapped.construct(); }
  canDestruct(): boolean { return this._wrapped.canDestruct(); }
  destruct(): void { this._wrapped.destruct(); }
  canReconstruct(): boolean { return this._wrapped.canReconstruct(); }
  reconstruct(): void { this._wrapped.reconstruct(); }
  dispose(): void { this._wrapped.dispose(); }
  canSelect(): boolean { return this._wrapped.canSelect(); }
  select(): void { this._wrapped.select(); }
  canDeselect(): boolean { return this._wrapped.canDeselect(); }
  deselect(): void { this._wrapped.deselect(); }
}
