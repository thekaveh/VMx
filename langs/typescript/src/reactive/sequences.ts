/**
 * The lifecycle sequences of registered reactive state (phases 5 and 6, internal until #668): the registration of
 * reactions (R12.2, R12.10), what the construct, destruct and dispose of a view-model do for its members and reactions
 * (R13), and the graph release (R17.1). The members are in `members.ts` and the reaction kinds in `reactions.ts`.
 *
 * `ComponentVMBase` and the containers call the sequences through the slot of `sequenceSwitch.ts`. The first member, or
 * the first registration on any view-model, installs them.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { disposalStarted, identityOf, startDisposal, viewModels } from "./activation.js";
import { reportStreamFed } from "./diagnostics.js";
import { assertWritable, enqueueAndDrain, untracked } from "./graph.js";
import { memberDisposed, membersOf, reopenWalk, runPhase } from "./members.js";
import { currentRun, type Reaction, type ReactionOwner } from "./reaction.js";
import { sequences, type Sequences, setSequences } from "./sequenceSwitch.js";
import { stateOf, type VMState } from "./vmState.js";

/** Installs the sequences into their slot. */
export function installSequences(): void {
  if (sequences === null) setSequences(SEQUENCES);
}

function statusOf(vm: ComponentVMBase): ConstructionStatus {
  return untracked(() => vm.status);
}

// ── Registration (R12.2, R12.10) ─────────────────────────────────────────────────────────────────────────────

const INERT = (): void => undefined;

/**
 * Registers the reaction that `make` creates on the ownership identity of `vm` (R3.8), starts it when its window is open
 * (R12.2), and returns the handle that removes it (R12.10). A registration after the disposal started installs nothing.
 * A failing start propagates, and the reaction stays registered (R12.12).
 */
export function addReaction(
  vm: ComponentVMBase,
  operation: string,
  make: (owner: ReactionOwner) => Reaction,
): () => void {
  assertWritable(operation);
  if (disposalStarted(vm)) return INERT;
  const identity = identityOf(vm);
  const state = stateOf(identity);
  const reaction = make(state);
  state.reactions.push(reaction);
  const status = statusOf(identity);
  const run = currentRun();
  if (run !== null && run.owner === state && !run.removed) reaction.belongTo(run);
  else if (status === ConstructionStatus.Constructing) reaction.constructScoped = !reaction.alive;
  const open = reaction.alive
    ? state.activated
    : state.starting || status === ConstructionStatus.Constructed;
  if (open) reaction.start();
  return () => {
    assertWritable("A reaction handle");
    untracked(() => {
      reaction.remove();
    });
  };
}

// ── The sequences (R13) ──────────────────────────────────────────────────────────────────────────────────────

/** Stops the constructed-kind reactions, last in first out (R12.7). */
function stopConstructed(state: VMState): void {
  for (const reaction of [...state.reactions].reverse()) if (!reaction.alive) reaction.stop();
}

/**
 * R13.2: a destruct rolled back to Constructed. The stopped reactions start again in index order, and one that was never
 * stopped, because the publication of Destructing failed, runs when a change marked it meanwhile.
 */
function resume(state: VMState): void {
  state.paused = false;
  const marked = state.reactions.filter((reaction) => reaction.started && reaction.dirty);
  for (const reaction of [...state.reactions]) {
    if (reaction.alive) continue;
    try {
      reaction.start();
    } catch (error) {
      reportStreamFed(error);
    }
  }
  if (marked.length > 0) enqueueAndDrain(state, marked.map((reaction) => reaction.runEntry()));
}

/** The status of `vm` changed from `from` to `status`. */
function entered(vm: ComponentVMBase, from: ConstructionStatus, status: ConstructionStatus): void {
  const state = viewModels().stateOf(vm);
  if (status === ConstructionStatus.Destructing) {
    // R13.2 step 3: the cleanups run while every member is still Constructed.
    if (state !== null) stopConstructed(state);
  } else if (status === ConstructionStatus.Destructed) {
    reopenWalk(vm);
    if (state === null) return;
    state.paused = false;
    // R12.10: the construct that ends here removes the reactions that it registered.
    for (const reaction of [...state.reactions].reverse()) if (reaction.constructScoped) reaction.remove();
  } else if (status === ConstructionStatus.Constructed) {
    if (state === null) return;
    state.starting = false;
    if (from === ConstructionStatus.Destructing) resume(state);
  }
}

const SEQUENCES: Sequences = {
  membersOf,
  runPhase,
  disposed: memberDisposed,

  start(vm) {
    const state = viewModels().stateOf(vm);
    if (state === null || statusOf(vm) !== ConstructionStatus.Constructing) return null;
    state.starting = true;
    try {
      for (const reaction of [...state.reactions]) if (!reaction.alive) reaction.start();
    } catch (error) {
      state.starting = false;
      stopConstructed(state);
      return { error };
    }
    return null;
  },

  commitStatus(vm, status, commit) {
    const from = statusOf(vm);
    if (status === ConstructionStatus.Destructing && from === ConstructionStatus.Constructed) {
      // R13.2 step 2: before the publication, so that it runs no effect. A failed publication leaves the reactions
      // started and paused, and the rollback that follows it resumes them.
      const state = viewModels().stateOf(vm);
      if (state !== null) state.paused = true;
      commit();
      if (statusOf(vm) === status) entered(vm, from, status);
      return;
    }
    try {
      commit();
    } finally {
      if (from !== status && statusOf(vm) === status) entered(vm, from, status);
    }
  },

  tearDown(vm) {
    startDisposal(vm);
    const state = viewModels().stateOf(vm);
    if (state === null) return;
    for (const reaction of [...state.reactions].reverse()) reaction.stop();
  },

  release(vm) {
    viewModels().stateOf(vm)?.release();
  },
};
