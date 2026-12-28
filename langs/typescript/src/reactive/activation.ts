/**
 * Activation of registered reactive state (internal): R4.1 to R4.6, the decorators of R3.8, and the start of disposal
 * (R13.3 step 1).
 *
 * Activation turns a view-model's registered computeds into memoized, announced nodes. A view-model is activated at
 * the first of its triggers (R4.2): (a) its first construct, (b) the first subscription to its `propertyChanged`,
 * (c) its addition to an activated container, or its registration as a member of an activated view-model, (d) the
 * activation of its container or its owner, (e) `activate(vm)`, and (f) a subscription to a hub helper that names it as
 * the sender (`senderActivation.ts`).
 *
 * The cascade (R4.1 step 2) visits a view-model's registered members in registration order, its materialized container
 * children in container order, then the forwarding decorators that follow it (R3.8), depth-first with an explicit
 * stack, so a deep hierarchy does not recurse per level. A view-model's baselines run after its cascade: its members'
 * first, then its children's, then its decorators', then its own (R4.1 step 3). An activation runs untracked and as one
 * evaluation frame, so a write or a registration during it throws `ReactiveWriteError`; in a baseline the computed then
 * enters error state (R4.1, R4.4). The alive reactions start after the baselines (R4.1 step 4).
 *
 * The module imports no VMx class. `ComponentVMBase` installs the seam to its private members from its static block,
 * and a view-model's registered state (`vmState.ts`) takes its own baselines, so a view-model that registered nothing
 * costs two flag reads per trigger.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import type { IMessageHub } from "../services/messageHub.js";
import { evaluationScope } from "./graph.js";
import { containerChildren } from "./library.js";
import { nativeTracking } from "./nativeSwitch.js";
import { sequences } from "./sequenceSwitch.js";
import type { VMState } from "./vmState.js";

/** The private members of a view-model that `src/reactive/` reads and writes. `ComponentVMBase` installs it. */
export interface ViewModelSeam {
  isViewModel(value: object): value is ComponentVMBase;
  /** R4: the view-model's own activation flag; a forwarding decorator has one of its own (R3.8). */
  isActivated(vm: ComponentVMBase): boolean;
  markActivated(vm: ComponentVMBase): void;
  /** R13.3 step 1: set at `dispose()`; a decorator's is never set, so callers read its identity's. */
  isDisposalStarted(vm: ComponentVMBase): boolean;
  markDisposalStarted(vm: ComponentVMBase): void;
  /** The view-model has published Disposed (R13.3 step 5). */
  isDisposed(vm: ComponentVMBase): boolean;
  /** The registered names and nodes, or null before the first registration. */
  stateOf(vm: ComponentVMBase): VMState | null;
  setState(vm: ComponentVMBase, state: VMState): void;
  /** The name given at construction, for labels. */
  nameOf(vm: ComponentVMBase): string;
  hubOf(vm: ComponentVMBase): IMessageHub;
  /** The member list itself, in registration order: what `ownMember` and `member()` registered (R11.1). */
  membersOf(vm: ComponentVMBase): ComponentVMBase[];
  /** The helper `_notifyPropertyChanged` (spec 05 §2.3): one hub message, then one VM-local emission. */
  notify(vm: ComponentVMBase, name: string): void;
}

let seam: ViewModelSeam;

/** Installs the seam; `ComponentVMBase` calls it from its static block. */
export function setViewModelSeam(value: ViewModelSeam): void {
  seam = value;
}

/** The seam to the private members of view-models. */
export function viewModels(): ViewModelSeam {
  return seam;
}

/** True for a VMx view-model. No object is one while `ComponentVMBase`, which installs the seam, is not loaded. */
export function isViewModel(value: object): value is ComponentVMBase {
  return (seam as ViewModelSeam | undefined)?.isViewModel(value) === true;
}

/**
 * The canonical ownership identity of `vm` (ADR-0124): the view-model itself, or the view-model that a forwarding
 * decorator wraps. A decorator over an object that is no VMx view-model has none, and stands for itself.
 */
export function identityOf(vm: ComponentVMBase): ComponentVMBase {
  try {
    return vm._ownershipIdentity;
  } catch {
    return vm;
  }
}

/** R13.3 step 1: the disposal of `vm`, or of the identity that a decorator follows, started. */
export function disposalStarted(vm: ComponentVMBase): boolean {
  return seam.isDisposalStarted(identityOf(vm));
}

/**
 * R13.3 step 1 at a container's `dispose()` that a membership transaction defers: registrations are ignored and
 * activation is refused from this call, although the rest of the disposal runs later (R3.4, R4.3).
 */
