/**
 * Registered members of a view-model (phase 5, internal until #669): the registration behind `member()`, its refusals
 * and the late registration (R11.1 to R11.5), and the member part of the construct, destruct and dispose sequences
 * (R13.1 step 4, R13.2 step 4, R13.3 step 3), of the activation cascade (R4.1 step 2) and of the tree walks (R11.6).
 *
 * A member is an entry of the list that `ownMember` keeps, whose ownership identity is marked here. So a view-model has
 * one member list and one owner link (`memberOwners.ts`), and `dispose()` takes both kinds in registration order. A
 * view-model that only `ownMember` registered is not marked: it is disposed with its owner and nothing else.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { closesOwnerCycle, memberOwnerOf, setMemberOwner } from "../components/memberOwners.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { activateAttached, disposalStarted, identityOf, viewModels } from "./activation.js";
import { hierarchicalParent } from "./library.js";
import type { Deferral, DeferredLifecycleResult, PhaseHost } from "./sequenceSwitch.js";
import { installSequences } from "./sequences.js";
import { labelOf } from "./vmState.js";

const NO_MEMBERS: readonly ComponentVMBase[] = [];
const SETTLED: DeferredLifecycleResult = { failed: false, error: undefined, rethrow: false };

/** The ownership identities of the members that `member()` registered. */
const members = new WeakSet<ComponentVMBase>();
/** The Constructing owners whose member walk is over: a member that registers now is constructed at once (R11.4). */
const walkOver = new WeakSet<ComponentVMBase>();

/** The members that follow the lifecycle of `vm`, in registration order: a copy (R11.1). */
export function membersOf(vm: ComponentVMBase): readonly ComponentVMBase[] {
  const registered = viewModels().membersOf(identityOf(vm));
  return registered.length === 0 ? NO_MEMBERS : registered.filter((member) => members.has(identityOf(member)));
}

// ── Registration (R11.1 to R11.4) ────────────────────────────────────────────────────────────────────────────

function refusal(owner: ComponentVMBase, vm: ComponentVMBase, reason: string): Error {
  return new Error(`Cannot register '${vm.name}' as a member of ${labelOf(owner)}: ${reason}`);
}

/**
 * Registers `vm` as a member of `owner`, an ownership identity. The caller runs it untracked and outside every
 * evaluation frame. A refusal (R11.3) registers nothing. A failing construct of a late member propagates, and the
 * member stays registered (R11.4).
 */
export function registerMember(owner: ComponentVMBase, vm: ComponentVMBase): void {
  installSequences();
  const identity = identityOf(vm);
  if (identity === owner) throw refusal(owner, vm, "a view-model cannot be its own member");
  const registeredBy = memberOwnerOf(identity);
  if (registeredBy === owner && members.has(identity)) return;
  if (disposalStarted(owner)) {
    vm.dispose();
    return;
  }
  // R11.5: a view-model whose disposal started registers nothing.
  if (disposalStarted(vm)) return;
  if (registeredBy !== null && registeredBy !== owner) throw refusal(owner, vm, "it already has an owner");
  if (vm._parent !== null || hierarchicalParent(identity) !== null) {
    throw refusal(owner, vm, "it has a container parent");
  }
  if (closesOwnerCycle(owner, identity)) throw refusal(owner, vm, "it would close an owner cycle");
  // A view-model that `ownMember` registered keeps its place in the list.
  if (registeredBy === null) {
    viewModels().membersOf(owner).push(vm);
    setMemberOwner(identity, owner);
  }
  members.add(identity);
  activateAttached(owner, [vm]);
  const { status } = owner;
  const joins = status === ConstructionStatus.Constructed ||
    (status === ConstructionStatus.Constructing && walkOver.has(owner));
  // A member that is constructing already is joined, not started again (spec 02 §6.1).
  if (joins && vm.status !== ConstructionStatus.Constructing) vm.construct();
}

// ── Sequences (R13) ──────────────────────────────────────────────────────────────────────────────────────────

/** The members of `owner` that the construct walk has not visited, read again until none is left (R11.4). */
function* unvisitedMembers(owner: ComponentVMBase): Iterable<ComponentVMBase> {
  const visited = new Set<ComponentVMBase>();
  for (let pass = membersOf(owner); pass.length > 0; ) {
    for (const member of pass) {
      visited.add(member);
      yield member;
    }
    pass = membersOf(owner).filter((member) => !visited.has(member));
  }
}

/** Runs `second` once what `first` waits for settled. A failure of `first` ends the phase. */
function inOrder(
  first: Deferral | null,
  second: () => Deferral | null,
  schedule: (work: () => void) => void,
): Deferral | null {
  if (first === null) return second();
  let result: DeferredLifecycleResult | null = null;
  let callback: ((result: DeferredLifecycleResult) => void) | null = null;
  const settle = (value: DeferredLifecycleResult): void => {
    result = value;
    callback?.(value);
  };
  first.then((outcome) => {
    if (outcome.failed) {
      settle(outcome);
      return;
    }
    schedule(() => {
      let next: Deferral | null;
      try {
        next = second();
      } catch (error) {
        settle({ failed: true, error, rethrow: true });
        return;
      }
      if (next === null) settle(SETTLED);
      else next.then(settle);
    });
  });
  return {
    then: (run) => {
      if (result === null) callback = run;
      else run(result);
    },
  };
}

function runConstruct(vm: ComponentVMBase, host: PhaseHost): Deferral | null {
  // A disposal during the hook took the members, so the walk then finds none.
  const walk = (): Deferral | null =>
    host.run(() => host.walk(unvisitedMembers(vm), () => {
      walkOver.add(vm);
    }));
  return inOrder(host.run(host.hook), walk, (work) => work());
}

function runDestruct(vm: ComponentVMBase, host: PhaseHost): Deferral | null {
  const registered = membersOf(vm);
  if (registered.length === 0) return host.run(host.hook);
  // The hook runs after the walk, and a disposal during the walk ends the destruct.
  const hook = (): Deferral | null => (disposalStarted(vm) ? null : host.run(host.hook));
  return inOrder(host.run(() => host.walk([...registered].reverse())), hook, (work) => host.schedule(work));
}

/** The hook of a phase of `vm` with its member walk (R13.1 steps 3 and 4, R13.2 steps 4 and 5). */
export function runPhase(vm: ComponentVMBase, host: PhaseHost): Deferral | null {
  return host.construct ? runConstruct(vm, host) : runDestruct(vm, host);
}

/** A construct of `vm` ended: until the member walk of the next one is over, a new member joins it (R11.4). */
export function reopenWalk(vm: ComponentVMBase): void {
  walkOver.delete(vm);
}

/** R11.5: `vm` published Disposed, so it leaves the member list of its owner. */
export function memberDisposed(vm: ComponentVMBase): void {
  if (!members.delete(vm)) return;
  const owner = memberOwnerOf(vm);
  // Null while the owner's own disposal takes its members.
  if (owner === null) return;
  setMemberOwner(vm, null);
  const registered = viewModels().membersOf(owner);
  const index = registered.findIndex((member) => identityOf(member) === vm);
  if (index >= 0) registered.splice(index, 1);
}
