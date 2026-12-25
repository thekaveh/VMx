import type { Observable } from "rxjs";
import type { ConstructionStatus } from "../lifecycle/status.js";
import type { IComponentVMOf, ViewModelType } from "../components/types.js";
import { RelayCommand } from "../commands/relayCommand.js";
import type { IMessageHub } from "../services/messageHub.js";
import { ComponentVMBase, type IOwningParentVM } from "../components/componentVMBase.js";
import { NullDispatcher } from "../services/nullDispatcher.js";
import { markLibraryClass } from "../reactive/library.js";
import { forwardingParentOf, setForwardingParent } from "./forwardingParents.js";
import { ForwardingVMBase } from "./forwardingVMBase.js";

/** Return `wrapped` as a VMx `ComponentVMBase`, or throw a TypeError naming `action`. */
function requireComponentVMBase(wrapped: unknown, action: string): ComponentVMBase {
  if (!(wrapped instanceof ComponentVMBase)) {
    throw new TypeError(`A forwarding decorator must wrap a VMx ComponentVMBase to ${action}`);
  }
  return wrapped;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * ForwardingComponentVM<M> — forwarding decorator for IComponentVMOf<M>.
 *
 * Every member delegates to the wrapped VM by default.
 * Subclasses override individual members to customize behavior.
 *
 * See spec/09-forwarding.md §ForwardingComponentVM.
 */
export class ForwardingComponentVM<M> extends ForwardingVMBase implements IComponentVMOf<M> {
  protected readonly _wrapped: IComponentVMOf<M>;

  constructor(wrapped: IComponentVMOf<M>) {
    super({
      name: wrapped.name,
      hint: wrapped.hint,
      hub: wrapped.hub,
      dispatcher: NullDispatcher.INSTANCE,
    });
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this._wrapped = wrapped;
  }

  /**
   * The wrapped component. Nested decorators, ownership, and the hub messages
   * of this decorator all belong to it: every message the decorator causes is
   * sent with the wrapped component as its sender.
   *
   * @throws TypeError when the wrapped object is not a VMx `ComponentVMBase`.
   */
  get wrappedBase(): ComponentVMBase {
    return requireComponentVMBase(this._wrapped, "join a container or own resources");
  }

  /**
   * Emit `propertyName` on the wrapped VM's local stream, which this
   * decorator exposes (#1352).
   *
   * @throws TypeError when the wrapped object is not a VMx `ComponentVMBase`.
   */
  protected override _raisePropertyChanged(propertyName: string): void {
    requireComponentVMBase(this._wrapped, "report a property change");
    super._raisePropertyChanged(propertyName);
  }

  /**
   * Publish a property change through the wrapped VM: the hub message names
   * the wrapped VM as its sender (#1352).
   *
   * @throws TypeError when the wrapped object is not a VMx `ComponentVMBase`.
   */
  protected override _notifyPropertyChanged(propertyName: string): void {
    requireComponentVMBase(this._wrapped, "report a property change");
    super._notifyPropertyChanged(propertyName);
  }

  override get _ownershipIdentity(): ComponentVMBase {
    return this.wrappedBase._ownershipIdentity;
  }

  override get _parent(): IOwningParentVM | null {
    return forwardingParentOf(this, this._wrapped);
  }
  override set _parent(parent: IOwningParentVM | null) {
    setForwardingParent(this, this._wrapped, parent);
  }

  get name(): string { return this._wrapped.name; }
  get hint(): string { return this._wrapped.hint; }
  get type(): ViewModelType { return this._wrapped.type; }
  get isCurrent(): boolean { return this._wrapped.isCurrent; }
  get isConstructed(): boolean { return this._wrapped.isConstructed; }
  get status(): ConstructionStatus { return this._wrapped.status; }
  get hub(): IMessageHub { return this._wrapped.hub; }
  get model(): M { return this._wrapped.model; }
  // Delegate the model setter too (spec/09-forwarding.md §1 — the decorator
  // forwards every member; the modeled component's `model` is settable). Matches
  // C#/Python/Swift ForwardingComponentVM and TS ForwardingCompositeVM.set current.
  set model(value: M) { this._wrapped.model = value; }
  get modeledHint(): string { return this._wrapped.modeledHint; }
  republishModel(): void { this._wrapped.republishModel(); }
  get propertyChanged(): Observable<string> { return this._wrapped.propertyChanged; }
  /* eslint-disable @typescript-eslint/no-unsafe-class-instance-assignment -- the wrapped VM's command members are RelayCommand instances; the decorator forwards them unchanged */
  get selectCommand(): RelayCommand { return this._wrapped.selectCommand as RelayCommand; }
  get deselectCommand(): RelayCommand { return this._wrapped.deselectCommand as RelayCommand; }
  get selectNextCommand(): RelayCommand { return this._wrapped.selectNextCommand as RelayCommand; }
  get selectPreviousCommand(): RelayCommand {
    return this._wrapped.selectPreviousCommand as RelayCommand;
  }
  get reconstructCommand(): RelayCommand { return this._wrapped.reconstructCommand as RelayCommand; }
  /* eslint-enable @typescript-eslint/no-unsafe-class-instance-assignment */

  /** @deprecated Forwards `ComponentVMBase._setIsCurrent` to the wrapped VM. */
  override _setIsCurrent(value: boolean): void {
    if (this._wrapped instanceof ComponentVMBase) {
      // eslint-disable-next-line @typescript-eslint/no-deprecated -- the decorator forwards the deprecated member unchanged
      this._wrapped._setIsCurrent(value);
    }
  }

  override _commitIsCurrent(value: boolean): boolean {
    return this._wrapped instanceof ComponentVMBase && this._wrapped._commitIsCurrent(value);
  }

  override _publishIsCurrent(): void {
    if (this._wrapped instanceof ComponentVMBase) this._wrapped._publishIsCurrent();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ForwardingComponentVM = ForwardingComponentVM;