export function startDisposal(vm: ComponentVMBase): void {
  seam.markDisposalStarted(vm);
}

/**
 * Trigger (e): activates the identity of `vm`, and with it the decorators that follow it (R4.2 e, R3.8). With native
 * tracking on, it is a library operation: refused inside an evaluation frame (R5.7). An activation that a getter or
 * another trigger causes is not refused.
 */
export function activate(vm: ComponentVMBase): void {
  nativeTracking?.refuse("activate()");
  activateIdentity(identityOf(vm));
}

/**
 * Activates the canonical view-model `vm` (R4.1). Idempotent, and a no-op once its disposal started (R4.3). On a
 * view-model that is activated already, it activates the decorators that joined it since its last trigger (R3.8, R4.5).
 * The first usage error of the activation is raised when it completes (R3.12, R4.1 step 2).
 */
export function activateIdentity(vm: ComponentVMBase): void {
  if (seam.isActivated(vm)) {
    if (seam.stateOf(vm)?.pendingDecorators !== true) return;
  } else if (seam.isDisposalStarted(vm)) {
    return;
  }
  activateTree(vm);
}

/**
 * Activates the canonical view-model `vm` where a usage error must not fail the caller: the view-model, or the
 * decorator that failed, stays unactivated, and its own next trigger raises the error again (R3.12).
 */
export function activateQuietly(vm: ComponentVMBase): void {
  try {
    activateIdentity(vm);
  } catch {
    // R3.12: the next trigger raises the error again.
  }
}

/**
 * Trigger (c): activates `children`, which `container` has just committed, when the container is activated and its
 * disposal has not started. The container calls it after the commit and before its change send, also when the commit
 * reported a failure. A child's usage error does not fail the container operation. A registered member is activated the
 * same way when its owner registers it.
 */
export function activateAttached(container: ComponentVMBase, children: Iterable<ComponentVMBase>): void {
  if (!seam.isActivated(container) || seam.isDisposalStarted(container)) return;
  for (const child of children) activateQuietly(identityOf(child));
}

/** One view-model of an activation: its registered state, whose baselines wait for its cascade, and the cascade. */
interface Level {
  readonly state: VMState | null;
  readonly cascade: readonly ComponentVMBase[];
  next: number;
}

function activateTree(root: ComponentVMBase): void {
  evaluationScope(() => {
    activateTreeInScope(root);
  });
}

function activateTreeInScope(root: ComponentVMBase): void {
  // R4.1 step 1: the root's usage error leaves it unactivated, and no other step runs.
  const first = begin(root);
  if (first === null) return;
  const stack: Level[] = [first];
  let failed = false;
  let firstError: unknown;
  while (stack.length > 0) {
    const top = stack[stack.length - 1] as Level;
    if (top.next < top.cascade.length) {
      const target = top.cascade[top.next] as ComponentVMBase;
      top.next += 1;
      try {
        const level = begin(target);
        if (level !== null) stack.push(level);
      } catch (error) {
        // R4.1 step 2: a child's usage error does not stop this activation.
        if (!failed) {
          failed = true;
          firstError = error;
        }
      }
      continue;
    }
    stack.pop();
    top.state?.finishActivation();
  }
  if (failed) throw firstError;
}

/**
 * Marks `vm` activated and returns its level, or null when nothing is left to do. A view-model that is activated
 * already returns only the decorators that joined it since, also when a cascade reaches it (R3.8). One whose identity
 * started its disposal is skipped (R4.3). A failing shadowing check throws and leaves `vm` unactivated (R3.12).
 */
function begin(vm: ComponentVMBase): Level | null {
  const state = seam.stateOf(vm);
  if (seam.isActivated(vm)) {
    return state?.pendingDecorators === true ? { state: null, cascade: state.takeDecorators(), next: 0 } : null;
  }
  if (disposalStarted(vm)) return null;
  state?.checkShadowing();
  seam.markActivated(vm);
  // From here a read of a registered computed is memoized, also by a baseline of the cascade (R3.9).
  state?.markEager();
  let cascade: ComponentVMBase[] | null = null;
  if (sequences !== null) {
    for (const member of sequences.membersOf(vm)) (cascade ??= []).push(identityOf(member));
  }
  for (const child of containerChildren(vm)) {
    (cascade ??= []).push(identityOf(child as ComponentVMBase));
  }
  if (state !== null) {
    const decorators = state.takeDecorators();
    if (decorators.length > 0) (cascade ??= []).push(...decorators);
  }
  if (state === null && cascade === null) return null;
  return { state, cascade: cascade ?? [], next: 0 };
}
